mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Output, Stdio};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use borsh::BorshDeserialize;
use near_jsonrpc_client::{JsonRpcClient, methods};
use near_jsonrpc_primitives::types::query::{QueryResponseKind, RpcQueryError};
use near_primitives::action::GlobalContractIdentifier;
use near_primitives::errors::{ActionError, ActionErrorKind, FunctionCallError, TxExecutionError};
use near_primitives::transaction::{
    Action, EccTransaction, SignedTransaction, Transaction, TransactionV0, TransferAction,
};
use near_primitives::types::{AccountId, BlockReference, Finality};
use near_primitives::universal_state_init::{
    RawStateInit, UniversalStateInit, UniversalStateInitV1,
};
use near_primitives::views::{QueryRequest, TxExecutionStatus};
use serde_json::{Value, json};

/// Accepts a payload that starts with `y`: logs, returns `"ok"`. Refuses anything else with a
/// log and a panic.
const EXTERNAL_CALL_CONTRACT: &str = r#"
(module
  (import "env" "input" (func $input (param i64)))
  (import "env" "register_len" (func $register_len (param i64) (result i64)))
  (import "env" "read_register" (func $read_register (param i64 i64)))
  (import "env" "log_utf8" (func $log_utf8 (param i64 i64)))
  (import "env" "panic_utf8" (func $panic_utf8 (param i64 i64)))
  (import "env" "value_return" (func $value_return (param i64 i64)))
  (memory 1)
  (data (i32.const 0) "accepted payload")
  (data (i32.const 32) "checking payload")
  (data (i32.const 64) "refused by contract")
  (data (i32.const 96) "\"ok\"")
  (func (export "__external_call")
    (call $input (i64.const 0))
    (if (i64.eqz (call $register_len (i64.const 0)))
      (then (call $panic_utf8 (i64.const 19) (i64.const 64))))
    (call $read_register (i64.const 0) (i64.const 1024))
    (if (i32.eq (i32.load8_u (i32.const 1024)) (i32.const 121))
      (then
        (call $log_utf8 (i64.const 16) (i64.const 0))
        (call $value_return (i64.const 4) (i64.const 96))
        (return)))
    (call $log_utf8 (i64.const 16) (i64.const 32))
    (call $panic_utf8 (i64.const 19) (i64.const 64))))
"#;

const BLOCK_HASH: &str = "11111111111111111111111111111111";

