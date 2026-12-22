use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::Command;
use std::str::FromStr;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use near_cli_rs::commands::account::create_account::create_implicit_account::initialize_with_sponsor::{
    MAINNET_ACCOUNT_SPONSOR_ID, SPONSOR_CREATE_UNIVERSAL_ACCOUNT_GAS_TERAGAS,
    SPONSOR_CREATE_UNIVERSAL_ACCOUNT_METHOD, build_sponsor_create_universal_account_transaction,
};
use near_cli_rs::commands::transaction::send_signed_transaction::FileSignedTransaction;
use near_cli_rs::common::{
    KeyPairProperties, SignatureScheme, derive_key_only_universal_account_id,
    derive_ml_dsa_65_seed_from_bip39_seed, generate_keypair_for_scheme,
    get_key_pair_properties_from_seed_phrase_for_scheme, is_universal_account,
    key_only_universal_state_init,
};
use near_cli_rs::config::Config;
use serde_json::{Value, json};

const NEP649_MNEMONIC: &str = "orbit pill once attitude garbage prefer afford what banner weird path present dream tide unfold despair inject physical lens battle fancy finish fever toward";

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = openssl::hash::hash(openssl::hash::MessageDigest::sha256(), bytes).unwrap();
    hex::encode(digest)
}

fn setup_isolated_cli(rpc_url: Option<&str>) -> tempfile::TempDir {
    let temp_dir = tempfile::tempdir().unwrap();
    let config_home = temp_dir.path();
    let config_dir = if cfg!(target_os = "macos") {
        config_home.join("Library/Application Support/near-cli")
    } else {
        config_home.join("near-cli")
    };
    std::fs::create_dir_all(&config_dir).unwrap();
    let mut config = Config {
        credentials_home_dir: config_home.join("credentials"),
        ..Config::default()
    };
    let mut mainnet = config.network_connection.remove("mainnet").unwrap();
    let mut testnet = config.network_connection.remove("testnet").unwrap();
    let target_rpc: url::Url = rpc_url.unwrap_or("http://127.0.0.1:1/").parse().unwrap();
    mainnet.rpc_url = target_rpc.clone();
    mainnet.rpc_api_key = None;
    testnet.rpc_url = target_rpc;
    testnet.rpc_api_key = None;
    config.network_connection.clear();
    config
        .network_connection
        .insert("mainnet".to_owned(), mainnet);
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
    temp_dir
}

fn near_cmd(config_home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_near"));
    command
        .current_dir(config_home)
        .env("HOME", config_home)
        .env("XDG_CONFIG_HOME", config_home)
        .env("APPDATA", config_home);
    command
}

#[test]
fn key_only_universal_derivation_matches_cross_sdk_vectors() {
    // Vectors shared with near-kit-primitives 0.35.0 and near-global-contracts 0.3.6.
    let ed_pk: near_crypto::PublicKey = "ed25519:GmaDrppBC7P5ARKV8g3djiwP89vz1jLK23V2GBjuAEGB"
        .parse()
        .unwrap();
    assert_eq!(
        hex::encode(&key_only_universal_state_init(&ed_pk).0),
        "0000000000000100000000ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c"
    );
    assert_eq!(
        derive_key_only_universal_account_id(&ed_pk).as_str(),
        "0ur4hp47xzeqz730v3a6mnkwrccrq5j8012ekb7635js7fct47kpd0"
    );

    let secp_pk: near_crypto::PublicKey =
        "secp256k1:2YdcgqLXbdEdVzEYz6FicZAf6AU518yPsEFNmURxr8JCsoRMHZVqA2T7QNip7xt3PZp5StJUHyWSRB8pneo2fBNf"
            .parse()
            .unwrap();
    assert_eq!(
        hex::encode(&key_only_universal_state_init(&secp_pk).0),
        "00000000000001000000014d4b6cd1361032ca9bd2aeb9d900aa4d45d9ead80ac9423374c451a7254d07662a3eada2d0fe208b6d257ceb0f064284662e857f57b66b54c198bd310ded36d0"
    );
    assert_eq!(
        derive_key_only_universal_account_id(&secp_pk).as_str(),
        "0uajd34rqkw2efcn9ed3vtastszehgsmaregkj31gptr5s81c0zzhg"
    );

    let mldsa_sk = near_crypto::ml_dsa_65_from_seed(&[3u8; 32]).unwrap();
    let mldsa_pk = mldsa_sk.public_key();
    assert_eq!(
        near_crypto::PublicKeyHandle::from(&mldsa_pk).to_string(),
        "ml-dsa-65-hash:6n71rb79cVYLRLZP1EPw6XrU9zTXknEJgurpH54pNhba"
    );
    let raw = key_only_universal_state_init(&mldsa_pk);
    assert_eq!(
        hex::encode(&raw.0),
        "000000000000010000000355d85f36c126a2e049ce57f6570c4c7e08a0f0477a0c99ae13e73a859044838d"
    );
    assert_eq!(
        serde_json::to_value(&raw).unwrap(),
        json!("AAAAAAAAAQAAAANV2F82wSai4EnOV/ZXDEx+CKDwR3oMma4T5zqFkESDjQ==")
    );
    let derived = derive_key_only_universal_account_id(&mldsa_pk);
    assert_eq!(
        derived.as_str(),
        "0un44g3fnxasczqwezj0papzaw4a5sze891yvggp8shm4acx1f03r0"
    );
    assert!(is_universal_account(&derived));
}

