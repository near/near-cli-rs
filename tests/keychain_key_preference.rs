use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::Command;

use near_cli_rs::commands::transaction::send_signed_transaction::FileSignedTransaction;
use near_cli_rs::config::Config;
use near_crypto::{KeyType, PublicKey, PublicKeyHandle, SecretKey};
use serde_json::{Value, json};

const SIGNER: &str = "signer.testnet";

/// Answers access key queries for an account that holds `keys`, all with full access.
fn start_mock_rpc(keys: Vec<PublicKeyHandle>) -> String {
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

/// Signs online with the legacy keychain and returns the public key that was used.
/// `on_chain` is the order in which the RPC lists the keys.
fn signing_key(on_chain: &[&SecretKey], saved: &[&SecretKey]) -> PublicKey {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let rpc_url = start_mock_rpc(
        on_chain
            .iter()
            .map(|key| PublicKeyHandle::from(&key.public_key()))
            .collect(),
    );
    setup_config(home, &rpc_url);
    let credentials = home.join("credentials/testnet").join(SIGNER);
    std::fs::create_dir_all(&credentials).unwrap();
    for key in saved {
        let handle = PublicKeyHandle::from(&key.public_key()).to_string();
        std::fs::write(
            credentials.join(format!("{}.json", handle.replace(':', "_"))),
            json!({"public_key": key.public_key(), "private_key": key}).to_string(),
        )
        .unwrap();
    }

    let signed_transaction = home.join("signed-transaction.json");
    let output = Command::new(env!("CARGO_BIN_EXE_near"))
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
            "save-to-file",
        ])
        .arg(&signed_transaction)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "signing failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let file: FileSignedTransaction =
        serde_json::from_slice(&std::fs::read(&signed_transaction).unwrap()).unwrap();
    file.signed_transaction.transaction.public_key().clone()
}

#[test]
fn legacy_keychain_prefers_the_ml_dsa_key() {
    // Several Ed25519 keys, so that directory order cannot pick the ML-DSA-65 key by chance.
    let ed25519: Vec<_> = (0..8)
        .map(|_| SecretKey::from_random(KeyType::ED25519))
        .collect();
    let ml_dsa = SecretKey::from_random(KeyType::MLDSA65);
    let keys: Vec<_> = ed25519.iter().chain([&ml_dsa]).collect();

    assert_eq!(signing_key(&keys, &keys), ml_dsa.public_key());
}

#[test]
fn legacy_keychain_uses_ed25519_when_the_ml_dsa_key_is_not_saved() {
    let ed25519 = SecretKey::from_random(KeyType::ED25519);
    let ml_dsa = SecretKey::from_random(KeyType::MLDSA65);

    assert_eq!(
        signing_key(&[&ed25519, &ml_dsa], &[&ed25519]),
        ed25519.public_key()
    );
}
