#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Output, Stdio};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use near_cli_rs::config::Config;
use near_primitives::hash::CryptoHash;
use serde_json::{Value, json};

const TRANSFER: [&str; 9] = [
    "transaction",
    "construct-transaction",
    "sender.near",
    "receiver-id",
    "receiver.near",
    "add-action",
    "transfer",
    "1 NEAR",
    "skip",
];

const SEND_TX_ERROR: &str = "the node is shutting down";

/// Serves the access key query over RPC and answers `/relay` with a fixed status and body.
/// `send_tx` always fails, for the tests that send without the relayer.
/// An empty status closes the connection without an answer.
struct RelayerFixture {
    address: std::net::SocketAddr,
    relayed: Arc<Mutex<Vec<Value>>>,
    use_relayer: bool,
    stopping: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl RelayerFixture {
    fn new(relayer_status: &'static str, relayer_body: &'static str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let relayed = Arc::new(Mutex::new(Vec::new()));
        let stopping = Arc::new(AtomicBool::new(false));
        let worker = std::thread::spawn({
            let relayed = relayed.clone();
            let stopping = stopping.clone();
            move || {
                for connection in listener.incoming() {
                    let connection = connection.unwrap();
                    if stopping.load(Ordering::SeqCst) {
                        break;
                    }
                    let (path, request) = read_request(&connection);
                    if path == "/relay" {
                        relayed.lock().unwrap().push(request);
                        if !relayer_status.is_empty() {
                            respond(&connection, relayer_status, relayer_body);
                        }
                        continue;
                    }
                    if request["method"] == "send_tx" {
                        let response = json!({
                            "jsonrpc": "2.0",
                            "id": request["id"],
                            "error": {
                                "name": "HANDLER_ERROR",
                                "cause": {
                                    "name": "INTERNAL_ERROR",
                                    "info": {"debug_info": SEND_TX_ERROR},
                                },
                                "code": -32000,
                                "message": "Server error",
                                "data": SEND_TX_ERROR,
                            },
                        });
                        respond(&connection, "200 OK", &response.to_string());
                        continue;
                    }
                    assert_eq!(request["params"]["request_type"], "view_access_key");
                    let response = json!({
                        "jsonrpc": "2.0",
                        "id": request["id"],
                        "result": {
                            "nonce": 0,
                            "permission": "FullAccess",
                            "block_height": 10,
                            "block_hash": CryptoHash::default(),
                        },
                    });
                    respond(&connection, "200 OK", &response.to_string());
                }
            }
        });
        Self {
            address,
            relayed,
            use_relayer: true,
            stopping,
            worker: Some(worker),
        }
    }

    fn sign_and_send(&self, command: &[&str]) -> Output {
        let temp = tempfile::tempdir().unwrap();
        let config_dir = if cfg!(target_os = "macos") {
            temp.path().join("Library/Application Support/near-cli")
        } else {
            temp.path().join("near-cli")
        };
        std::fs::create_dir_all(&config_dir).unwrap();
        let mut config = Config {
            credentials_home_dir: temp.path().join("credentials"),
            ..Config::default()
        };
        let mut network = config.network_connection.remove("mainnet").unwrap();
        network.rpc_url = format!("http://{}/", self.address).parse().unwrap();
        network.meta_transaction_relayer_url = self
            .use_relayer
            .then(|| format!("http://{}/relay", self.address).parse().unwrap());
        config.network_connection.clear();
        config
            .network_connection
            .insert("mock".to_string(), network);
        std::fs::create_dir_all(&config.credentials_home_dir).unwrap();
        std::fs::write(
            config_dir.join("config.toml"),
            toml::to_string(&config.into_latest_version()).unwrap(),
        )
        .unwrap();

        let secret_key =
            near_crypto::SecretKey::from_seed(near_crypto::KeyType::ED25519, "relayer-test")
                .to_string();
        Command::new(env!("CARGO_BIN_EXE_near"))
            .current_dir(temp.path())
            .env("HOME", temp.path())
            .env("XDG_CONFIG_HOME", temp.path())
            .env("TMPDIR", temp.path())
            .env("NO_COLOR", "1")
            .env("HTTPS_PROXY", "http://127.0.0.1:1")
            .env("NO_PROXY", "127.0.0.1")
            .stdin(Stdio::null())
            .args(command)
            .args([
                "network-config",
                "mock",
                "sign-with-plaintext-private-key",
                &secret_key,
                "send",
            ])
            .output()
            .unwrap()
    }
}

impl Drop for RelayerFixture {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.address);
        let _ = self.worker.take().unwrap().join();
    }
}