#[test]
fn nep649_ml_dsa_65_derivation_matches_official_vectors() {
    let slip1_seed = hex::decode("000102030405060708090a0b0c0d0e0f").unwrap();
    let slip1_path = near_slip10::BIP32Path::from_str("m/0'/1'/2'/2'/1000000000'").unwrap();
    let slip1_node = derive_ml_dsa_65_seed_from_bip39_seed(&slip1_seed, &slip1_path).unwrap();
    let slip1_pk = near_crypto::ml_dsa_65_from_seed(&slip1_node)
        .unwrap()
        .public_key();
    assert_eq!(
        sha256_hex(slip1_pk.key_data()),
        "9591ff122a7eff9cd64100f2123e678db9c257815ec5570b0b6acd8847e62f24"
    );

    let slip2_seed = hex::decode(
        "fffcf9f6f3f0edeae7e4e1dedbd8d5d2cfccc9c6c3c0bdbab7b4b1aeaba8a5a2\
         9f9c999693908d8a8784817e7b7875726f6c696663605d5a5754514e4b484542",
    )
    .unwrap();
    let slip2_path =
        near_slip10::BIP32Path::from_str("m/0'/2147483647'/1'/2147483646'/2'").unwrap();
    let slip2_node = derive_ml_dsa_65_seed_from_bip39_seed(&slip2_seed, &slip2_path).unwrap();
    let slip2_pk = near_crypto::ml_dsa_65_from_seed(&slip2_node)
        .unwrap()
        .public_key();
    assert_eq!(
        sha256_hex(slip2_pk.key_data()),
        "4b6c9f1dd1a811fe704c1355e32c43b63007317868ed6c3fce385f11c1b5da39"
    );

    for (path_str, expected_pk_sha256) in [
        (
            "m/44'/397'/0'",
            "377c1d992fb7b6f7975f9d1ad81c41ea80c27587ea8714b51e62057923937391",
        ),
        (
            "m/44'/397'/0'/0'/1'",
            "c7d61d1b999a9a2b61b15df195189c922f4fcc8cc0aabea962de604c712a64df",
        ),
    ] {
        let props = get_key_pair_properties_from_seed_phrase_for_scheme(
            path_str.parse().unwrap(),
            NEP649_MNEMONIC.to_string(),
            &SignatureScheme::MlDsa65,
        )
        .unwrap();
        let pk: near_crypto::PublicKey = props.public_key_str.parse().unwrap();
        let sk: near_crypto::SecretKey = props.secret_keypair_str.parse().unwrap();
        assert_eq!(sk.public_key(), pk);
        assert_eq!(sha256_hex(pk.key_data()), expected_pk_sha256, "{path_str}");
        assert_eq!(
            props.implicit_account_id,
            derive_key_only_universal_account_id(&pk)
        );
        assert!(is_universal_account(&props.implicit_account_id));
    }

    let non_hardened_err = get_key_pair_properties_from_seed_phrase_for_scheme(
        "m/44'/397'/0".parse().unwrap(),
        NEP649_MNEMONIC.to_string(),
        &SignatureScheme::MlDsa65,
    )
    .unwrap_err();
    assert!(
        non_hardened_err.to_string().contains("Non-hardened"),
        "{non_hardened_err}"
    );
}

