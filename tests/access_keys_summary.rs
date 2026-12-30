//! Gas keys with full access must be counted as full access keys.
#![cfg(all(unix, feature = "inspect_contract"))]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Stdio};

use near_cli_rs::config::Config;
use near_primitives::hash::CryptoHash;
use near_primitives::serialize::to_base64;
use serde_json::{Value, json};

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

/// Answers the queries about an account that has `permissions` on its access keys.
fn rpc_response(request: &Value, permissions: &[Value]) -> Value {
    let block_hash = CryptoHash::default();
    let mut result = match request["params"]["request_type"].as_str().unwrap() {
        "view_account" => json!({
            "amount": "0",
            "locked": "0",
            "code_hash": block_hash,
            "storage_usage": 182,
            "storage_paid_at": 0,
        }),
        "view_code" => json!({ "code_base64": to_base64(b"\0asm\x01\0\0\0"), "hash": block_hash }),
        "view_access_key_list" => {
            let keys: Vec<Value> = permissions
                .iter()
                .enumerate()
                .map(|(index, permission)| {
                    let public_key = near_crypto::SecretKey::from_seed(
                        near_crypto::KeyType::ED25519,
                        &index.to_string(),
                    )
                    .public_key();
                    json!({
                        "public_key": public_key,
                        "access_key": { "nonce": 0, "permission": permission },
                    })
                })
                .collect();
            json!({ "keys": keys })
        }
        "call_function" => json!({
            "error": "wasm execution failed with error: MethodResolveError(MethodNotFound)",
            "logs": [],
        }),
        _ => panic!("unexpected request: {request}"),
    };
    result["block_height"] = json!(10);
    result["block_hash"] = json!(block_hash);
    json!({ "jsonrpc": "2.0", "id": request["id"], "result": result })
}

/// Runs `command` against an account with the given access keys and returns the
/// text of the `Access keys` row.
fn access_keys_row(command: &[&str], permissions: &[Value]) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let permissions = permissions.to_vec();
    std::thread::spawn(move || {
        for connection in listener.incoming() {
            let mut connection = connection.unwrap();
            let request = read_json_body(&connection);
            let body = rpc_response(&request, &permissions).to_string();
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
    network.fastnear_url = None;
    network.staking_pools_factory_account_id = None;
    network.near_social_db_contract_account_id = None;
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

    let output = Command::new(env!("CARGO_BIN_EXE_near"))
        .current_dir(temp.path())
        .env("HOME", temp.path())
        .env("XDG_CONFIG_HOME", temp.path())
        .env("TMPDIR", temp.path())
        .env("NO_COLOR", "1")
        .env("HTTPS_PROXY", "http://127.0.0.1:1")
        .env("NO_PROXY", "127.0.0.1")
        .stdin(Stdio::null())
        .args(command)
        .args(["account.near", "network-config", "mock", "now"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| line.trim().strip_prefix("Access keys"))
        .unwrap_or_else(|| panic!("no access keys row: {output:?}"))
        .trim()
        .to_string()
}

#[test]
fn counts_gas_keys_by_their_access() {
    let full_access = json!("FullAccess");
    let function_call = json!({
        "FunctionCall": { "allowance": null, "receiver_id": "app.near", "method_names": [] }
    });
    let gas_key_full_access = json!({ "GasKeyFullAccess": { "balance": "0", "num_nonces": 1 } });
    let gas_key_function_call = json!({
        "GasKeyFunctionCall": {
            "balance": "0",
            "num_nonces": 1,
            "allowance": null,
            "receiver_id": "app.near",
            "method_names": [],
        }
    });

    for (command, no_keys) in [
        (
            &["account", "view-account-summary"][..],
            "Account is locked (no access keys)",
        ),
        (
            &["contract", "inspect"],
            "Contract is locked (no access keys)",
        ),
    ] {
        assert_eq!(access_keys_row(command, &[]), no_keys, "{command:?}");
        assert_eq!(
            access_keys_row(command, std::slice::from_ref(&gas_key_full_access)),
            "1 full access keys and 0 function-call-only access keys",
            "{command:?}"
        );
        assert_eq!(
            access_keys_row(
                command,
                &[
                    full_access.clone(),
                    gas_key_full_access.clone(),
                    gas_key_full_access.clone(),
                    function_call.clone(),
                    gas_key_function_call.clone(),
                ]
            ),
            "3 full access keys and 2 function-call-only access keys",
            "{command:?}"
        );
    }
}
