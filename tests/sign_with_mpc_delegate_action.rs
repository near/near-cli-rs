use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    process::{Command, Output, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};

use near_cli_rs::{
    config::Config,
    transaction_signature_options::sign_with_mpc::mpc_sign_request::{
        MpcSignPayload, MpcSignRequest,
    },
    types::signed_delegate_action::SignedDelegateActionAsBase64,
};
use near_primitives::{
    action::delegate::SignedDelegateAction,
    borsh::BorshDeserialize,
    hash::CryptoHash,
    transaction::{Action, SignedTransaction},
    views::{
        ExecutionMetadataView, ExecutionOutcomeView, ExecutionOutcomeWithIdView,
        ExecutionStatusView, FinalExecutionOutcomeView, FinalExecutionOutcomeViewEnum,
        FinalExecutionStatus, SignedTransactionView, TransactionEnvelopeView, TxExecutionStatus,
    },
};
use serde_json::{Value, json};

const ADMIN_ACCOUNT_ID: &str = "admin.testnet";
const CONTROLLABLE_ACCOUNT_ID: &str = "controllable.testnet";
const MPC_CONTRACT_ID: &str = "mpc.testnet";
const RECEIVER_ACCOUNT_ID: &str = "receiver.testnet";
const BLOCK_HEIGHT: u64 = 1000;

struct RpcFixture {
    home: tempfile::TempDir,
    address: SocketAddr,
    admin_secret_key: near_crypto::SecretKey,
    admin_public_key: near_crypto::PublicKey,
    mpc_public_key: near_crypto::PublicKey,
    requests: Arc<Mutex<Vec<Value>>>,
    broadcasts: Arc<Mutex<Vec<SignedTransaction>>>,
    relayer_requests: Arc<Mutex<Vec<Value>>>,
    stop: mpsc::Sender<()>,
    server: Option<thread::JoinHandle<()>>,
}