fn near(config_home: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_near"))
        .current_dir(config_home)
        .env("XDG_CONFIG_HOME", config_home)
        .env("HOME", config_home)
        .env("APPDATA", config_home)
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .args(args)
        .output()
        .unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

async fn balance(client: &JsonRpcClient, account_id: &AccountId) -> u128 {
    let response = client
        .call(methods::query::RpcQueryRequest {
            block_reference: BlockReference::Finality(Finality::Final),
            request: QueryRequest::ViewAccount {
                account_id: account_id.clone(),
            },
        })
        .await
        .unwrap();
    match response.kind {
        QueryResponseKind::ViewAccount(account) => account.amount.as_yoctonear(),
        other => panic!("unexpected query response: {other:?}"),
    }
}

/// Starts a sandbox where `contract.near` runs [`EXTERNAL_CALL_CONTRACT`].
async fn deploy_contract() -> Result<(common::TestContext, AccountId), Box<dyn std::error::Error>> {
    let contract = near_sandbox::GenesisAccount::default_with_name("contract.near".parse()?);
    let ctx = common::prepare_tests_with_accounts(vec![contract.clone()]).await?;
    let wasm_path = ctx.temp_dir.path().join("external_call.wasm");
    std::fs::write(&wasm_path, wat::parse_str(EXTERNAL_CALL_CONTRACT)?)?;
    let deploy = near(
        &ctx.config_home,
        &[
            "contract",
            "deploy",
            contract.account_id.as_str(),
            "use-file",
            wasm_path.to_str().unwrap(),
            "without-init-call",
            "network-config",
            "sandbox",
            "sign-with-plaintext-private-key",
            &contract.private_key,
            "send",
        ],
    );
    assert!(
        deploy.status.success(),
        "deploy failed: {}",
        stderr(&deploy)
    );
    Ok((ctx, contract.account_id))
}

#[tokio::test]
async fn accepted_external_call_runs_and_is_paid_by_the_contract()
-> Result<(), Box<dyn std::error::Error>> {
    let (ctx, contract_id) = deploy_contract().await?;
    let client = JsonRpcClient::connect(ctx.sandbox.rpc_addr.as_str());
    let before = balance(&client, &contract_id).await;

    let output = near(
        &ctx.config_home,
        &[
            "contract",
            "call-function",
            "as-external-call",
            contract_id.as_str(),
            "text-args",
            "yes",
            "network-config",
            "sandbox",
            "send",
        ],
    );
    let stderr = stderr(&output);
    assert!(output.status.success(), "external call failed: {stderr}");
    assert!(
        stderr.contains("The contract accepts the external call in a dry run."),
        "{stderr}"
    );
    assert!(stderr.contains("accepted payload"), "{stderr}");
    assert!(
        stderr.contains("The external call to <contract.near> was accepted (3 byte payload)."),
        "{stderr}"
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "\"ok\"");
    assert!(
        balance(&client, &contract_id).await < before,
        "the contract pays for an accepted call"
    );
    Ok(())
}

#[tokio::test]
async fn refused_external_call_reports_the_reason_and_is_not_sent()
-> Result<(), Box<dyn std::error::Error>> {
    let (ctx, contract_id) = deploy_contract().await?;
    let client = JsonRpcClient::connect(ctx.sandbox.rpc_addr.as_str());
    let before = balance(&client, &contract_id).await;

    let output = near(
        &ctx.config_home,
        &[
            "contract",
            "call-function",
            "as-external-call",
            contract_id.as_str(),
            "text-args",
            "no",
            "network-config",
            "sandbox",
            "send",
        ],
    );
    let stderr = stderr(&output);
    assert!(
        !output.status.success(),
        "a refused call must fail: {stderr}"
    );
    assert!(stderr.contains("EXTERNAL_CALL_REFUSED"), "{stderr}");
    assert!(stderr.contains("refused by contract"), "{stderr}");
    assert!(stderr.contains("checking payload"), "{stderr}");
    assert!(!stderr.contains("Transaction ID"), "{stderr}");
    assert!(output.stdout.is_empty());
    assert_eq!(balance(&client, &contract_id).await, before, "nobody pays");
    Ok(())
}

/// A transfer creates an uninitialized universal account. The first external call carries its
/// state init, which installs global contract code before `__external_call` runs.
#[tokio::test]
async fn external_call_with_state_init_installs_a_universal_account()
-> Result<(), Box<dyn std::error::Error>> {
    let funder = near_sandbox::GenesisAccount::default_with_name("funder.near".parse()?);
    let ctx = common::prepare_tests_with_accounts(vec![funder.clone()]).await?;
    let client = JsonRpcClient::connect(ctx.sandbox.rpc_addr.as_str());
    let wasm = wat::parse_str(EXTERNAL_CALL_CONTRACT)?;
    let wasm_path = ctx.temp_dir.path().join("external_call.wasm");
    std::fs::write(&wasm_path, &wasm)?;

    let deploy = near(
        &ctx.config_home,
        &[
            "contract",
            "deploy-as-global",
            "use-file",
            wasm_path.to_str().unwrap(),
            "as-global-hash",
            funder.account_id.as_str(),
            "network-config",
            "sandbox",
            "sign-with-plaintext-private-key",
            &funder.private_key,
            "send",
        ],
    );
    assert!(
        deploy.status.success(),
        "global deploy failed: {}",
        stderr(&deploy)
    );

    let state_init = UniversalStateInit::V1(UniversalStateInitV1 {
        code: Some(GlobalContractIdentifier::CodeHash(
            near_primitives::hash::hash(&wasm),
        )),
        data: Default::default(),
        access_keys: Default::default(),
    })
    .to_raw();
    let account_id = near_primitives::utils::derive_universal_account_id(&state_init);
    transfer(&client, &funder, &account_id).await?;

    let state_init_base64 = near_primitives::serialize::to_base64(&state_init.0);
    let output = near(
        &ctx.config_home,
        &[
            "contract",
            "call-function",
            "as-external-call",
            account_id.as_str(),
            "text-args",
            "yes",
            "--state-init",
            &state_init_base64,
            "network-config",
            "sandbox",
            "send",
        ],
    );
    let stderr = stderr(&output);
    assert!(output.status.success(), "external call failed: {stderr}");
    assert!(
        stderr.contains(&format!(
            "The external call carried a state init for universal account <{account_id}>."
        )),
        "{stderr}"
    );
    assert!(stderr.contains("accepted payload"), "{stderr}");

    let response = client
        .call(methods::query::RpcQueryRequest {
            block_reference: BlockReference::Finality(Finality::Final),
            request: QueryRequest::ViewAccount {
                account_id: account_id.clone(),
            },
        })
        .await?;
    let QueryResponseKind::ViewAccount(account) = response.kind else {
        panic!("unexpected query response: {:?}", response.kind);
    };
    assert_eq!(
        account.global_contract_hash,
        Some(near_primitives::hash::hash(&wasm)),
        "the state init installed the global contract"
    );
    Ok(())
}

async fn transfer(
    client: &JsonRpcClient,
    funder: &near_sandbox::GenesisAccount,
    receiver_id: &AccountId,
) -> Result<(), Box<dyn std::error::Error>> {
    let signer = near_crypto::InMemorySigner::from_secret_key(
        funder.account_id.clone(),
        funder.private_key.parse()?,
    );
    let key = client
        .call(methods::query::RpcQueryRequest {
            block_reference: Finality::Final.into(),
            request: QueryRequest::ViewAccessKey {
                account_id: funder.account_id.clone(),
                public_key: signer.public_key(),
            },
        })
        .await?;
    let QueryResponseKind::AccessKey(access_key) = key.kind else {
        panic!("expected an access key view, got {:?}", key.kind);
    };
    let transaction = Transaction::V0(TransactionV0 {
        signer_id: funder.account_id.clone(),
        public_key: signer.public_key(),
        nonce: access_key.nonce + 1,
        receiver_id: receiver_id.clone(),
        block_hash: key.block_hash,
        actions: vec![Action::Transfer(TransferAction {
            deposit: near_token::NearToken::from_near(1),
        })],
    });
    let (hash, _) = transaction.get_hash_and_size();
    client
        .call(methods::send_tx::RpcSendTransactionRequest {
            signed_transaction: SignedTransaction::new(signer.sign(hash.as_ref()), transaction),
            wait_until: TxExecutionStatus::Final,
        })
        .await?;
    Ok(())
}

type Reply = (&'static str, Value);

/// Answers each JSON RPC request with `reply(request)` and records the requests.
struct RpcFixture {
    address: std::net::SocketAddr,
    requests: Arc<Mutex<Vec<Value>>>,
    stopping: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl RpcFixture {
    fn new(reply: impl Fn(&Value) -> Reply + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stopping = Arc::new(AtomicBool::new(false));
        let worker = std::thread::spawn({
            let requests = requests.clone();
            let stopping = stopping.clone();
            move || {
                for connection in listener.incoming() {
                    let mut connection = connection.unwrap();
                    if stopping.load(Ordering::SeqCst) {
                        break;
                    }
                    connection
                        .set_read_timeout(Some(std::time::Duration::from_secs(10)))
                        .unwrap();
                    let mut reader = BufReader::new(connection.try_clone().unwrap());
                    let mut content_length = 0;
                    loop {
                        let mut line = String::new();
                        reader.read_line(&mut line).unwrap();
                        if line == "\r\n" {
                            break;
                        }
                        if let Some(length) =
                            line.to_ascii_lowercase().strip_prefix("content-length:")
                        {
                            content_length = length.trim().parse().unwrap();
                        }
                    }
                    let mut body = vec![0; content_length];
                    reader.read_exact(&mut body).unwrap();
                    let request: Value = serde_json::from_slice(&body).unwrap();
                    requests.lock().unwrap().push(request.clone());
                    let (status, mut response) = reply(&request);
                    response["jsonrpc"] = json!("2.0");
                    response["id"] = request["id"].clone();
                    let body = response.to_string();
                    write!(connection, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
                }
            }
        });
        Self {
            address,
            requests,
            stopping,
            worker: Some(worker),
        }
    }

    fn methods(&self) -> Vec<String> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .map(|request| request["method"].as_str().unwrap().to_owned())
            .collect()
    }
}

impl Drop for RpcFixture {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.address);
        self.worker.take().unwrap().join().unwrap();
    }
}

fn mock_config(rpc_url: &str) -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let config_dir = if cfg!(target_os = "macos") {
        temp.path().join("Library/Application Support/near-cli")
    } else {
        temp.path().join("near-cli")
    };
    std::fs::create_dir_all(&config_dir).unwrap();
    let mut config = near_cli_rs::config::Config {
        credentials_home_dir: temp.path().join("credentials"),
        ..Default::default()
    };
    let mut network = config.network_connection.remove("testnet").unwrap();
    network.rpc_url = rpc_url.parse().unwrap();
    network.coingecko_url = None;
    config.network_connection.clear();
    config
        .network_connection
        .insert("mock".to_string(), network);
    std::fs::create_dir_all(&config.credentials_home_dir).unwrap();
    std::fs::write(config.credentials_home_dir.join("ft_contracts.json"), "[]").unwrap();
    std::fs::write(
        config_dir.join("config.toml"),
        toml::to_string(&config.into_latest_version()).unwrap(),
    )
    .unwrap();
    temp
}