#[test]
fn autogenerate_ml_dsa_65_uses_24_word_mnemonic_and_roundtrips() {
    let generated = generate_keypair_for_scheme(&SignatureScheme::MlDsa65).unwrap();
    assert_eq!(generated.master_seed_phrase.split_whitespace().count(), 24);
    assert_eq!(generated.seed_phrase_hd_path.to_string(), "m/44'/397'/0'");
    assert!(is_universal_account(&generated.implicit_account_id));

    let rederived = get_key_pair_properties_from_seed_phrase_for_scheme(
        generated.seed_phrase_hd_path.clone(),
        generated.master_seed_phrase.clone(),
        &SignatureScheme::MlDsa65,
    )
    .unwrap();
    assert_eq!(rederived.implicit_account_id, generated.implicit_account_id);
    assert_eq!(rederived.public_key_str, generated.public_key_str);
    assert_eq!(rederived.secret_keypair_str, generated.secret_keypair_str);
}

#[test]
fn sponsor_create_universal_account_transaction_matches_contract_schema() {
    let mldsa_pk = near_crypto::ml_dsa_65_from_seed(&[3u8; 32])
        .unwrap()
        .public_key();
    let sponsor_id: near_primitives::types::AccountId = MAINNET_ACCOUNT_SPONSOR_ID.parse().unwrap();
    let tx =
        build_sponsor_create_universal_account_transaction(sponsor_id.clone(), &mldsa_pk).unwrap();

    assert_eq!(tx.signer_id, sponsor_id);
    assert_eq!(tx.receiver_id, sponsor_id);
    assert_eq!(tx.actions.len(), 1);
    let near_primitives::transaction::Action::FunctionCall(call) = &tx.actions[0] else {
        panic!("expected FunctionCall action");
    };
    assert_eq!(call.method_name, SPONSOR_CREATE_UNIVERSAL_ACCOUNT_METHOD);
    assert_eq!(
        call.gas,
        near_primitives::gas::Gas::from_teragas(SPONSOR_CREATE_UNIVERSAL_ACCOUNT_GAS_TERAGAS)
    );
    assert_eq!(call.deposit, near_token::NearToken::from_yoctonear(0));
    let parsed_args: Value = serde_json::from_slice(&call.args).unwrap();
    assert_eq!(
        parsed_args,
        json!({ "state_init": "AAAAAAAAAQAAAANV2F82wSai4EnOV/ZXDEx+CKDwR3oMma4T5zqFkESDjQ==" })
    );
}