impl RpcFixture {
    fn new(with_relayer: bool) -> Self {
        let admin_secret_key =
            near_crypto::SecretKey::from_seed(near_crypto::KeyType::ED25519, "test-admin-key");
        let mpc_secret_key =
            near_crypto::SecretKey::from_seed(near_crypto::KeyType::ED25519, "test-mpc-key");
        let admin_public_key = admin_secret_key.public_key();
        let mpc_public_key = mpc_secret_key.public_key();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let (stop, stopped) = mpsc::channel();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let broadcasts = Arc::new(Mutex::new(Vec::new()));
        let relayer_requests = Arc::new(Mutex::new(Vec::new()));

        let server = thread::spawn({
            let requests = requests.clone();
            let broadcasts = broadcasts.clone();
            let relayer_requests = relayer_requests.clone();
            let mpc_secret_key = mpc_secret_key.clone();
            let mpc_public_key = mpc_public_key.clone();
            move || loop {
                if stopped.try_recv().is_ok() {
                    break;
                }

                let (mut stream, _) = match listener.accept() {
                    Ok(connection) => connection,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(1));
                        continue;
                    }
                    Err(error) => panic!("accept failed: {error}"),
                };
                // On macOS the connection inherits the non-blocking mode of the listener.
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();

                let Some((method, path, request)) = read_request(&stream) else {
                    continue;
                };
                if method == "CONNECT" {
                    continue;
                }

                if path == "/relayer" {
                    relayer_requests.lock().unwrap().push(request);
                    write_json_response(&mut stream, json!({"result": "accepted"}));
                    continue;
                }

                requests.lock().unwrap().push(request.clone());
                let result = match request["method"].as_str().unwrap() {
                    "query" => {
                        let params = &request["params"];
                        match params["request_type"].as_str().unwrap() {
                            "call_function" => {
                                assert_eq!(params["method_name"], "derived_public_key");
                                json!({
                                    "result": serde_json::to_vec(&json!(mpc_public_key.to_string())).unwrap(),
                                    "logs": [],
                                    "block_height": BLOCK_HEIGHT,
                                    "block_hash": CryptoHash::default()
                                })
                            }
                            "view_access_key" => json!({
                                "nonce": 0,
                                "permission": "FullAccess",
                                "block_height": BLOCK_HEIGHT,
                                "block_hash": CryptoHash::default()
                            }),
                            request_type => panic!("unexpected query type: {request_type}"),
                        }
                    }
                    "send_tx" => {
                        let transaction_bytes = near_primitives::serialize::from_base64(
                            request["params"]["signed_tx_base64"].as_str().unwrap(),
                        )
                        .unwrap();
                        let signed_transaction =
                            SignedTransaction::try_from_slice(&transaction_bytes).unwrap();
                        assert_eq!(
                            signed_transaction.transaction.signer_id().as_str(),
                            ADMIN_ACCOUNT_ID
                        );
                        assert_eq!(
                            signed_transaction.transaction.receiver_id().as_str(),
                            MPC_CONTRACT_ID
                        );
                        let Some(Action::FunctionCall(function_call)) =
                            signed_transaction.transaction.actions().first()
                        else {
                            panic!("expected the admin to broadcast an MPC sign function call");
                        };
                        assert_eq!(function_call.method_name, "sign");

                        let sign_request: MpcSignRequest =
                            serde_json::from_slice(&function_call.args).unwrap();
                        let payload = match sign_request.request.payload {
                            MpcSignPayload::Eddsa(payload) => payload,
                            MpcSignPayload::Ecdsa(_) => {
                                panic!("the ed25519 test key requires an Eddsa payload")
                            }
                        };
                        let signature = match mpc_secret_key.sign(&payload) {
                            near_crypto::Signature::ED25519(signature) => {
                                signature.to_bytes().to_vec()
                            }
                            _ => unreachable!("the fixture signs with an ed25519 key"),
                        };
                        let sign_result = serde_json::to_vec(&json!({
                            "scheme": "ED25519",
                            "signature": signature
                        }))
                        .unwrap();
                        let transaction_hash = signed_transaction.get_hash();
                        let transaction_outcome = ExecutionOutcomeWithIdView {
                            proof: Vec::new(),
                            block_hash: CryptoHash::default(),
                            id: transaction_hash,
                            outcome: ExecutionOutcomeView {
                                logs: Vec::new(),
                                receipt_ids: Vec::new(),
                                gas_burnt: near_primitives::types::Gas::ZERO,
                                tokens_burnt:
                                    near_cli_rs::types::near_token::NearToken::from_yoctonear(0)
                                        .into(),
                                executor_id: signed_transaction.transaction.signer_id().clone(),
                                status: ExecutionStatusView::SuccessValue(sign_result.clone()),
                                metadata: ExecutionMetadataView {
                                    version: 1,
                                    gas_profile: None,
                                    contracts: None,
                                },
                            },
                        };
                        let outcome = FinalExecutionOutcomeView {
                            status: FinalExecutionStatus::SuccessValue(sign_result),
                            transaction: TransactionEnvelopeView::Signed(
                                SignedTransactionView::from(signed_transaction.clone()),
                            ),
                            transaction_outcome,
                            receipts_outcome: Vec::new(),
                        };
                        broadcasts.lock().unwrap().push(signed_transaction);
                        serde_json::to_value(
                            near_jsonrpc_client::methods::send_tx::RpcTransactionResponse {
                                final_execution_outcome: Some(
                                    FinalExecutionOutcomeViewEnum::FinalExecutionOutcome(outcome),
                                ),
                                final_execution_status: TxExecutionStatus::Final,
                            },
                        )
                        .unwrap()
                    }
                    method => panic!("unexpected RPC method: {method}"),
                };
                write_json_response(
                    &mut stream,
                    json!({
                        "jsonrpc": "2.0",
                        "id": request["id"],
                        "result": result
                    }),
                );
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
        network.mpc_contract_account_id = Some(MPC_CONTRACT_ID.parse().unwrap());
        network.fastnear_url = None;
        network.nearblocks_url = None;
        network.coingecko_url = None;
        network.meta_transaction_relayer_url =
            with_relayer.then(|| format!("http://{address}/relayer").parse().unwrap());
        config.network_connection.clear();
        config
            .network_connection
            .insert("mainnet".to_owned(), network);
        std::fs::create_dir_all(&config.credentials_home_dir).unwrap();
        std::fs::write(config.credentials_home_dir.join("ft_contracts.json"), "[]").unwrap();
        std::fs::write(
            config_dir.join("config.toml"),
            toml::to_string(&config.into_latest_version()).unwrap(),
        )
        .unwrap();

        Self {
            home,
            address,
            admin_secret_key,
            admin_public_key,
            mpc_public_key,
            requests,
            broadcasts,
            relayer_requests,
            stop,
            server: Some(server),
        }
    }

    fn run(&self, args: &[&str]) -> Output {
        let proxy = format!("http://{}", self.address);
        let home = self.home.path();
        Command::new(env!("CARGO_BIN_EXE_near"))
            .current_dir(home)
            .env("HOME", home)
            .env("XDG_CONFIG_HOME", home)
            .env("APPDATA", home)
            .env("NO_COLOR", "1")
            .env("HTTP_PROXY", &proxy)
            .env("http_proxy", &proxy)
            .env("HTTPS_PROXY", &proxy)
            .env("https_proxy", &proxy)
            .env("NO_PROXY", "localhost,127.0.0.1")
            .env("no_proxy", "localhost,127.0.0.1")
            .env_remove("ALL_PROXY")
            .env_remove("all_proxy")
            .stdin(Stdio::null())
            .args(args)
            .output()
            .unwrap()
    }

    fn admin_private_key(&self) -> String {
        self.admin_secret_key.to_string()
    }

    fn assert_admin_sign_broadcast(&self) {
        let broadcasts = self.broadcasts.lock().unwrap();
        assert_eq!(
            broadcasts.len(),
            1,
            "expected one RPC transaction broadcast"
        );
        let transaction = &broadcasts[0];
        assert_eq!(
            transaction.transaction.signer_id().as_str(),
            ADMIN_ACCOUNT_ID
        );
        assert_eq!(
            transaction.transaction.receiver_id().as_str(),
            MPC_CONTRACT_ID
        );
        assert!(transaction.signature.verify(
            transaction.transaction.get_hash_and_size().0.as_ref(),
            &self.admin_public_key
        ));
        assert!(matches!(
            transaction.transaction.actions().first(),
            Some(Action::FunctionCall(function_call)) if function_call.method_name == "sign"
        ));
    }

    fn assert_access_key_lookups(&self) {
        let requests = self.requests.lock().unwrap();
        let access_key_queries = requests
            .iter()
            .filter(|request| {
                request["method"] == "query"
                    && request["params"]["request_type"] == "view_access_key"
            })
            .collect::<Vec<_>>();
        let lookup_pairs = access_key_queries
            .iter()
            .map(|request| {
                (
                    request["params"]["account_id"].as_str().unwrap(),
                    request["params"]["public_key"].as_str().unwrap(),
                )
            })
            .collect::<Vec<_>>();
        let mpc_public_key = self.mpc_public_key.to_string();
        let admin_public_key = self.admin_public_key.to_string();
        assert!(
            lookup_pairs.contains(&(CONTROLLABLE_ACCOUNT_ID, mpc_public_key.as_str())),
            "{lookup_pairs:?}"
        );
        assert!(
            lookup_pairs.contains(&(ADMIN_ACCOUNT_ID, admin_public_key.as_str())),
            "{lookup_pairs:?}"
        );
    }
}

impl Drop for RpcFixture {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        let _ = TcpStream::connect(self.address);
        self.server.take().unwrap().join().unwrap();
    }
}