fn call_function_ok() -> Reply {
    (
        "200 OK",
        json!({"result": {"result": [], "logs": ["accepted payload"], "block_height": 10, "block_hash": BLOCK_HASH}}),
    )
}

fn refused() -> Reply {
    let error = RpcQueryError::ExternalCallRefused {
        error: Box::new(TxExecutionError::ActionError(ActionError {
            index: Some(0),
            kind: ActionErrorKind::FunctionCallError(FunctionCallError::ExecutionError(
                "Smart contract panicked: nonce too low".to_string(),
            )),
        })),
        logs: vec!["checking payload".to_string()],
        block_height: 10,
        block_hash: BLOCK_HASH.parse().unwrap(),
    };
    let error = near_jsonrpc_primitives::errors::RpcError::from(error);
    ("200 OK", json!({ "error": error }))
}

fn send_external_call(rpc: &RpcFixture, contract_id: &str, extra: &[&str]) -> Output {
    let temp = mock_config(&format!("http://{}/", rpc.address));
    let mut args = vec![
        "contract",
        "call-function",
        "as-external-call",
        contract_id,
        "base64-args",
        "AQID",
    ];
    args.extend_from_slice(extra);
    args.extend_from_slice(&["network-config", "mock", "send"]);
    near(temp.path(), &args)
}