#[test]
fn cli_fund_later_auto_generation_defaults_to_ed25519_and_supports_ml_dsa_65() {
    let home = setup_isolated_cli(None);
    let ed_dir = home.path().join("ed-out");
    let ed_out = near_cmd(home.path())
        .args([
            "account",
            "create-account",
            "fund-later",
            "use-auto-generation",
            "save-to-folder",
        ])
        .arg(&ed_dir)
        .output()
        .unwrap();
    assert!(
        ed_out.status.success(),
        "ed25519 fund-later failed: {}",
        String::from_utf8_lossy(&ed_out.stderr)
    );
    let ed_entries: Vec<_> = std::fs::read_dir(&ed_dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(ed_entries.len(), 1);
    let ed_props: KeyPairProperties =
        serde_json::from_slice(&std::fs::read(&ed_entries[0]).unwrap()).unwrap();
    assert_eq!(ed_props.implicit_account_id.as_str().len(), 64);
    assert!(ed_props.public_key_str.starts_with("ed25519:"));

    let pq_dir = home.path().join("pq-out");
    let pq_out = near_cmd(home.path())
        .args([
            "account",
            "create-account",
            "fund-later",
            "use-auto-generation",
            "--signature-scheme",
            "ml-dsa-65",
            "save-to-folder",
        ])
        .arg(&pq_dir)
        .output()
        .unwrap();
    let pq_stderr = String::from_utf8_lossy(&pq_out.stderr);
    assert!(
        pq_out.status.success(),
        "ml-dsa-65 fund-later failed: {pq_stderr}"
    );
    let pq_entries: Vec<_> = std::fs::read_dir(&pq_dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(pq_entries.len(), 1);
    let pq_props: KeyPairProperties =
        serde_json::from_slice(&std::fs::read(&pq_entries[0]).unwrap()).unwrap();
    let pk: near_crypto::PublicKey = pq_props.public_key_str.parse().unwrap();
    let expected_handle = near_crypto::PublicKeyHandle::from(&pk).to_string();
    assert!(is_universal_account(&pq_props.implicit_account_id));
    assert_eq!(
        pq_props.implicit_account_id,
        derive_key_only_universal_account_id(&pk)
    );
    assert_eq!(
        pq_entries[0].file_name().unwrap().to_str().unwrap(),
        format!("{}.json", pq_props.implicit_account_id)
    );
    assert!(
        pq_stderr.contains(&format!(
            "Universal Account ID: {}",
            pq_props.implicit_account_id
        )),
        "{pq_stderr}"
    );
    assert!(
        pq_stderr.contains(&format!("Public Key Handle:    {expected_handle}")),
        "{pq_stderr}"
    );

    // Re-deriving the generated 24-word mnemonic with use-seed-phrase produces the exact same file.
    let recovered_dir = home.path().join("pq-recovered");
    let rec_out = near_cmd(home.path())
        .args([
            "account",
            "create-account",
            "fund-later",
            "use-seed-phrase",
            &pq_props.master_seed_phrase,
            "--seed-phrase-hd-path",
            "m/44'/397'/0'",
            "--signature-scheme",
            "ml-dsa-65",
            "save-to-folder",
        ])
        .arg(&recovered_dir)
        .output()
        .unwrap();
    assert!(
        rec_out.status.success(),
        "ml-dsa-65 use-seed-phrase failed: {}",
        String::from_utf8_lossy(&rec_out.stderr)
    );
    let recovered_props: KeyPairProperties = serde_json::from_slice(
        &std::fs::read(recovered_dir.join(format!("{}.json", pq_props.implicit_account_id)))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        recovered_props.implicit_account_id,
        pq_props.implicit_account_id
    );
    assert_eq!(recovered_props.public_key_str, pq_props.public_key_str);
    assert_eq!(
        recovered_props.secret_keypair_str,
        pq_props.secret_keypair_str
    );

    // --quiet suppresses output while writing the credential file.
    let quiet_dir = home.path().join("pq-quiet");
    let quiet_out = near_cmd(home.path())
        .args([
            "--quiet",
            "account",
            "create-account",
            "fund-later",
            "use-seed-phrase",
            NEP649_MNEMONIC,
            "--seed-phrase-hd-path",
            "m/44'/397'/0'",
            "--signature-scheme",
            "ml-dsa-65",
            "save-to-folder",
        ])
        .arg(&quiet_dir)
        .output()
        .unwrap();
    assert!(quiet_out.status.success());
    assert!(quiet_out.stdout.is_empty());
    assert!(quiet_out.stderr.is_empty());
    assert_eq!(std::fs::read_dir(&quiet_dir).unwrap().count(), 1);
}

#[test]
fn cli_initialize_with_sponsor_builds_mainnet_and_custom_sponsor_tx() {
    let home = setup_isolated_cli(None);
    let keys_dir = home.path().join("keys");
    let create_out = near_cmd(home.path())
        .args([
            "account",
            "create-account",
            "fund-later",
            "use-seed-phrase",
            NEP649_MNEMONIC,
            "--seed-phrase-hd-path",
            "m/44'/397'/0'",
            "--signature-scheme",
            "ml-dsa-65",
            "save-to-folder",
        ])
        .arg(&keys_dir)
        .output()
        .unwrap();
    assert!(create_out.status.success());
    let key_file = std::fs::read_dir(&keys_dir)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let props: KeyPairProperties =
        serde_json::from_slice(&std::fs::read(&key_file).unwrap()).unwrap();
    let expected_raw = key_only_universal_state_init(
        &props
            .public_key_str
            .parse::<near_crypto::PublicKey>()
            .unwrap(),
    );

    let sponsor_sk = near_crypto::SecretKey::from_random(near_crypto::KeyType::ED25519);
    let tx_path = home.path().join("sponsor-tx.json");
    let sponsor_out = near_cmd(home.path())
        .args([
            "--offline",
            "account",
            "create-account",
            "fund-later",
            "initialize-with-sponsor",
            "use-access-key-file",
        ])
        .arg(&key_file)
        .args([
            "network-config",
            "mainnet",
            "sign-with-plaintext-private-key",
            &sponsor_sk.to_string(),
            "--nonce",
            "7",
            "--block-hash",
            "11111111111111111111111111111111",
            "--block-height",
            "1",
            "save-to-file",
        ])
        .arg(&tx_path)
        .output()
        .unwrap();
    assert!(
        sponsor_out.status.success(),
        "mainnet initialize-with-sponsor failed: {}",
        String::from_utf8_lossy(&sponsor_out.stderr)
    );
    let signed: FileSignedTransaction =
        serde_json::from_slice(&std::fs::read(&tx_path).unwrap()).unwrap();
    let tx = signed.signed_transaction.transaction;
    assert_eq!(tx.signer_id().as_str(), MAINNET_ACCOUNT_SPONSOR_ID);
    assert_eq!(tx.receiver_id().as_str(), MAINNET_ACCOUNT_SPONSOR_ID);
    assert_eq!(tx.nonce().nonce(), 7);
    let near_primitives::transaction::Action::FunctionCall(call) = &tx.actions()[0] else {
        panic!("expected FunctionCall");
    };
    assert_eq!(call.method_name, SPONSOR_CREATE_UNIVERSAL_ACCOUNT_METHOD);
    assert_eq!(call.deposit, near_token::NearToken::from_yoctonear(0));
    let args: Value = serde_json::from_slice(&call.args).unwrap();
    assert_eq!(args, json!({ "state_init": expected_raw }));
    assert!(
        signed
            .signed_transaction
            .signature
            .verify(tx.get_hash_and_size().0.as_ref(), &sponsor_sk.public_key())
    );

    // Explicit --sponsor-account-id works on non-mainnet networks with use-public-key.
    let custom_tx_path = home.path().join("custom-sponsor-tx.json");
    let custom_sponsor = near_cmd(home.path())
        .args([
            "--offline",
            "account",
            "create-account",
            "fund-later",
            "initialize-with-sponsor",
            "use-public-key",
            &props.public_key_str,
            "--sponsor-account-id",
            "sponsor.testnet",
            "network-config",
            "testnet",
            "sign-with-plaintext-private-key",
            &sponsor_sk.to_string(),
            "--nonce",
            "9",
            "--block-hash",
            "11111111111111111111111111111111",
            "--block-height",
            "1",
            "save-to-file",
        ])
        .arg(&custom_tx_path)
        .output()
        .unwrap();
    assert!(
        custom_sponsor.status.success(),
        "custom sponsor failed: {}",
        String::from_utf8_lossy(&custom_sponsor.stderr)
    );
    let custom_signed: FileSignedTransaction =
        serde_json::from_slice(&std::fs::read(&custom_tx_path).unwrap()).unwrap();
    assert_eq!(
        custom_signed
            .signed_transaction
            .transaction
            .signer_id()
            .as_str(),
        "sponsor.testnet"
    );
    assert_eq!(
        custom_signed
            .signed_transaction
            .transaction
            .receiver_id()
            .as_str(),
        "sponsor.testnet"
    );

    // Non-mainnet without --sponsor-account-id reports a clear configuration error.
    let missing_sponsor = near_cmd(home.path())
        .args([
            "--offline",
            "account",
            "create-account",
            "fund-later",
            "initialize-with-sponsor",
            "use-public-key",
            &props.public_key_str,
            "network-config",
            "testnet",
            "sign-with-plaintext-private-key",
            &sponsor_sk.to_string(),
            "--nonce",
            "1",
            "--block-hash",
            "11111111111111111111111111111111",
            "--block-height",
            "1",
            "display",
        ])
        .output()
        .unwrap();
    assert!(!missing_sponsor.status.success());
    let stderr = String::from_utf8_lossy(&missing_sponsor.stderr);
    assert!(stderr.contains("--sponsor-account-id"), "{stderr}");
}

enum MockAccountMode {
    UnknownAccount,
    Uninitialized { bootstrap_nonce: u64 },
}

struct MockRpc {
    url: String,
    requests: Arc<Mutex<Vec<Value>>>,
    stop: mpsc::Sender<()>,
    server: Option<std::thread::JoinHandle<()>>,
}

impl MockRpc {
    fn start(mode: MockAccountMode) -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, stopped) = mpsc::channel();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let server_requests = requests.clone();
        let server = std::thread::spawn(move || {
            let hash = near_primitives::hash::CryptoHash::default();
            while matches!(stopped.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                let (mut stream, _) = match listener.accept() {
                    Ok(conn) => conn,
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
                let request: Value = serde_json::from_slice(&body).unwrap();
                let params = &request["params"];
                let mut response = match (&mode, params["request_type"].as_str().unwrap()) {
                    (MockAccountMode::UnknownAccount, "view_access_key") => json!({
                        "error": {
                            "code": -32000,
                            "message": "Server error",
                            "data": "account does not exist",
                            "name": "HANDLER_ERROR",
                            "cause": {
                                "name": "UNKNOWN_ACCOUNT",
                                "info": {
                                    "requested_account_id": params["account_id"],
                                    "block_height": 10,
                                    "block_hash": hash
                                }
                            }
                        }
                    }),
                    (MockAccountMode::Uninitialized { .. }, "view_access_key") => json!({
                        "error": {
                            "code": -32000,
                            "message": "Server error",
                            "data": "account is not initialized",
                            "name": "HANDLER_ERROR",
                            "cause": {
                                "name": "UNINITIALIZED_ACCOUNT",
                                "info": {
                                    "requested_account_id": params["account_id"],
                                    "block_height": 10,
                                    "block_hash": hash
                                }
                            }
                        }
                    }),
                    (MockAccountMode::Uninitialized { bootstrap_nonce }, "view_account") => {
                        json!({
                            "result": {
                                "amount": "1000000000000000000000000",
                                "locked": "0",
                                "storage_usage": 100,
                                "code_hash": hash,
                                "state": "uninitialized",
                                "bootstrap_nonce": bootstrap_nonce,
                                "block_height": 10,
                                "block_hash": hash
                            }
                        })
                    }
                    (_, other) => panic!("unexpected mock RPC query: {other}"),
                };
                response["jsonrpc"] = json!("2.0");
                response["id"] = request["id"].clone();
                server_requests.lock().unwrap().push(request);
                let payload = response.to_string();
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    payload.len(),
                    payload
                )
                .unwrap();
            }
        });
        Self {
            url: format!("http://{addr}/"),
            requests,
            stop,
            server: Some(server),
        }
    }
}