fn read_request(stream: &TcpStream) -> Option<(String, String, Value)> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).ok()? == 0 {
        return None;
    }
    if request_line.starts_with("CONNECT ") {
        return Some(("CONNECT".to_string(), String::new(), Value::Null));
    }

    let mut content_length = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 || line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            content_length = value.trim().parse().ok()?;
        }
    }

    let mut body = vec![0; content_length];
    reader.read_exact(&mut body).ok()?;
    let request = serde_json::from_slice(&body).ok()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    Some((method, path, request))
}

fn write_json_response(stream: &mut TcpStream, response: Value) {
    let body = response.to_string();
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    )
    .unwrap();
}

fn construct_meta_transaction_args(admin_key: &str) -> Vec<String> {
    [
        "--quiet",
        "transaction",
        "construct-meta-transaction",
        CONTROLLABLE_ACCOUNT_ID,
        RECEIVER_ACCOUNT_ID,
        "add-action",
        "transfer",
        "0.01 NEAR",
        "skip",
        "network-config",
        "mainnet",
        "sign-with-mpc",
        ADMIN_ACCOUNT_ID,
        "ed25519",
        "derivation-path",
        "test/derivation/path",
        "prepaid-gas",
        "15 Tgas",
        "attached-deposit",
        "1 yoctoNEAR",
        "sign-mpc-with-plaintext-private-key",
    ]
    .into_iter()
    .map(str::to_owned)
    .chain([admin_key.to_owned(), "send".to_owned()])
    .collect()
}

fn construct_transaction_args(admin_key: &str) -> Vec<String> {
    [
        "--quiet",
        "transaction",
        "construct-transaction",
        CONTROLLABLE_ACCOUNT_ID,
        "receiver-id",
        RECEIVER_ACCOUNT_ID,
        "add-action",
        "transfer",
        "0.01 NEAR",
        "skip",
        "network-config",
        "mainnet",
        "sign-with-mpc",
        ADMIN_ACCOUNT_ID,
        "ed25519",
        "derivation-path",
        "test/derivation/path",
        "prepaid-gas",
        "15 Tgas",
        "attached-deposit",
        "1 yoctoNEAR",
        "sign-mpc-with-plaintext-private-key",
    ]
    .into_iter()
    .map(str::to_owned)
    .chain([admin_key.to_owned(), "send".to_owned()])
    .collect()
}