fn read_request(connection: &TcpStream) -> (String, Value) {
    connection
        .set_read_timeout(Some(std::time::Duration::from_secs(10)))
        .unwrap();
    let mut reader = BufReader::new(connection);
    let mut request_line = String::new();
    reader.read_line(&mut request_line).unwrap();
    let path = request_line.split_whitespace().nth(1).unwrap().to_string();
    let mut content_length = 0;
    loop {
        let mut line = String::new();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        if let Some(length) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            content_length = length.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; content_length];
    reader.read_exact(&mut body).unwrap();
    (path, serde_json::from_slice(&body).unwrap())
}

fn respond(mut connection: &TcpStream, status: &str, body: &str) {
    write!(connection, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
}

#[test]
fn relayer_rejection_fails_and_reports_the_response_body() {
    for (status, body) in [
        (
            "400 Bad Request",
            r#"{"message":"receiver_id is not whitelisted"}"#,
        ),
        (
            "500 Internal Server Error",
            r#"{"message":"relayer key pool is empty"}"#,
        ),
    ] {
        for mode in [&[][..], &["--quiet"], &["--teach-me"]] {
            let relayer = RelayerFixture::new(status, body);
            let output = relayer.sign_and_send(&[mode, &TRANSFER].concat());
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(relayer.relayed.lock().unwrap().len(), 1, "{stderr}");
            assert_eq!(output.status.code(), Some(1), "{mode:?} {status}: {stderr}");
            assert!(stderr.contains(status), "{mode:?}: {stderr}");
            assert!(stderr.contains(body), "{mode:?}: {stderr}");
        }
    }
}

#[test]
fn relayer_failure_still_reports_where_the_new_key_was_saved() {
    for status in ["400 Bad Request", ""] {
        let relayer = RelayerFixture::new(status, "{}");
        let output = relayer.sign_and_send(&[
            "account",
            "add-key",
            "sender.near",
            "grant-full-access",
            "autogenerate-new-keypair",
            "save-to-legacy-keychain",
        ]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{status:?}: {stderr}");
        assert!(
            stderr.contains("The data for the access key is saved in a file"),
            "{status:?}: {stderr}"
        );
    }
}

#[test]
fn new_key_is_printed_when_the_transaction_fails_to_send() {
    let mut rpc = RelayerFixture::new("", "");
    rpc.use_relayer = false;
    let output = rpc.sign_and_send(&[
        "account",
        "add-key",
        "sender.near",
        "grant-full-access",
        "autogenerate-new-keypair",
        "print-to-terminal",
    ]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    let key = stderr.find("SECRET KEYPAIR: ed25519:");
    let error = stderr.find(SEND_TX_ERROR);
    assert!(key.is_some() && key < error, "{stderr}");
}

#[test]
fn relayer_success_exits_zero_and_prints_the_response() {
    let relayer = RelayerFixture::new("200 OK", r#"{"message":"relayed"}"#);
    let output = relayer.sign_and_send(&TRANSFER);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(
        stderr.contains(r#"Relayer Response text: {"message":"relayed"}"#),
        "{stderr}"
    );
    assert_eq!(relayer.relayed.lock().unwrap().len(), 1);
}
