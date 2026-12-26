use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use near_cli_rs::config::Config;
use serde_json::{Value, json};

enum ScriptedReceiverResponse {
    HttpStatus(u16),
    NoSyncedBlocks,
}

// Only local read-only RPC queries are accepted; no keys or transactions are submitted.
struct Fixture {
    home: tempfile::TempDir,
    proxy: String,
    requests: Arc<Mutex<Vec<Value>>>,
    rpc_address: std::net::SocketAddr,
    stop: mpsc::Sender<()>,
    server: Option<std::thread::JoinHandle<()>>,
}

impl Fixture {
    fn new(receiver_exists: bool) -> Self {
        Self::new_with_decimals(receiver_exists, 18, 6)
    }

    fn new_with_decimals(
        receiver_exists: bool,
        mainnet_decimals: u8,
        testnet_decimals: u8,
    ) -> Self {
        Self::with_receiver_config(
            receiver_exists,
            [],
            None,
            mainnet_decimals,
            testnet_decimals,
        )
    }

    fn with_scripted_receiver_statuses(
        receiver_exists: bool,
        statuses: impl IntoIterator<Item = u16>,
    ) -> Self {
        Self::with_scripted_receiver_responses(
            receiver_exists,
            statuses
                .into_iter()
                .map(ScriptedReceiverResponse::HttpStatus),
            None,
        )
    }

    fn with_hanging_receiver_lookup(
        receiver_exists: bool,
        statuses: impl IntoIterator<Item = u16>,
        hang_on_lookup: usize,
    ) -> Self {
        Self::with_scripted_receiver_responses(
            receiver_exists,
            statuses
                .into_iter()
                .map(ScriptedReceiverResponse::HttpStatus),
            Some(hang_on_lookup),
        )
    }

    fn with_scripted_receiver_responses(
        receiver_exists: bool,
        responses: impl IntoIterator<Item = ScriptedReceiverResponse>,
        hang_on_lookup: Option<usize>,
    ) -> Self {
        Self::with_receiver_config(receiver_exists, responses, hang_on_lookup, 18, 6)
    }

