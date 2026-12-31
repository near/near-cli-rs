#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Output, Stdio};

use near_cli_rs::config::Config;
use serde_json::{Value, json};

const BLOCK_HASH: &str = "11111111111111111111111111111111";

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

/// Answers the single `storage_balance_of` call the command makes.
fn answer_storage_balance_of(listener: TcpListener, storage_balance: Value) {
    let (mut connection, _) = listener.accept().unwrap();
    let request = read_json_body(&connection);
    assert_eq!(request["params"]["account_id"], "ft.near", "{request}");
    assert_eq!(
        request["params"]["method_name"], "storage_balance_of",
        "{request}"
    );
    let body = json!({
        "jsonrpc": "2.0",
        "id": request["id"],
        "result": {
            "result": serde_json::to_vec(&storage_balance).unwrap(),
            "logs": [],
            "block_height": 10,
            "block_hash": BLOCK_HASH,
        },
    })
    .to_string();
    write!(connection, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
}

fn view_balance(storage_balance: Value, verbosity: &[&str]) -> Output {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || answer_storage_balance_of(listener, storage_balance));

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
    config.network_connection.clear();
    config
        .network_connection
        .insert("mainnet".to_string(), network);
    std::fs::create_dir_all(&config.credentials_home_dir).unwrap();
    std::fs::write(
        config_dir.join("config.toml"),
        toml::to_string(&config.into_latest_version()).unwrap(),
    )
    .unwrap();

    Command::new(env!("CARGO_BIN_EXE_near"))
        .current_dir(temp.path())
        .env("HOME", temp.path())
        .env("XDG_CONFIG_HOME", temp.path())
        .env("TMPDIR", temp.path())
        .env("NO_COLOR", "1")
        .env("HTTPS_PROXY", "http://127.0.0.1:1")
        .env("NO_PROXY", "127.0.0.1")
        .stdin(Stdio::null())
        .args(verbosity)
        .args([
            "account",
            "manage-storage-deposit",
            "ft.near",
            "view-balance",
            "alice.near",
            "network-config",
            "mainnet",
            "now",
        ])
        .output()
        .unwrap()
}

/// Checks that the command succeeds and prints `expected` to stderr, not to
/// stdout, in every verbosity mode.
fn assert_prints(storage_balance: &Value, expected: &[&str]) {
    for verbosity in [&[][..], &["--quiet"], &["--teach-me"]] {
        let output = view_balance(storage_balance.clone(), verbosity);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{verbosity:?}: {stderr}");
        let stdout = String::from_utf8_lossy(&output.stdout);
        for line in expected {
            assert!(
                stderr.lines().any(|stderr_line| stderr_line == *line),
                "{verbosity:?}: {stderr}"
            );
            assert!(!stdout.contains(line), "{verbosity:?}: {stdout}");
        }
    }
}

#[test]
fn reports_an_unregistered_account() {
    assert_prints(
        &Value::Null,
        &["The account <alice.near> is not registered on contract <ft.near>."],
    );
}

#[test]
fn prints_the_balance_of_a_registered_account() {
    assert_prints(
        &json!({ "total": "1250000000000000000000000", "available": "0" }),
        &[
            "storage balance for <alice.near>:",
            " available:           0 B   (0 NEAR [                           0 yoctoNEAR])",
            " total:          125.0 KB   (1.25 NEAR [   1250000000000000000000000 yoctoNEAR])",
        ],
    );
}
