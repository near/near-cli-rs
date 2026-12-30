//! Return values must be printed with the keys and numbers the contract returned.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Output, Stdio};

use near_cli_rs::config::Config;
use near_primitives::hash::CryptoHash;
use near_primitives::serialize::{from_base64, to_base64};
use near_primitives::transaction::SignedTransaction;
use near_primitives::views::SignedTransactionView;
use serde_json::{Value, json};

const CALL: &[&str] = &[
    "contract",
    "call-function",
    "as-transaction",
    "contract.near",
    "get",
    "json-args",
    "{}",
    "prepaid-gas",
    "30 Tgas",
    "attached-deposit",
    "0 NEAR",
    "sign-as",
    "alice.near",
    "network-config",
    "mock",
    "sign-with-plaintext-private-key",
];
const VIEW: &[&str] = &[
    "contract",
    "call-function",
    "as-read-only",
    "contract.near",
    "get",
    "json-args",
    "{}",
    "network-config",
    "mock",
    "now",
];
const VIEW_NFTS: &[&str] = &[
    "tokens",
    "alice.near",
    "view-nft-assets",
    "contract.near",
    "network-config",
    "mock",
    "now",
];

fn read_json_body(connection: &TcpStream) -> Value {
    connection
        .set_read_timeout(Some(std::time::Duration::from_secs(10)))
        .unwrap();
    let mut reader = BufReader::new(connection);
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
    serde_json::from_slice(&body).unwrap()
}

/// The answer of an RPC where every function call returns `return_value`.
fn rpc_result(request: &Value, return_value: &[u8]) -> Value {
    let block_hash = CryptoHash::default();
    let params = &request["params"];
    if request["method"] == "send_tx" {
        let transaction = from_base64(params["signed_tx_base64"].as_str().unwrap()).unwrap();
        let transaction: SignedTransaction =
            near_primitives::borsh::from_slice(&transaction).unwrap();
        let status = json!({ "SuccessValue": to_base64(return_value) });
        return json!({
            "final_execution_status": "FINAL",
            "status": status,
            "transaction_outcome": {
                "proof": [],
                "block_hash": block_hash,
                "id": transaction.get_hash(),
                "outcome": {
                    "logs": [],
                    "receipt_ids": [],
                    "gas_burnt": 0,
                    "tokens_burnt": "0",
                    "executor_id": "alice.near",
                    "status": status,
                },
            },
            "receipts_outcome": [],
            "transaction": SignedTransactionView::from(transaction),
        });
    }
    match params["request_type"].as_str() {
        Some("view_access_key") => json!({
            "nonce": 0,
            "permission": "FullAccess",
            "block_height": 10,
            "block_hash": block_hash,
        }),
        Some("call_function") => json!({
            "result": return_value,
            "logs": [],
            "block_height": 10,
            "block_hash": block_hash,
        }),
        _ => panic!("unexpected request: {request}"),
    }
}

fn run(command: &[&str], verbosity: &[&str], return_value: &[u8]) -> Output {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let return_value = return_value.to_vec();
    std::thread::spawn(move || {
        for connection in listener.incoming() {
            let mut connection = connection.unwrap();
            let request = read_json_body(&connection);
            let body = json!({
                "jsonrpc": "2.0",
                "id": request["id"],
                "result": rpc_result(&request, &return_value),
            })
            .to_string();
            write!(connection, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
        }
    });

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
    network.rpc_url = format!("http://{address}/").parse().unwrap();
    network.coingecko_url = None;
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

    let mut near = Command::new(env!("CARGO_BIN_EXE_near"));
    near.current_dir(temp.path())
        .env("HOME", temp.path())
        .env("XDG_CONFIG_HOME", temp.path())
        .env("TMPDIR", temp.path())
        .env("NO_COLOR", "1")
        .env("HTTPS_PROXY", "http://127.0.0.1:1")
        .env("NO_PROXY", "127.0.0.1")
        .stdin(Stdio::null())
        .args(verbosity)
        .args(command);
    if command == CALL {
        let secret_key =
            near_crypto::SecretKey::from_seed(near_crypto::KeyType::ED25519, "return-value-test")
                .to_string();
        near.args([&secret_key, "send"]);
    }
    near.output().unwrap()
}

/// Checks what `command` writes to stdout for a contract that returns `return_value`.
fn assert_stdout(command: &[&str], verbosity: &[&str], return_value: &[u8], expected: &str) {
    let output = run(command, verbosity, return_value);
    let context = format!("{command:?} {verbosity:?}: {output:?}");
    assert!(output.status.success(), "{context}");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        expected,
        "{context}"
    );
}

#[test]
fn prints_json_as_returned() {
    let returned =
        r#"[{"token_id":"1","amount":340282366920938463463374607431768211455,"ids":[]}]"#;
    let expected = r#"[
  {
    "token_id": "1",
    "amount": 340282366920938463463374607431768211455,
    "ids": []
  }
]
"#;
    for command in [CALL, VIEW, VIEW_NFTS] {
        assert_stdout(command, &[], returned.as_bytes(), expected);
        // `--teach-me` also logs the RPC calls to stdout.
        let output = run(command, &["--teach-me"], returned.as_bytes());
        assert!(
            String::from_utf8_lossy(&output.stdout).ends_with(&format!("\n{expected}")),
            "{output:?}"
        );
    }
    for command in [CALL, VIEW] {
        assert_stdout(command, &["--quiet"], returned.as_bytes(), returned);
    }
}

#[test]
fn prints_other_return_values() {
    for command in [CALL, VIEW] {
        for (returned, expected) in [
            (&b"18446744073709551616"[..], "18446744073709551616\n"),
            (b"plain {text", "plain {text\n"),
            (
                b"\"\xff\"",
                "The returned value is not printable (binary data)\n",
            ),
        ] {
            assert_stdout(command, &[], returned, expected);
        }
    }
    assert_stdout(VIEW, &[], b"", "Empty return value\n");
    assert_stdout(CALL, &[], b"", "");
}

#[test]
fn rejects_nft_assets_that_are_not_json() {
    for returned in [&b""[..], b"plain {text"] {
        let output = run(VIEW_NFTS, &[], returned);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(output.stdout.is_empty(), "{output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr)
                .contains("Failed to parse view-function call return value"),
            "{output:?}"
        );
    }
}