#[test]
fn dry_run_refusal_stops_before_sending() {
    let rpc = RpcFixture::new(|request| match request["method"].as_str() {
        Some("query") => refused(),
        method => panic!("unexpected method {method:?}"),
    });
    let output = send_external_call(&rpc, "contract.testnet", &[]);
    let stderr = stderr(&output);
    assert!(!output.status.success(), "{stderr}");
    assert!(stderr.contains("EXTERNAL_CALL_REFUSED"), "{stderr}");
    assert!(
        stderr.contains("Smart contract panicked: nonce too low"),
        "{stderr}"
    );
    assert!(stderr.contains("checking payload"), "{stderr}");
    assert_eq!(rpc.methods(), ["query"]);

    let request = &rpc.requests.lock().unwrap()[0];
    assert_eq!(request["params"]["request_type"], "call_function");
    assert_eq!(request["params"]["account_id"], "contract.testnet");
    assert_eq!(request["params"]["method_name"], "__external_call");
    assert_eq!(request["params"]["args_base64"], "AQID");
    assert!(request["params"].get("state_init").is_none());
}

#[test]
fn send_timeout_is_reported_as_probably_refused_and_not_retried() {
    let rpc = RpcFixture::new(|request| match request["method"].as_str() {
        Some("query") => call_function_ok(),
        Some("send_tx") => (
            "408 Request Timeout",
            json!({"error": {"name": "HANDLER_ERROR", "cause": {"name": "TIMEOUT_ERROR"}, "code": -32000, "message": "Server error"}}),
        ),
        method => panic!("unexpected method {method:?}"),
    });
    let output = send_external_call(
        &rpc,
        universal_account_id().as_str(),
        &["--state-init", &universal_state_init_base64()],
    );
    let stderr = stderr(&output);
    assert!(!output.status.success(), "{stderr}");
    assert!(stderr.contains("probably refused or dropped"), "{stderr}");
    assert_eq!(rpc.methods(), ["query", "send_tx"]);

    let requests = rpc.requests.lock().unwrap();
    assert_eq!(
        requests[0]["params"]["state_init"],
        json!({ "universal": universal_state_init_base64() })
    );
    let external_call = near_primitives::serialize::from_base64(
        requests[1]["params"]["external_call_base64"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let external_call = EccTransaction::try_from_slice(&external_call).unwrap();
    let (contract_id, payload, state_init) = external_call.into_parts();
    assert_eq!(contract_id, universal_account_id());
    assert_eq!(payload, [1, 2, 3]);
    assert_eq!(state_init, Some(universal_state_init()));
    assert_eq!(requests[1]["params"]["wait_until"], "FINAL");
}

fn universal_state_init() -> RawStateInit {
    UniversalStateInit::V1(UniversalStateInitV1 {
        code: Some(GlobalContractIdentifier::CodeHash(
            near_primitives::hash::CryptoHash([0x22; 32]),
        )),
        data: Default::default(),
        access_keys: Default::default(),
    })
    .to_raw()
}

fn universal_account_id() -> AccountId {
    near_primitives::utils::derive_universal_account_id(&universal_state_init())
}

fn universal_state_init_base64() -> String {
    near_primitives::serialize::to_base64(&universal_state_init().0)
}

#[test]
fn display_prints_the_external_call_without_any_rpc() {
    let temp = mock_config("http://127.0.0.1:9/");
    let account_id = universal_account_id();
    let state_init = universal_state_init_base64();
    let output = near(
        temp.path(),
        &[
            "--quiet",
            "contract",
            "call-function",
            "as-external-call",
            account_id.as_str(),
            "json-args",
            r#"{"a": 1}"#,
            "--state-init",
            &state_init,
            "network-config",
            "mock",
            "display",
        ],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    let bytes =
        near_primitives::serialize::from_base64(String::from_utf8(output.stdout).unwrap().trim())
            .unwrap();
    assert_eq!(
        EccTransaction::try_from_slice(&bytes).unwrap(),
        EccTransaction::new_with_state_init(
            account_id,
            br#"{"a":1}"#.to_vec(),
            Some(universal_state_init()),
        )
    );
}

#[test]
fn state_init_of_another_account_is_rejected_locally() {
    let temp = mock_config("http://127.0.0.1:9/");
    let output = near(
        temp.path(),
        &[
            "contract",
            "call-function",
            "as-external-call",
            "contract.testnet",
            "text-args",
            "yes",
            "--state-init",
            &universal_state_init_base64(),
            "network-config",
            "mock",
            "display",
        ],
    );
    let stderr = stderr(&output);
    assert!(!output.status.success(), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "The state init belongs to universal account <{}>, not to <contract.testnet>.",
            universal_account_id()
        )),
        "{stderr}"
    );
}
