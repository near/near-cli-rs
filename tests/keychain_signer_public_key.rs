use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Output};

use near_cli_rs::commands::transaction::send_signed_transaction::FileSignedTransaction;
use near_cli_rs::config::Config;
use near_crypto::{KeyType, PublicKey, SecretKey};
use serde_json::{Value, json};

const SIGNER: &str = "signer.testnet";

/// Answers access key queries for an account that holds `keys`, all with full access.
fn start_mock_rpc(keys: Vec<PublicKey>) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(&mut stream);
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                if let Some((name, value)) = line.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let request: Value = serde_json::from_slice(&body).unwrap();
            let access_key = json!({"nonce": 7, "permission": "FullAccess"});
            let mut result = match request["params"]["request_type"].as_str().unwrap() {
                "view_access_key_list" => json!({
                    "keys": keys
                        .iter()
                        .map(|key| json!({"public_key": key, "access_key": access_key}))
                        .collect::<Vec<_>>()
                }),
                "view_access_key" => access_key,
                other => panic!("unexpected query: {other}"),
            };
            result["block_height"] = json!(1);
            result["block_hash"] = json!(near_primitives::hash::CryptoHash::default());
            let response =
                json!({"jsonrpc": "2.0", "id": request["id"], "result": result}).to_string();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
                response.len()
            )
            .unwrap();
        }
    });
    url
}

fn setup_config(home: &Path, rpc_url: &str) {
    let config_dir = if cfg!(target_os = "macos") {
        home.join("Library/Application Support/near-cli")
    } else {
        home.join("near-cli")
    };
    std::fs::create_dir_all(&config_dir).unwrap();
    let mut config = Config {
        credentials_home_dir: home.join("credentials"),
        ..Config::default()
    };
    let mut testnet = config.network_connection.remove("testnet").unwrap();
    testnet.rpc_url = rpc_url.parse().unwrap();
    config.network_connection.clear();
    config
        .network_connection
        .insert("testnet".to_owned(), testnet);
    std::fs::create_dir_all(&config.credentials_home_dir).unwrap();
    std::fs::write(config.credentials_home_dir.join("ft_contracts.json"), "[]").unwrap();
    std::fs::write(
        config_dir.join("config.toml"),
        toml::to_string(&config.into_latest_version()).unwrap(),
    )
    .unwrap();
}

fn save_key(path: &Path, key: &SecretKey) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let credentials = json!({"public_key": key.public_key(), "private_key": key});
    std::fs::write(path, credentials.to_string()).unwrap();
}

fn sign(home: &Path, signer_public_key: &PublicKey, signed_transaction: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_near"))
        .current_dir(home)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .env("APPDATA", home)
        // Keeps the update check off the network.
        .env("HTTPS_PROXY", "http://127.0.0.1:1")
        .args([
            "transaction",
            "construct-transaction",
            SIGNER,
            "receiver-id",
            "receiver.testnet",
            "add-action",
            "transfer",
            "1 NEAR",
            "skip",
            "network-config",
            "testnet",
            "sign-with-legacy-keychain",
            "--signer-public-key",
            &signer_public_key.to_string(),
            "save-to-file",
        ])
        .arg(signed_transaction)
        .output()
        .unwrap()
}

fn assert_signed_by(home: &Path, public_key: &PublicKey) {
    let path = home.join("signed-transaction.json");
    let output = sign(home, public_key, &path);
    assert!(
        output.status.success(),
        "signing failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let file: FileSignedTransaction =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(file.signed_transaction.transaction.public_key(), public_key);
}

#[test]
fn online_signing_uses_the_requested_key() {
    let keys = [
        SecretKey::from_random(KeyType::ED25519),
        SecretKey::from_random(KeyType::ED25519),
    ];
    let home = tempfile::tempdir().unwrap();
    let rpc_url = start_mock_rpc(keys.iter().map(SecretKey::public_key).collect());
    setup_config(home.path(), &rpc_url);
    let credentials = home.path().join("credentials/testnet").join(SIGNER);
    for key in &keys {
        let file_name = format!("{}.json", key.public_key().to_string().replace(':', "_"));
        save_key(&credentials.join(file_name), key);
    }

    for key in &keys {
        assert_signed_by(home.path(), &key.public_key());
    }
}

#[test]
fn online_signing_rejects_a_requested_key_that_is_not_saved() {
    let saved = SecretKey::from_random(KeyType::ED25519);
    let missing = SecretKey::from_random(KeyType::ED25519).public_key();
    let home = tempfile::tempdir().unwrap();
    let rpc_url = start_mock_rpc(vec![saved.public_key(), missing.clone()]);
    setup_config(home.path(), &rpc_url);
    let credentials = home.path().join("credentials/testnet");
    save_key(&credentials.join(format!("{SIGNER}.json")), &saved);

    // The single key file of the old near CLI still works when it holds the requested key.
    assert_signed_by(home.path(), &saved.public_key());

    let path = home.path().join("unwanted.json");
    let output = sign(home.path(), &missing, &path);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "signed with another key");
    assert!(stderr.contains(&missing.to_string()), "{stderr}");
    assert!(!path.exists());
}