impl Drop for MockRpc {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(handle) = self.server.take() {
            let _ = handle.join();
        }
    }
}

#[test]
fn mock_rpc_uninitialized_0u_prepends_state_init_for_self_addressed_and_rejects_save_for_remote() {
    let mock = MockRpc::start(MockAccountMode::Uninitialized {
        bootstrap_nonce: 42_000_000,
    });
    let home = setup_isolated_cli(Some(&mock.url));
    let keys_dir = home.path().join("keys");
    let create_out = near_cmd(home.path())
        .args([
            "account",
            "create-account",
            "fund-later",
            "use-seed-phrase",
            NEP649_MNEMONIC,
            "--seed-phrase-hd-path",
            "m/44'/397'/0'",
            "--signature-scheme",
            "ml-dsa-65",
            "save-to-folder",
        ])
        .arg(&keys_dir)
        .output()
        .unwrap();
    assert!(create_out.status.success());
    let key_file = std::fs::read_dir(&keys_dir)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let props: KeyPairProperties =
        serde_json::from_slice(&std::fs::read(&key_file).unwrap()).unwrap();
    let pk: near_crypto::PublicKey = props.public_key_str.parse().unwrap();
    let extra_pk = near_crypto::SecretKey::from_random(near_crypto::KeyType::ED25519).public_key();

    // Self-addressed tx: UniversalStateInit is prepended and signed with bootstrap_nonce + 1.
    let self_tx_path = home.path().join("self-tx.json");
    let self_out = near_cmd(home.path())
        .args([
            "account",
            "add-key",
            props.implicit_account_id.as_str(),
            "grant-full-access",
            "use-manually-provided-public-key",
            &extra_pk.to_string(),
            "network-config",
            "mainnet",
            "sign-with-access-key-file",
        ])
        .arg(&key_file)
        .args(["save-to-file"])
        .arg(&self_tx_path)
        .output()
        .unwrap();
    assert!(
        self_out.status.success(),
        "self-addressed uninitialized 0u sign failed: {}",
        String::from_utf8_lossy(&self_out.stderr)
    );
    let signed: FileSignedTransaction =
        serde_json::from_slice(&std::fs::read(&self_tx_path).unwrap()).unwrap();
    let tx = signed.signed_transaction.transaction;
    assert_eq!(tx.nonce().nonce(), 42_000_001);
    assert_eq!(tx.signer_id(), &props.implicit_account_id);
    assert_eq!(tx.receiver_id(), &props.implicit_account_id);
    assert_eq!(tx.actions().len(), 2);
    let near_primitives::transaction::Action::UniversalStateInit(state_init_action) =
        &tx.actions()[0]
    else {
        panic!("expected UniversalStateInit at actions[0]");
    };
    assert_eq!(
        state_init_action.state_init,
        key_only_universal_state_init(&pk)
    );
    assert_eq!(
        state_init_action.deposit,
        near_token::NearToken::from_yoctonear(0)
    );
    assert!(matches!(
        &tx.actions()[1],
        near_primitives::transaction::Action::AddKey(_)
    ));
    assert!(tx.is_state_init_bootstrap());
    assert!(
        signed
            .signed_transaction
            .signature
            .verify(tx.get_hash_and_size().0.as_ref(), &pk)
    );

    // Non-self-addressed tx with save-to-file explains why `send` or prior init is needed.
    let remote_tx_path = home.path().join("remote-tx.json");
    let remote_out = near_cmd(home.path())
        .args([
            "transaction",
            "construct-transaction",
            props.implicit_account_id.as_str(),
            "receiver-id",
            "bob.near",
            "add-action",
            "transfer",
            "0.1 NEAR",
            "skip",
            "network-config",
            "mainnet",
            "sign-with-access-key-file",
        ])
        .arg(&key_file)
        .args(["save-to-file"])
        .arg(&remote_tx_path)
        .output()
        .unwrap();
    assert!(!remote_out.status.success());
    let stderr = String::from_utf8_lossy(&remote_out.stderr);
    assert!(stderr.contains("not initialized yet"), "{stderr}");
    assert!(stderr.contains("send"), "{stderr}");
    assert!(!mock.requests.lock().unwrap().is_empty());
}

#[test]
fn mock_rpc_zero_balance_0u_reports_funding_and_sponsor_options() {
    let mock = MockRpc::start(MockAccountMode::UnknownAccount);
    let home = setup_isolated_cli(Some(&mock.url));
    let props = get_key_pair_properties_from_seed_phrase_for_scheme(
        "m/44'/397'/0'".parse().unwrap(),
        NEP649_MNEMONIC.to_string(),
        &SignatureScheme::MlDsa65,
    )
    .unwrap();
    let key_file = home.path().join("zero.json");
    std::fs::write(&key_file, serde_json::to_string(&props).unwrap()).unwrap();

    let out = near_cmd(home.path())
        .args([
            "transaction",
            "construct-transaction",
            props.implicit_account_id.as_str(),
            "receiver-id",
            props.implicit_account_id.as_str(),
            "add-action",
            "transfer",
            "0 NEAR",
            "skip",
            "network-config",
            "mainnet",
            "sign-with-access-key-file",
        ])
        .arg(&key_file)
        .args(["display"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("zero balance"), "{stderr}");
    assert!(stderr.contains("initialize-with-sponsor"), "{stderr}");
}