fn run_command(fixture: &RpcFixture, args: Vec<String>) -> Output {
    fixture.run(&args.iter().map(String::as_str).collect::<Vec<_>>())
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn delegate_action_from_display(output: &Output) -> SignedDelegateAction {
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let encoded = text
        .split_once("Signed delegate action (serialized as base64):\n")
        .unwrap_or_else(|| panic!("no signed delegate action in output:\n{text}"))
        .1
        .lines()
        .next()
        .unwrap()
        .trim();
    encoded
        .parse::<SignedDelegateActionAsBase64>()
        .unwrap()
        .into()
}

fn assert_signed_controllable_delegate_action(
    signed_delegate_action: &SignedDelegateAction,
    fixture: &RpcFixture,
) {
    assert_signed_controllable_delegate_action_with_valid_for(
        signed_delegate_action,
        fixture,
        near_cli_rs::transaction_signature_options::META_TRANSACTION_VALID_FOR_DEFAULT,
    );
}

fn assert_signed_controllable_delegate_action_with_valid_for(
    signed_delegate_action: &SignedDelegateAction,
    fixture: &RpcFixture,
    valid_for: u64,
) {
    assert_eq!(
        signed_delegate_action.delegate_action.sender_id.as_str(),
        CONTROLLABLE_ACCOUNT_ID
    );
    assert_eq!(
        signed_delegate_action.delegate_action.receiver_id.as_str(),
        RECEIVER_ACCOUNT_ID
    );
    assert_eq!(
        signed_delegate_action.delegate_action.max_block_height,
        BLOCK_HEIGHT + valid_for
    );
    assert_eq!(
        signed_delegate_action.delegate_action.public_key,
        fixture.mpc_public_key
    );
    assert!(
        signed_delegate_action.signature.verify(
            signed_delegate_action
                .delegate_action
                .get_nep461_hash()
                .as_ref(),
            &signed_delegate_action.delegate_action.public_key
        )
    );
    assert!(matches!(
        signed_delegate_action.delegate_action.get_actions().first(),
        Some(Action::Transfer(_))
    ));
}

#[test]
fn construct_meta_transaction_signs_original_delegate_action_and_sends_only_admin_sign() {
    let fixture = RpcFixture::new(false);
    let admin_key = fixture.admin_private_key();
    let output = run_command(&fixture, construct_meta_transaction_args(&admin_key));
    assert_success(&output);

    fixture.assert_admin_sign_broadcast();
    fixture.assert_access_key_lookups();
    assert_signed_controllable_delegate_action(&delegate_action_from_display(&output), &fixture);
}

#[test]
fn construct_meta_transaction_honors_meta_transaction_valid_for() {
    let fixture = RpcFixture::new(false);
    let admin_key = fixture.admin_private_key();
    let mut args = construct_meta_transaction_args(&admin_key);
    let pos = args.iter().position(|arg| arg == "ed25519").unwrap();
    args.insert(pos, "10".to_owned());
    args.insert(pos, "--meta-transaction-valid-for".to_owned());

    let output = run_command(&fixture, args);
    assert_success(&output);

    fixture.assert_admin_sign_broadcast();
    fixture.assert_access_key_lookups();
    assert_signed_controllable_delegate_action_with_valid_for(
        &delegate_action_from_display(&output),
        &fixture,
        10,
    );
}

#[test]
fn configured_relayer_receives_the_signed_controllable_delegate_action() {
    let fixture = RpcFixture::new(true);
    let admin_key = fixture.admin_private_key();
    let output = run_command(&fixture, construct_transaction_args(&admin_key));
    assert_success(&output);

    let relayer_requests = fixture.relayer_requests.lock().unwrap();
    assert_eq!(relayer_requests.len(), 1);
    let signed_delegate_action: SignedDelegateAction =
        relayer_requests[0]["signed_delegate_action"]
            .as_str()
            .unwrap()
            .parse::<SignedDelegateActionAsBase64>()
            .unwrap()
            .into();
    assert_signed_controllable_delegate_action(&signed_delegate_action, &fixture);
    drop(relayer_requests);

    fixture.assert_admin_sign_broadcast();
    fixture.assert_access_key_lookups();
}