    fn with_receiver_config(
        receiver_exists: bool,
        responses: impl IntoIterator<Item = ScriptedReceiverResponse>,
        hang_on_lookup: Option<usize>,
        mainnet_decimals: u8,
        testnet_decimals: u8,
    ) -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let (stop, stopped) = mpsc::channel();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let server_requests = requests.clone();
        let mut receiver_responses = responses.into_iter().collect::<VecDeque<_>>();
        let server = std::thread::spawn(move || {
            let mut receiver_lookups = 0;
            while matches!(stopped.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                let (mut stream, _) = match listener.accept() {
                    Ok(connection) => connection,
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(1));
                        continue;
                    }
                    Err(err) => panic!("accept: {err}"),
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut reader = BufReader::new(&mut stream);
                // Reject HTTPS tunnels locally, including the optional update check.
                let mut request_line = String::new();
                reader.read_line(&mut request_line).unwrap();
                if request_line.starts_with("CONNECT ") {
                    if !request_line.starts_with("CONNECT api.github.com:443 ") {
                        server_requests.lock().unwrap().push(json!(request_line));
                    }
                    continue;
                }
                let request_path = request_line
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/")
                    .to_owned();
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':')
                        && name.eq_ignore_ascii_case("content-length")
                    {
                        length = value.trim().parse::<usize>().unwrap();
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let mut request: Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(request["method"], "query", "unexpected RPC: {request}");
                request
                    .as_object_mut()
                    .unwrap()
                    .insert("_path".to_owned(), json!(request_path));
                let params = &request["params"];
                let is_receiver_lookup = params["request_type"] == "view_account"
                    && params["account_id"] == "receiver.near";
                if is_receiver_lookup {
                    receiver_lookups += 1;
                }
                server_requests.lock().unwrap().push(request.clone());
                if is_receiver_lookup && hang_on_lookup == Some(receiver_lookups) {
                    drop(reader);
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_secs(30));
                        drop(stream);
                    });
                    continue;
                }
                if is_receiver_lookup && let Some(scripted) = receiver_responses.pop_front() {
                    match scripted {
                        ScriptedReceiverResponse::HttpStatus(status) => {
                            let reason = match status {
                                429 => "Too Many Requests",
                                503 => "Service Unavailable",
                                _ => panic!("unexpected scripted status: {status}"),
                            };
                            write!(
                                stream,
                                "HTTP/1.1 {status} {reason}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            )
                            .unwrap();
                            continue;
                        }
                        ScriptedReceiverResponse::NoSyncedBlocks => {
                            let mut response = json!({"error": {
                                "code": -32000, "message": "Server error",
                                "data": "There are no fully synchronized blocks on the node yet",
                                "name": "HANDLER_ERROR",
                                "cause": {"name": "NO_SYNCED_BLOCKS"}
                            }});
                            response["jsonrpc"] = json!("2.0");
                            response["id"] = request["id"].clone();
                            let response = response.to_string();
                            write!(
                                stream,
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                response.len(),
                                response
                            )
                            .unwrap();
                            continue;
                        }
                    }
                }
                let hash = near_primitives::hash::CryptoHash::default();
                let mut response = match params["request_type"].as_str().unwrap() {
                    "view_account" if !receiver_exists && params["account_id"] != "ft.near" => {
                        json!({"error": {
                            "code": -32000, "message": "Server error",
                            "data": "account does not exist", "name": "HANDLER_ERROR",
                            "cause": {"name": "UNKNOWN_ACCOUNT", "info": {
                                "requested_account_id": params["account_id"],
                                "block_height": 1, "block_hash": hash
                            }}
                        }})
                    }
                    "view_account" => json!({"result": {
                        "amount": "1000000000000000000000000", "locked": "0",
                        "storage_usage": 0, "code_hash": hash,
                        "block_height": 1, "block_hash": hash
                    }}),
                    "call_function" => {
                        let result = match params["method_name"].as_str().unwrap() {
                            "ft_metadata" => json!({
                                "symbol": "TEST",
                                "decimals": if request_path == "/mainnet/" {
                                    mainnet_decimals
                                } else if request_path == "/testnet/" {
                                    testnet_decimals
                                } else {
                                    0
                                }
                            }),
                            "storage_balance_of" => json!({"total": "1", "available": "0"}),
                            method => panic!("unexpected view method: {method}"),
                        };
                        json!({"result": {
                            "result": serde_json::to_vec(&result).unwrap(), "logs": [],
                            "block_height": 1, "block_hash": hash
                        }})
                    }
                    other => panic!("unexpected query: {other}"),
                };
                response["jsonrpc"] = json!("2.0");
                response["id"] = request["id"].clone();
                let response = response.to_string();
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", response.len(), response).unwrap();
            }
        });
        let home = tempfile::tempdir().unwrap();
        let config_dir = if cfg!(target_os = "macos") {
            home.path().join("Library/Application Support/near-cli")
        } else {
            home.path().join("near-cli")
        };
        std::fs::create_dir_all(&config_dir).unwrap();
        let mut config = Config {
            credentials_home_dir: home.path().join("credentials"),
            ..Config::default()
        };
        let mut network = config.network_connection.remove("mainnet").unwrap();
        network.rpc_url = format!("http://{address}/").parse().unwrap();
        network.rpc_api_key = None;
        config.network_connection.clear();
        config
            .network_connection
            .insert("mainnet".to_owned(), network);
        std::fs::create_dir_all(&config.credentials_home_dir).unwrap();
        std::fs::write(
            config.credentials_home_dir.join("ft_contracts.json"),
            r#"[{"contract":"ft.near","symbol":"TEST","decimals":0}]"#,
        )
        .unwrap();
        std::fs::write(
            config_dir.join("config.toml"),
            toml::to_string(&config.into_latest_version()).unwrap(),
        )
        .unwrap();
        Self {
            home,
            proxy: format!("http://{address}"),
            requests,
            rpc_address: address,
            stop,
            server: Some(server),
        }
    }

    fn receiver_view_account_requests(&self) -> usize {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|request| {
                request["params"]["request_type"] == "view_account"
                    && request["params"]["account_id"] == "receiver.near"
            })
            .count()
    }

    fn new_cross_network(mainnet_decimals: u8, testnet_decimals: u8) -> Self {
        let fixture = Self::new_with_decimals(true, mainnet_decimals, testnet_decimals);
        let mut config = Config {
            credentials_home_dir: fixture.home.path().join("credentials"),
            ..Config::default()
        };
        let mut mainnet = config.network_connection.remove("mainnet").unwrap();
        let mut testnet = config.network_connection.remove("testnet").unwrap();
        mainnet.rpc_url = format!("http://{}/mainnet/", fixture.rpc_address)
            .parse()
            .unwrap();
        testnet.rpc_url = format!("http://{}/testnet/", fixture.rpc_address)
            .parse()
            .unwrap();
        mainnet.rpc_api_key = None;
        testnet.rpc_api_key = None;
        config.network_connection.clear();
        config
            .network_connection
            .insert("mainnet".to_owned(), mainnet);
        config
            .network_connection
            .insert("testnet".to_owned(), testnet);
        let config_dir = if cfg!(target_os = "macos") {
            fixture
                .home
                .path()
                .join("Library/Application Support/near-cli")
        } else {
            fixture.home.path().join("near-cli")
        };
        std::fs::write(
            config_dir.join("config.toml"),
            toml::to_string(&config.into_latest_version()).unwrap(),
        )
        .unwrap();
        fixture
    }

    fn run(
        &self,
        transfer: &str,
        receiver: &str,
        offline: bool,
        quiet: bool,
        piped: bool,
    ) -> Output {
        self.run_with_teach_me(transfer, receiver, offline, quiet, piped, false)
    }

    fn run_with_teach_me(
        &self,
        transfer: &str,
        receiver: &str,
        offline: bool,
        quiet: bool,
        piped: bool,
        teach_me: bool,
    ) -> Output {
        self.run_with_options(
            transfer, receiver, "1 TEST", offline, quiet, piped, "mainnet", teach_me,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn run_network(
        &self,
        transfer: &str,
        receiver: &str,
        ft_amount: &str,
        offline: bool,
        quiet: bool,
        piped: bool,
        network_name: &str,
    ) -> Output {
        self.run_with_options(
            transfer,
            receiver,
            ft_amount,
            offline,
            quiet,
            piped,
            network_name,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn run_with_options(
        &self,
        transfer: &str,
        receiver: &str,
        ft_amount: &str,
        offline: bool,
        quiet: bool,
        piped: bool,
        network_name: &str,
        teach_me: bool,
    ) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_near"));
        command
            .current_dir(self.home.path())
            .env("HOME", self.home.path())
            .env("XDG_CONFIG_HOME", self.home.path())
            .env("APPDATA", self.home.path())
            .env("TMPDIR", self.home.path())
            .env("HTTPS_PROXY", &self.proxy)
            .env("https_proxy", &self.proxy)
            .env("NO_PROXY", "127.0.0.1")
            .env("no_proxy", "127.0.0.1")
            .env("NO_COLOR", "1")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if teach_me {
            command.arg("--teach-me");
        }
        if offline {
            command.arg("--offline");
        }
        if quiet {
            command.arg("--quiet");
        }
        command.args(["tokens", "sender.near", transfer]);
        match transfer {
            "send-near" => {
                command.args([receiver, "1 NEAR"]);
            }
            "send-ft" | "send-ft-call" => {
                command.args(["ft.near", receiver, ft_amount, "memo", ""]);
                if transfer == "send-ft-call" {
                    command.args(["msg-args", "{}"]);
                }
            }
            "send-nft" => {
                command.args(["nft.near", receiver, "token-1"]);
            }
            _ => panic!("unexpected transfer: {transfer}"),
        }
        command.args([
            "network-config",
            network_name,
            "sign-later",
            "--signer-public-key",
            "ed25519:6E8sCci9badyRkXb3JoRpBj5p8C6Tw41ELDZoiihKEtp",
            "--nonce",
            "0",
            "--block-hash",
            "11111111111111111111111111111111",
            "display",
        ]);
        command.stdin(if piped { Stdio::piped() } else { Stdio::null() });
        let mut child = command.spawn().unwrap();
        if piped {
            // Piped approval text must never count as an interactive confirmation.
            let _ = child.stdin.take().unwrap().write_all(b"yes\n");
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while child.try_wait().unwrap().is_none() {
            if std::time::Instant::now() >= deadline {
                child.kill().unwrap();
                let output = child.wait_with_output().unwrap();
                panic!(
                    "{transfer} hung with non-TTY stdin: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        child.wait_with_output().unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        self.server.take().unwrap().join().unwrap();
    }
}

const TRANSFERS: [&str; 4] = ["send-near", "send-ft", "send-ft-call", "send-nft"];

fn assert_rejected(output: &Output, warning: &str) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "unexpected success: {stderr}");
    assert!(stderr.contains(warning), "missing warning: {stderr}");
    assert!(
        stderr.contains("stdin is not a terminal"),
        "missing actionable error: {stderr}"
    );
    assert!(
        stderr.contains("interactive terminal"),
        "missing recovery advice: {stderr}"
    );
    assert!(
        !stderr.contains("Do you want to proceed?"),
        "prompt attempted: {stderr}"
    );
    assert!(
        !stderr.contains("Unsigned transaction:"),
        "transaction constructed: {stderr}"
    );
    assert!(!String::from_utf8_lossy(&output.stdout).contains("Transaction hash to sign:"));
}

#[test]
fn non_tty_offline_and_wrong_network_warnings_fail_for_every_transfer() {
    let fixture = Fixture::new(true);
    for transfer in TRANSFERS {
        for piped in [false, true] {
            assert_rejected(
                &fixture.run(transfer, "receiver.near", true, false, piped),
                "Skipping account validation for <receiver.near> on <mainnet> in offline mode.",
            );
            assert_rejected(
                &fixture.run(transfer, "receiver.testnet", true, false, piped),
                "<receiver.testnet> looks like it belongs to a different network than <mainnet>.",
            );
        }
    }
    assert!(
        fixture.requests.lock().unwrap().is_empty(),
        "offline mode made RPC requests"
    );
}

#[test]
fn non_tty_missing_recipients_fail_before_signing_for_every_transfer() {
    let fixture = Fixture::new(false);
    for transfer in TRANSFERS {
        for piped in [false, true] {
            let start = fixture.requests.lock().unwrap().len();
            assert_rejected(
                &fixture.run(transfer, "receiver.near", false, false, piped),
                "<receiver.near> does not exist on <mainnet>.",
            );
            let requests = fixture.requests.lock().unwrap();
            let requests = &requests[start..];
            assert_eq!(
                requests
                    .iter()
                    .filter(|r| r["params"]["account_id"] == "receiver.near")
                    .count(),
                1
            );
            assert!(
                !requests
                    .iter()
                    .any(|r| r["params"]["method_name"] == "storage_balance_of"),
                "transfer construction continued after failed recipient validation"
            );
        }
    }
}

#[test]
fn send_near_does_not_fetch_ft_suggestions() {
    let fixture = Fixture::new(true);
    let history = fixture.home.path().join("credentials/ft_contracts.json");
    for contents in [None, Some("[]"), Some("invalid")] {
        match contents {
            None => std::fs::remove_file(&history).unwrap(),
            Some(text) => std::fs::write(&history, text).unwrap(),
        }
        let output = fixture.run("send-near", "receiver.near", false, false, false);
        assert!(output.status.success(), "{output:?}");
        assert_eq!(std::fs::read_to_string(&history).ok().as_deref(), contents);
        let mut requests = fixture.requests.lock().unwrap();
        assert_eq!(requests.len(), 1, "unexpected requests: {requests:?}");
        assert_eq!(requests[0]["params"]["request_type"], "view_account");
        requests.clear();
    }
}

#[test]
fn non_tty_valid_recipients_still_prepare_each_transfer() {
    let fixture = Fixture::new(true);
    for transfer in TRANSFERS {
        let output = fixture.run(transfer, "receiver.near", false, false, false);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{transfer}: {stderr}");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let encoded = stdout
            .split("Unsigned transaction (serialized as base64):\n")
            .nth(1)
            .unwrap()
            .lines()
            .next()
            .unwrap();
        let transaction = encoded
            .parse::<near_cli_rs::types::transaction::TransactionAsBase64>()
            .unwrap()
            .inner;
        assert_eq!(transaction.signer_id.as_str(), "sender.near");
        match transaction.actions.as_slice() {
            [near_primitives::transaction::Action::Transfer(action)] if transfer == "send-near" => {
                assert_eq!(transaction.receiver_id.as_str(), "receiver.near");
                assert_eq!(action.deposit, near_token::NearToken::from_near(1));
            }
            [near_primitives::transaction::Action::FunctionCall(action)] => {
                assert_eq!(
                    transaction.receiver_id.as_str(),
                    if transfer == "send-nft" {
                        "nft.near"
                    } else {
                        "ft.near"
                    }
                );
                assert_eq!(
                    action.method_name,
                    match transfer {
                        "send-ft" => "ft_transfer",
                        "send-ft-call" => "ft_transfer_call",
                        "send-nft" => "nft_transfer",
                        _ => panic!("unexpected function call"),
                    }
                );
                let args: Value = serde_json::from_slice(&action.args).unwrap();
                assert_eq!(args["receiver_id"], "receiver.near");
            }
            actions => panic!("unexpected {transfer} actions: {actions:?}"),
        }
    }
    let requests = fixture.requests.lock().unwrap();
    assert_eq!(
        requests
            .iter()
            .filter(|r| r["params"]["request_type"] == "view_account"
                && r["params"]["account_id"] == "receiver.near")
            .count(),
        4
    );
}

fn assert_prepared_unsigned_send_near(output: &Output) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let encoded = stdout
        .split("Unsigned transaction (serialized as base64):\n")
        .nth(1)
        .unwrap()
        .lines()
        .next()
        .unwrap();
    let transaction = encoded
        .parse::<near_cli_rs::types::transaction::TransactionAsBase64>()
        .unwrap()
        .inner;
    assert_eq!(transaction.signer_id.as_str(), "sender.near");
    assert_eq!(transaction.receiver_id.as_str(), "receiver.near");
    match transaction.actions.as_slice() {
        [near_primitives::transaction::Action::Transfer(action)] => {
            assert_eq!(action.deposit, near_token::NearToken::from_near(1));
        }
        actions => panic!("unexpected send-near actions: {actions:?}"),
    }
}

#[test]
fn ft_transfers_use_selected_network_token_decimals() {
    for (mainnet_decimals, testnet_decimals, ft_amount, expected_amount) in [
        (18, 6, "1 TEST", "1000000"),
        (6, 18, "0.0000001 TEST", "100000000000"),
    ] {
        let mut observed_amounts = Vec::new();
        let mut testnet_metadata_requests = Vec::new();
        for (transfer, method_name) in [
            ("send-ft", "ft_transfer"),
            ("send-ft-call", "ft_transfer_call"),
        ] {
            let fixture = Fixture::new_cross_network(mainnet_decimals, testnet_decimals);
            let output = fixture.run_network(
                transfer,
                "receiver.testnet",
                ft_amount,
                false,
                false,
                false,
                "testnet",
            );
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                output.status.success(),
                "{transfer} ({ft_amount}): {stderr}"
            );
            let stdout = String::from_utf8_lossy(&output.stdout);
            let encoded = stdout
                .split("Unsigned transaction (serialized as base64):\n")
                .nth(1)
                .unwrap()
                .lines()
                .next()
                .unwrap();
            let transaction = encoded
                .parse::<near_cli_rs::types::transaction::TransactionAsBase64>()
                .unwrap()
                .inner;
            let action = transaction
                .actions
                .iter()
                .find_map(|action| match action {
                    near_primitives::transaction::Action::FunctionCall(action)
                        if action.method_name.starts_with("ft_transfer") =>
                    {
                        Some(action)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{transfer}: expected an FT transfer action"));
            assert_eq!(action.method_name, method_name, "{transfer}");
            let args: Value = serde_json::from_slice(&action.args).unwrap();
            observed_amounts.push((transfer, args["amount"].clone()));

            let requests = fixture.requests.lock().unwrap();
            assert!(requests.iter().any(|request| {
                request["_path"] == "/mainnet/" && request["params"]["method_name"] == "ft_metadata"
            }));
            testnet_metadata_requests.push((
                transfer,
                requests.iter().any(|request| {
                    request["_path"] == "/testnet/"
                        && request["params"]["method_name"] == "ft_metadata"
                }),
            ));
        }
        assert_eq!(
            observed_amounts,
            vec![
                ("send-ft", json!(expected_amount)),
                ("send-ft-call", json!(expected_amount)),
            ]
        );
        assert!(
            testnet_metadata_requests
                .iter()
                .all(|(_, queried)| *queried),
            "testnet FT metadata was not queried for: {}",
            testnet_metadata_requests
                .iter()
                .filter(|(_, queried)| !queried)
                .map(|(transfer, _)| *transfer)
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
}

#[test]
fn explicit_quiet_mode_preserves_existing_validation_opt_out() {
    let fixture = Fixture::new(false);
    for transfer in TRANSFERS {
        let output = fixture.run(transfer, "receiver.testnet", true, true, false);
        assert!(
            output.status.success(),
            "{transfer}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            String::from_utf8_lossy(&output.stdout)
                .contains("Unsigned transaction (serialized as base64):")
        );
    }
    assert!(fixture.requests.lock().unwrap().is_empty());
}

#[test]
fn non_tty_send_near_recovers_after_one_rate_limit() {
    let fixture = Fixture::with_scripted_receiver_statuses(true, [429]);
    let start = Instant::now();
    let output = fixture.run("send-near", "receiver.near", false, false, false);
    let elapsed = start.elapsed();

    assert!(
        elapsed < Duration::from_secs(2),
        "one rate-limit retry took {elapsed:?}"
    );
    assert_prepared_unsigned_send_near(&output);
    assert_eq!(fixture.receiver_view_account_requests(), 2);
}

#[test]
fn non_tty_send_near_bounds_persistent_rate_limit_retries() {
    let fixture = Fixture::with_scripted_receiver_statuses(true, [429; 6]);
    let start = Instant::now();
    let output = fixture.run("send-near", "receiver.near", false, false, false);
    let elapsed = start.elapsed();
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        elapsed < Duration::from_secs(7),
        "persistent rate-limit retries took {elapsed:?}"
    );
    assert!(!output.status.success(), "unexpected success: {stderr}");
    assert!(
        stderr.contains("rate-limited"),
        "missing rate limit: {stderr}"
    );
    assert!(
        stderr.contains(&fixture.proxy),
        "missing RPC endpoint: {stderr}"
    );
    assert!(
        stderr.contains("after 5 attempts"),
        "missing attempt count: {stderr}"
    );
    assert!(
        !String::from_utf8_lossy(&output.stdout)
            .contains("Unsigned transaction (serialized as base64):"),
        "transaction was prepared after recipient validation failed"
    );
    assert!(
        !String::from_utf8_lossy(&output.stdout).contains("Transaction hash to sign:"),
        "transaction reached the signing step after recipient validation failed"
    );
    assert!(fixture.receiver_view_account_requests() <= 6);
}

#[test]
fn non_tty_send_near_does_not_duplicate_retry_notice_in_teach_me_mode() {
    let fixture = Fixture::with_scripted_receiver_statuses(true, [429; 6]);
    let output = fixture.run_with_teach_me("send-near", "receiver.near", false, false, false, true);
    let combined_output = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    assert!(
        !output.status.success(),
        "unexpected success: {combined_output}"
    );
    assert_eq!(
        combined_output.matches("(attempt 1)").count(),
        1,
        "retry notice appeared more than once: {combined_output}"
    );
    assert!(fixture.receiver_view_account_requests() <= 6);
}

#[test]
fn non_tty_send_near_bounds_a_hanging_retry() {
    let fixture = Fixture::with_hanging_receiver_lookup(true, [429], 2);
    let start = Instant::now();
    let output = fixture.run("send-near", "receiver.near", false, false, false);
    let elapsed = start.elapsed();
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        elapsed < Duration::from_secs(7),
        "hanging account lookup took {elapsed:?}"
    );
    assert!(!output.status.success(), "unexpected success: {stderr}");
    assert_eq!(fixture.receiver_view_account_requests(), 2);
    assert!(
        stderr.contains("did not finish within the 5 s retry budget"),
        "missing timeout warning: {stderr}"
    );
    assert!(
        stderr.contains(&fixture.proxy),
        "missing RPC endpoint: {stderr}"
    );
    assert!(
        !String::from_utf8_lossy(&output.stdout)
            .contains("Unsigned transaction (serialized as base64):"),
        "transaction was prepared after recipient validation timed out"
    );
    assert!(
        !String::from_utf8_lossy(&output.stdout).contains("Transaction hash to sign:"),
        "transaction reached the signing step after recipient validation timed out"
    );
}

#[test]
fn non_tty_send_near_bounds_a_hanging_initial_lookup() {
    let fixture = Fixture::with_hanging_receiver_lookup(true, [], 1);
    let start = Instant::now();
    let output = fixture.run("send-near", "receiver.near", false, false, false);
    let elapsed = start.elapsed();
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        elapsed < Duration::from_secs(7),
        "hanging initial account lookup took {elapsed:?}"
    );
    assert!(!output.status.success(), "unexpected success: {stderr}");
    assert_eq!(fixture.receiver_view_account_requests(), 1);
    assert!(
        stderr.contains("did not finish within the 5 s retry budget"),
        "missing timeout warning: {stderr}"
    );
    assert!(
        stderr.contains(&fixture.proxy),
        "missing RPC endpoint: {stderr}"
    );
    assert!(
        !String::from_utf8_lossy(&output.stdout)
            .contains("Unsigned transaction (serialized as base64):"),
        "transaction was prepared after recipient validation timed out"
    );
    assert!(
        !String::from_utf8_lossy(&output.stdout).contains("Transaction hash to sign:"),
        "transaction reached the signing step after recipient validation timed out"
    );
}

#[test]
fn non_tty_send_near_recovers_after_one_unavailable_response() {
    let fixture = Fixture::with_scripted_receiver_statuses(true, [503]);
    let start = Instant::now();
    let output = fixture.run("send-near", "receiver.near", false, false, false);
    let elapsed = start.elapsed();

    assert!(
        elapsed < Duration::from_secs(2),
        "one unavailable-response retry took {elapsed:?}"
    );
    assert_prepared_unsigned_send_near(&output);
    assert_eq!(fixture.receiver_view_account_requests(), 2);
}

#[test]
fn non_tty_send_near_recovers_after_no_synced_blocks() {
    let fixture = Fixture::with_scripted_receiver_responses(
        true,
        [ScriptedReceiverResponse::NoSyncedBlocks],
        None,
    );
    let start = Instant::now();
    let output = fixture.run("send-near", "receiver.near", false, false, false);
    let elapsed = start.elapsed();

    assert!(
        elapsed < Duration::from_secs(2),
        "one NoSyncedBlocks retry took {elapsed:?}"
    );
    assert_prepared_unsigned_send_near(&output);
    assert_eq!(fixture.receiver_view_account_requests(), 2);
}
