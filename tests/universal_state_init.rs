mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use near_cli_rs::types::transaction::TransactionAsBase64;
use near_jsonrpc_client::{JsonRpcClient, methods};
use near_jsonrpc_primitives::types::query::QueryResponseKind;
use near_primitives::action::{Action, UniversalStateInitAction};
use near_primitives::hash::CryptoHash;
use near_primitives::transaction::{SignedTransaction, Transaction, TransactionV0, TransferAction};
use near_primitives::views::{QueryRequest, TxExecutionStatus};

const DUMMY_PUBLIC_KEY: &str = "ed25519:6E8sCci9badyRkXb3JoRpBj5p8C6Tw41ELDZoiihKEtp";
const DUMMY_BLOCK_HASH: &str = "11111111111111111111111111111111";
const EMPTY_WASM: &[u8] = b"\0asm\x01\0\0\0";

// Cross-SDK known-answer test vectors.
const ED25519_PK_1: &str = "ed25519:GmaDrppBC7P5ARKV8g3djiwP89vz1jLK23V2GBjuAEGB";
const ED25519_PK_2: &str = "ed25519:J2xccRtuG43drESLYznHhLhQkLTdfepcKYbiQ9BsJVaf";
const SECP256K1_PK: &str = "secp256k1:2YdcgqLXbdEdVzEYz6FicZAf6AU518yPsEFNmURxr8JCsoRMHZVqA2T7QNip7xt3PZp5StJUHyWSRB8pneo2fBNf";
const MLDSA65_HANDLE: &str = "ml-dsa-65-hash:6n71rb79cVYLRLZP1EPw6XrU9zTXknEJgurpH54pNhba";
const CODE_HASH_0X22: &str = "3JF3sEqM796hk5WFqA6EtmEwJQ9quALszsfJyvXNQKy3";

fn setup_offline_config(temp_dir: &Path) -> PathBuf {
    let config_home = temp_dir.to_path_buf();

    let near_cli_config_dir = if cfg!(target_os = "macos") {
        config_home.join("Library/Application Support/near-cli")
    } else {
        config_home.join("near-cli")
    };
    std::fs::create_dir_all(&near_cli_config_dir).unwrap();

    let credentials_dir = temp_dir.join("credentials");
    std::fs::create_dir_all(&credentials_dir).unwrap();
    std::fs::write(credentials_dir.join("ft_contracts.json"), "[]").unwrap();

    let config_content = format!(
        r#"version = "5"
credentials_home_dir = "{}"

[network_connection.sandbox]
network_name = "sandbox"
rpc_url = "http://localhost:3030/"
wallet_url = "http://localhost:3030/"
explorer_transaction_url = "http://localhost:3030/transactions/"
"#,
        credentials_dir.to_string_lossy()
    );
    std::fs::write(near_cli_config_dir.join("config.toml"), config_content).unwrap();

    config_home
}

fn near_cmd(config_home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_near"));
    cmd.env("XDG_CONFIG_HOME", config_home)
        .env("HOME", config_home)
        .env("APPDATA", config_home);
    cmd
}

fn extract_unsigned_tx(stdout: &str) -> TransactionV0 {
    let marker = "Unsigned transaction (serialized as base64):";
    let after = stdout
        .split_once(marker)
        .unwrap_or_else(|| panic!("missing unsigned tx marker in stdout:\n{stdout}"))
        .1;
    let b64 = after
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_else(|| panic!("missing base64 tx line in stdout:\n{stdout}"));
    b64.parse::<TransactionAsBase64>()
        .unwrap_or_else(|err| panic!("failed to parse TransactionAsBase64 ({b64}): {err}"))
        .inner
}

#[test]
fn test_inspect_universal_state_init_known_answer_vectors() {
    let temp_dir = tempfile::tempdir().unwrap();
    let config_home = setup_offline_config(temp_dir.path());

    // 1. Key-only Ed25519
    let out = near_cmd(&config_home)
        .args([
            "contract",
            "state-init",
            "no-code",
            "no-data",
            "with-access-keys",
            ED25519_PK_1,
            "inspect",
            "account-id",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "0ur4hp47xzeqz730v3a6mnkwrccrq5j8012ekb7635js7fct47kpd0"
    );

    // 2. Key-only Secp256k1
    let out = near_cmd(&config_home)
        .args([
            "contract",
            "state-init",
            "no-code",
            "no-data",
            "with-access-keys",
            SECP256K1_PK,
            "inspect",
            "account-id",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "0uajd34rqkw2efcn9ed3vtastszehgsmaregkj31gptr5s81c0zzhg"
    );

    // 3. Key-only ML-DSA-65: full public key and hash handle derive the exact same 0u ID
    let mldsa_pk = near_crypto::SecretKey::from_seed(near_crypto::KeyType::MLDSA65, "vector-test")
        .public_key();
    let mldsa_handle = near_crypto::PublicKeyHandle::from(&mldsa_pk).to_string();
    let out_full = near_cmd(&config_home)
        .args([
            "contract",
            "state-init",
            "no-code",
            "no-data",
            "with-access-keys",
            &mldsa_pk.to_string(),
            "inspect",
            "account-id",
        ])
        .output()
        .unwrap();
    let out_handle = near_cmd(&config_home)
        .args([
            "contract",
            "state-init",
            "no-code",
            "no-data",
            "with-access-keys",
            &mldsa_handle,
            "inspect",
            "account-id",
        ])
        .output()
        .unwrap();
    assert!(out_full.status.success());
    assert!(out_handle.status.success());
    assert_eq!(out_full.stdout, out_handle.stdout);

    let out_kat_mldsa = near_cmd(&config_home)
        .args([
            "contract",
            "state-init",
            "no-code",
            "no-data",
            "with-access-keys",
            MLDSA65_HANDLE,
            "inspect",
            "account-id",
        ])
        .output()
        .unwrap();
    assert!(out_kat_mldsa.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out_kat_mldsa.stdout).trim(),
        "0un44g3fnxasczqwezj0papzaw4a5sze891yvggp8shm4acx1f03r0"
    );

    // 4. Contract by code hash + data + multiple keys across all key types
    let mixed_keys = format!("{MLDSA65_HANDLE}, {SECP256K1_PK}, {ED25519_PK_2}, {ED25519_PK_1}");
    let data_json = r#"{"/w==":"/u0=","YmV0YQ==":"Mg==","YWxwaGE=":"MQ==","AA==":"AQ=="}"#;
    let out_id = near_cmd(&config_home)
        .args([
            "contract",
            "state-init",
            "use-global-hash",
            CODE_HASH_0X22,
            "data-from-json",
            data_json,
            "with-access-keys",
            &mixed_keys,
            "inspect",
            "account-id",
        ])
        .output()
        .unwrap();
    assert!(
        out_id.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out_id.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out_id.stdout).trim(),
        "0ur7hf95bgzmmn80692zp4rjverxt2q46j0jrt00mscg1t7n1rfms0"
    );

    let out_borsh = near_cmd(&config_home)
        .args([
            "contract",
            "state-init",
            "use-global-hash",
            CODE_HASH_0X22,
            "data-from-json",
            data_json,
            "with-access-keys",
            &mixed_keys,
            "inspect",
            "state-init",
            "borsh",
        ])
        .output()
        .unwrap();
    assert!(out_borsh.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out_borsh.stdout).trim(),
        "AAEAIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIEAAAAAQAAAAABAAAAAQUAAABhbHBoYQEAAAAxBAAAAGJldGEBAAAAMgEAAAD/AgAAAP7tBAAAAADqSmxj4pxSCr71UHsTLsX5lUd2rr6+e5JCHuppFEbSLAD9FyQ4WqDHW2T7eM1gL6HZkf3r92sTxY7XAurINen2GAFNS2zRNhAyypvSrrnZAKpNRdnq2ArJQjN0xFGnJU0HZio+raLQ/iCLbSV86w8GQoRmLoV/V7ZrVMGYvTEN7TbQA1XYXzbBJqLgSc5X9lcMTH4IoPBHegyZrhPnOoWQRION"
    );

    // 5. Contract by account ID + data + ML-DSA-65 handle
    let out_acct = near_cmd(&config_home)
        .args([
            "contract",
            "state-init",
            "use-global-account-id",
            "contract.near",
            "data-from-json",
            r#"{"AAE=":"AgM=","b3duZXI=":"YWxpY2UubmVhcg=="}"#,
            "with-access-keys",
            MLDSA65_HANDLE,
            "inspect",
            "account-id",
        ])
        .output()
        .unwrap();
    assert!(out_acct.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out_acct.stdout).trim(),
        "0umksqb868pcpwk7wyx5bs8s39r5n1dfvndv1vh2p27h7z0mwxfvg0"
    );

    // 6. Empty V1
    let out_empty = near_cmd(&config_home)
        .args([
            "contract",
            "state-init",
            "no-code",
            "no-data",
            "no-access-keys",
            "inspect",
            "account-id",
        ])
        .output()
        .unwrap();
    assert!(out_empty.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out_empty.stdout).trim(),
        "0u1kajgpx8a97y8ap8y03pvt8kbm2p2cn9k5h17bgw1wa21j88865g"
    );

    let out_empty_keys = near_cmd(&config_home)
        .args([
            "contract",
            "state-init",
            "no-code",
            "no-data",
            "no-access-keys",
            "inspect",
            "access-keys",
        ])
        .output()
        .unwrap();
    assert!(out_empty_keys.status.success());
    assert_eq!(String::from_utf8_lossy(&out_empty_keys.stdout).trim(), "[]");
}

#[test]
fn test_inspect_universal_state_init_roundtrips_and_canonical_vectors() {
    let temp_dir = tempfile::tempdir().unwrap();
    let config_home = setup_offline_config(temp_dir.path());

    // Round-trip across direct, JSON, JSON file, borsh base64, borsh file, and data file.
    let data_file = temp_dir.path().join("data.json");
    std::fs::write(&data_file, r#"{"a2V5":"dmFsdWU="}"#).unwrap();

    let json_direct = near_cmd(&config_home)
        .args([
            "contract",
            "state-init",
            "use-global-hash",
            CODE_HASH_0X22,
            "data-from-file",
            data_file.to_str().unwrap(),
            "with-access-keys",
            MLDSA65_HANDLE,
            "inspect",
            "state-init",
            "json",
        ])
        .output()
        .unwrap();
    assert!(
        json_direct.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&json_direct.stderr)
    );
    let json_str = String::from_utf8_lossy(&json_direct.stdout)
        .trim()
        .to_string();

    let borsh_direct = near_cmd(&config_home)
        .args([
            "contract",
            "state-init",
            "from-json",
            &json_str,
            "inspect",
            "state-init",
            "borsh",
        ])
        .output()
        .unwrap();
    assert!(borsh_direct.status.success());
    let borsh_b64 = String::from_utf8_lossy(&borsh_direct.stdout)
        .trim()
        .to_string();

    let json_file = temp_dir.path().join("universal_state_init.json");
    std::fs::write(&json_file, &json_str).unwrap();
    let borsh_file = temp_dir.path().join("universal_state_init.borsh");
    std::fs::write(
        &borsh_file,
        near_primitives::serialize::from_base64(&borsh_b64).unwrap(),
    )
    .unwrap();

    for args in [
        vec!["from-json-file", json_file.to_str().unwrap()],
        vec!["from-borsh-base64", &borsh_b64],
        vec!["from-borsh-file", borsh_file.to_str().unwrap()],
    ] {
        let out = near_cmd(&config_home)
            .args(["contract", "state-init"])
            .args(&args)
            .args(["inspect", "state-init", "json"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?} stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), json_str);
    }

    let kv_out = near_cmd(&config_home)
        .args([
            "contract",
            "state-init",
            "from-borsh-base64",
            &borsh_b64,
            "inspect",
            "kv-map",
        ])
        .output()
        .unwrap();
    assert!(kv_out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&kv_out.stdout).trim(),
        r#"{"a2V5":"dmFsdWU="}"#
    );

    let keys_out = near_cmd(&config_home)
        .args([
            "contract",
            "state-init",
            "from-borsh-base64",
            &borsh_b64,
            "inspect",
            "access-keys",
        ])
        .output()
        .unwrap();
    assert!(keys_out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&keys_out.stdout).trim(),
        format!(r#"["{MLDSA65_HANDLE}"]"#)
    );

    // Every valid and invalid vector from the shared near-sdk-rs canonicality fixture.
    let vectors: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/universal_state_init.json")).unwrap();
    for vector in vectors["valid"].as_array().unwrap() {
        let bytes = hex::decode(vector["hex"].as_str().unwrap()).unwrap();
        let parsed = near_cli_rs::common::parse_borsh_universal_state_init(&bytes)
            .unwrap_or_else(|err| panic!("valid vector {} failed: {err}", vector["name"]));
        assert_eq!(
            near_cli_rs::common::derive_universal_account_id(&parsed).as_str(),
            vector["account_id"].as_str().unwrap(),
            "vector {}",
            vector["name"]
        );
    }
    for vector in vectors["invalid"].as_array().unwrap() {
        let bytes = hex::decode(vector["hex"].as_str().unwrap()).unwrap();
        assert!(
            near_cli_rs::common::parse_borsh_universal_state_init(&bytes).is_err(),
            "invalid vector {} unexpectedly succeeded",
            vector["name"]
        );
    }

    // Exercise the CLI error path on non-canonical borsh bytes (unsorted storage keys).
    let non_canonical_b64 = near_primitives::serialize::to_base64(
        &hex::decode("0000020000000100000062000000000200000061610000000000000000").unwrap(),
    );
    let err_out = near_cmd(&config_home)
        .args([
            "contract",
            "state-init",
            "from-borsh-base64",
            &non_canonical_b64,
            "inspect",
            "account-id",
        ])
        .output()
        .unwrap();
    assert!(!err_out.status.success());
    let err_stderr = String::from_utf8_lossy(&err_out.stderr);
    assert!(err_stderr.contains("canonical"), "stderr: {err_stderr}");
    assert!(
        !err_stderr.contains("deterministic-state-init"),
        "unexpected migration hint on non-canonical 0u bytes: {err_stderr}"
    );
}

#[test]
fn test_legacy_deterministic_payloads_rejected_with_migration_hint() {
    use near_primitives::action::GlobalContractIdentifier;
    use near_primitives::deterministic_account_id::{
        DeterministicAccountStateInit, DeterministicAccountStateInitV1,
    };

    let temp_dir = tempfile::tempdir().unwrap();
    let config_home = setup_offline_config(temp_dir.path());

    let legacy = DeterministicAccountStateInit::V1(DeterministicAccountStateInitV1 {
        code: GlobalContractIdentifier::CodeHash(CryptoHash([0x22; 32])),
        data: std::collections::BTreeMap::from([(vec![0, 1, 2], vec![3, 4, 5])]),
    });
    let legacy_json = serde_json::to_string(&legacy).unwrap();
    let legacy_b64 = near_primitives::serialize::to_base64(&borsh::to_vec(&legacy).unwrap());

    for args in [
        vec![
            "contract",
            "state-init",
            "from-json",
            &legacy_json,
            "inspect",
            "account-id",
        ],
        vec![
            "contract",
            "state-init",
            "from-borsh-base64",
            &legacy_b64,
            "inspect",
            "account-id",
        ],
        vec![
            "transaction",
            "construct-transaction",
            "alice.near",
            "state-init",
            "from-json",
            &legacy_json,
            "deposit",
            "0 NEAR",
            "skip",
            "network-config",
            "sandbox",
            "sign-later",
            "--signer-public-key",
            DUMMY_PUBLIC_KEY,
            "--nonce",
            "0",
            "--block-hash",
            DUMMY_BLOCK_HASH,
            "display",
        ],
    ] {
        let out = near_cmd(&config_home).args(&args).output().unwrap();
        assert!(!out.status.success(), "{args:?} unexpectedly succeeded");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("deterministic-state-init"),
            "{args:?} missing migration hint: {stderr}"
        );
    }

    // Unknown JSON fields (such as camelCase `accessKeys`) must be rejected rather than silently
    // deriving an empty 0u account with no controlling key.
    let camel_case_out = near_cmd(&config_home)
        .args([
            "contract",
            "state-init",
            "from-json",
            &format!(r#"{{"v1":{{"accessKeys":["{ED25519_PK_1}"]}}}}"#),
            "inspect",
            "account-id",
        ])
        .output()
        .unwrap();
    assert!(!camel_case_out.status.success());
    let camel_stderr = String::from_utf8_lossy(&camel_case_out.stderr);
    assert!(
        camel_stderr.contains("accessKeys"),
        "stderr: {camel_stderr}"
    );
    assert!(
        !camel_stderr.contains("deterministic-state-init"),
        "stderr: {camel_stderr}"
    );

    // Uppercase `V1` with `access_keys` must NOT trigger the legacy 0s migration hint, and
    // `deterministic-state-init` must also reject `access_keys` rather than silently dropping them.
    let miscased_universal = format!(
        r#"{{"V1":{{"code":{{"hash":"{CODE_HASH_0X22}"}},"data":{{}},"access_keys":["{ED25519_PK_1}"]}}}}"#
    );
    let miscased_out = near_cmd(&config_home)
        .args([
            "contract",
            "state-init",
            "from-json",
            &miscased_universal,
            "inspect",
            "account-id",
        ])
        .output()
        .unwrap();
    assert!(!miscased_out.status.success());
    assert!(
        !String::from_utf8_lossy(&miscased_out.stderr).contains("deterministic-state-init"),
        "stderr: {}",
        String::from_utf8_lossy(&miscased_out.stderr)
    );
    let legacy_drop_out = near_cmd(&config_home)
        .args([
            "contract",
            "deterministic-state-init",
            "from-json",
            &miscased_universal,
            "inspect",
            "account-id",
        ])
        .output()
        .unwrap();
    assert!(!legacy_drop_out.status.success());
    assert!(
        String::from_utf8_lossy(&legacy_drop_out.stderr).contains("access_keys"),
        "stderr: {}",
        String::from_utf8_lossy(&legacy_drop_out.stderr)
    );

    // Legacy scripted `state-init use-global-hash ... data-from-json ... inspect|deposit` must
    // fail loudly with a clap error AND print a migration hint pointing to `deterministic-state-init`.
    for legacy_args in [
        vec![
            "contract",
            "state-init",
            "use-global-hash",
            CODE_HASH_0X22,
            "data-from-json",
            "{}",
            "inspect",
            "account-id",
        ],
        vec![
            "transaction",
            "construct-transaction",
            "alice.near",
            "state-init",
            "use-global-hash",
            CODE_HASH_0X22,
            "data-from-json",
            "{}",
            "deposit",
            "0 NEAR",
            "skip",
            "network-config",
            "sandbox",
            "sign-later",
            "--signer-public-key",
            DUMMY_PUBLIC_KEY,
            "--nonce",
            "0",
            "--block-hash",
            DUMMY_BLOCK_HASH,
            "display",
        ],
    ] {
        let out = near_cmd(&config_home).args(&legacy_args).output().unwrap();
        assert!(
            !out.status.success(),
            "{legacy_args:?} unexpectedly succeeded"
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("deterministic-state-init") && stderr.contains("no-access-keys"),
            "{legacy_args:?} missing migration hint: {stderr}"
        );
    }

    // Genuine invalid flags on `state-init` must not trigger the legacy builder hint.
    let bogus_flag_out = near_cmd(&config_home)
        .args(["contract", "state-init", "--definitely-not-a-flag"])
        .output()
        .unwrap();
    assert!(!bogus_flag_out.status.success());
    assert!(
        !String::from_utf8_lossy(&bogus_flag_out.stderr).contains("deterministic-state-init"),
        "unexpected legacy hint on invalid flag: {}",
        String::from_utf8_lossy(&bogus_flag_out.stderr)
    );
}

#[test]
fn test_construct_transaction_universal_state_init_wire_bytes() {
    let temp_dir = tempfile::tempdir().unwrap();
    let config_home = setup_offline_config(temp_dir.path());

    let out = near_cmd(&config_home)
        .args([
            "transaction",
            "construct-transaction",
            "alice.near",
            "state-init",
            "use-global-hash",
            CODE_HASH_0X22,
            "data-from-json",
            r#"{"a2V5":"dmFsdWU="}"#,
            "no-access-keys",
            "deposit",
            "1 NEAR",
            "add-action",
            "transfer",
            "0.25 NEAR",
            "skip",
            "network-config",
            "sandbox",
            "sign-later",
            "--signer-public-key",
            DUMMY_PUBLIC_KEY,
            "--nonce",
            "7",
            "--block-hash",
            DUMMY_BLOCK_HASH,
            "display",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let tx = extract_unsigned_tx(&stdout);
    assert_eq!(tx.signer_id.as_str(), "alice.near");
    assert_eq!(
        tx.receiver_id.as_str(),
        "0uzvdgbyea2rd8ywx0kw3cg4vc0ez1x5fc2gyks4fdz9ae0xxvzan0"
    );
    assert_eq!(tx.actions.len(), 2);

    let action_bytes = borsh::to_vec(&tx.actions[0]).unwrap();
    assert_eq!(
        hex::encode(&action_bytes),
        "0f3b000000000100222222222222222222222222222222222222222222222222222222222222222201000000030000006b65790500000076616c756500000000000000a1edccce1bc2d3000000000000"
    );
    assert_eq!(
        tx.actions[1],
        Action::Transfer(TransferAction {
            deposit: near_token::NearToken::from_millinear(250),
        })
    );
}

#[tokio::test]
async fn test_universal_state_init_execute_initializes_uninitialized_and_skips_initialized()
-> Result<(), Box<dyn std::error::Error>> {
    let funder = near_sandbox::GenesisAccount::default_with_name("funder.near".parse()?);
    let ctx = common::prepare_tests_with_accounts(vec![funder.clone()]).await?;
    let client = JsonRpcClient::connect(ctx.sandbox.rpc_addr.as_str());

    let mldsa_pk = near_crypto::SecretKey::from_seed(near_crypto::KeyType::MLDSA65, "sandbox-init")
        .public_key();
    let state_init = near_cli_rs::common::build_key_only_universal_state_init(&mldsa_pk);
    let universal_id = near_cli_rs::common::derive_universal_account_id(&state_init);

    // Fund the 0u account first so it enters AccountState::Uninitialized.
    let signer = near_crypto::InMemorySigner::from_secret_key(
        funder.account_id.clone(),
        funder.private_key.parse()?,
    );
    let funder_key = client
        .call(methods::query::RpcQueryRequest {
            block_reference: near_primitives::types::Finality::Final.into(),
            request: QueryRequest::ViewAccessKey {
                account_id: funder.account_id.clone(),
                public_key: signer.public_key(),
            },
        })
        .await?;
    let QueryResponseKind::AccessKey(funder_access_key) = funder_key.kind else {
        panic!("expected access key view");
    };
    let transfer_tx = Transaction::V0(TransactionV0 {
        signer_id: funder.account_id.clone(),
        public_key: signer.public_key(),
        nonce: funder_access_key.nonce + 1,
        receiver_id: universal_id.clone(),
        block_hash: funder_key.block_hash,
        actions: vec![Action::Transfer(TransferAction {
            deposit: near_token::NearToken::from_near(1),
        })],
    });
    let (hash, _) = transfer_tx.get_hash_and_size();
    client
        .call(methods::send_tx::RpcSendTransactionRequest {
            signed_transaction: SignedTransaction::new(signer.sign(hash.as_ref()), transfer_tx),
            wait_until: TxExecutionStatus::Final,
        })
        .await?;

    let execute = || {
        near_cmd(&ctx.config_home)
            .args([
                "contract",
                "state-init",
                "no-code",
                "no-data",
                "with-access-keys",
                &mldsa_pk.to_string(),
                "execute",
                "0.1 NEAR",
                "sign-as",
                funder.account_id.as_str(),
                "network-config",
                "sandbox",
                "sign-with-plaintext-private-key",
                &funder.private_key,
                "send",
            ])
            .output()
    };

    // First execute must NOT skip the funded-but-uninitialized 0u account.
    let first = execute()?;
    let first_stderr = String::from_utf8_lossy(&first.stderr);
    assert!(
        first.status.success(),
        "first state-init failed: {first_stderr}"
    );
    assert!(
        first_stderr.contains(&format!(
            "New universal account <{universal_id}> has been successfully created."
        )),
        "unexpected first output: {first_stderr}"
    );

    let view_account = client
        .call(methods::query::RpcQueryRequest {
            block_reference: near_primitives::types::Finality::Final.into(),
            request: QueryRequest::ViewAccount {
                account_id: universal_id.clone(),
            },
        })
        .await?;
    let QueryResponseKind::ViewAccount(account_view) = view_account.kind else {
        panic!("expected ViewAccount");
    };
    assert!(account_view.state.is_initialized());

    let view_key = client
        .call(methods::query::RpcQueryRequest {
            block_reference: near_primitives::types::Finality::Final.into(),
            request: QueryRequest::ViewAccessKey {
                account_id: universal_id.clone(),
                public_key: mldsa_pk.clone(),
            },
        })
        .await?;
    let QueryResponseKind::AccessKey(access_key_view) = view_key.kind else {
        panic!("expected AccessKey view");
    };
    assert_eq!(
        access_key_view.permission,
        near_primitives::views::AccessKeyPermissionView::FullAccess
    );

    // Second execute must detect that the universal account is already initialized and skip.
    let second = execute()?;
    let second_stderr = String::from_utf8_lossy(&second.stderr);
    assert!(second.status.success(), "retry failed: {second_stderr}");
    assert!(
        second_stderr.contains(&format!(
            "Universal account <{universal_id}> is already initialized on <sandbox> network. No transaction needed."
        )),
        "retry did not skip: {second_stderr}"
    );
    assert!(
        !second_stderr.contains("successfully created"),
        "retry submitted a second tx: {second_stderr}"
    );

    let offline = near_cmd(&ctx.config_home)
        .args([
            "--offline",
            "contract",
            "state-init",
            "no-code",
            "no-data",
            "with-access-keys",
            &mldsa_pk.to_string(),
            "execute",
            "0.1 NEAR",
            "sign-as",
            funder.account_id.as_str(),
            "network-config",
            "sandbox",
            "sign-later",
            "--signer-public-key",
            DUMMY_PUBLIC_KEY,
            "--nonce",
            "1",
            "--block-hash",
            DUMMY_BLOCK_HASH,
            "display",
        ])
        .output()?;
    let offline_stderr = String::from_utf8_lossy(&offline.stderr);
    assert!(
        offline.status.success(),
        "offline execute failed: {offline_stderr}"
    );
    assert!(
        !offline_stderr.contains("is already initialized"),
        "offline execute queried RPC: {offline_stderr}"
    );
    let offline_tx = extract_unsigned_tx(&String::from_utf8_lossy(&offline.stdout));
    assert_eq!(offline_tx.receiver_id, universal_id);
    assert_eq!(offline_tx.actions.len(), 1);
    assert!(matches!(
        offline_tx.actions[0],
        Action::UniversalStateInit(_)
    ));

    Ok(())
}

#[tokio::test]
async fn test_construct_and_reconstruct_universal_state_init_on_sandbox()
-> Result<(), Box<dyn std::error::Error>> {
    let funder = near_sandbox::GenesisAccount::default_with_name("funder.near".parse()?);
    let ctx = common::prepare_tests_with_accounts(vec![funder.clone()]).await?;
    let client = JsonRpcClient::connect(ctx.sandbox.rpc_addr.as_str());

    let wasm_path = ctx.temp_dir.path().join("empty.wasm");
    std::fs::write(&wasm_path, EMPTY_WASM)?;
    let code_hash = CryptoHash::hash_bytes(EMPTY_WASM);

    let deploy = near_cmd(&ctx.config_home)
        .args([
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
        ])
        .output()?;
    assert!(
        deploy.status.success(),
        "global deploy failed: {}",
        String::from_utf8_lossy(&deploy.stderr)
    );

    let access_key =
        near_crypto::SecretKey::from_seed(near_crypto::KeyType::ED25519, "reconstruct")
            .public_key();
    let expected_state_init = near_cli_rs::common::build_universal_state_init(
        Some(near_primitives::action::GlobalContractIdentifier::CodeHash(
            code_hash,
        )),
        std::collections::BTreeMap::from([(vec![0, 1, 2], vec![3, 4, 5])]),
        [near_crypto::PublicKeyHandle::from(&access_key)],
    );
    let expected_receiver = near_cli_rs::common::derive_universal_account_id(&expected_state_init);

    let send_out = near_cmd(&ctx.config_home)
        .args([
            "transaction",
            "construct-transaction",
            funder.account_id.as_str(),
            "state-init",
            "use-global-hash",
            &code_hash.to_string(),
            "data-from-json",
            r#"{"AAEC":"AwQF"}"#,
            "with-access-keys",
            &access_key.to_string(),
            "deposit",
            "1 NEAR",
            "skip",
            "network-config",
            "sandbox",
            "sign-with-plaintext-private-key",
            &funder.private_key,
            "send",
        ])
        .output()?;
    let send_stderr = String::from_utf8_lossy(&send_out.stderr);
    assert!(
        send_out.status.success(),
        "construct-transaction send failed: {send_stderr}"
    );
    assert!(
        send_stderr.contains(&format!(
            "New universal account <{expected_receiver}> has been successfully created."
        )),
        "unexpected send output: {send_stderr}"
    );

    let tx_id_re = regex::Regex::new(r"Transaction ID:\s+([1-9A-HJ-NP-Za-km-z]+)").unwrap();
    let tx_hash = tx_id_re
        .captures(&send_stderr)
        .unwrap_or_else(|| panic!("missing Transaction ID in stderr:\n{send_stderr}"))
        .get(1)
        .unwrap()
        .as_str();

    // Verify account contract + state + access key on-chain.
    let view_account = client
        .call(methods::query::RpcQueryRequest {
            block_reference: near_primitives::types::Finality::Final.into(),
            request: QueryRequest::ViewAccount {
                account_id: expected_receiver.clone(),
            },
        })
        .await?;
    let QueryResponseKind::ViewAccount(account_view) = view_account.kind else {
        panic!("expected ViewAccount");
    };
    assert!(account_view.state.is_initialized());
    assert_eq!(account_view.global_contract_hash, Some(code_hash));

    let view_state = client
        .call(methods::query::RpcQueryRequest {
            block_reference: near_primitives::types::Finality::Final.into(),
            request: QueryRequest::ViewState {
                account_id: expected_receiver.clone(),
                prefix: vec![].into(),
                include_proof: false,
                after_key: None,
                limit: None,
            },
        })
        .await?;
    let QueryResponseKind::ViewState(state_view) = view_state.kind else {
        panic!("expected ViewState");
    };
    assert_eq!(state_view.values.len(), 1);
    assert_eq!(state_view.values[0].key.as_slice(), &[0, 1, 2]);
    assert_eq!(state_view.values[0].value.as_slice(), &[3, 4, 5]);

    // Reconstruct the on-chain UniversalStateInit transaction and verify round-trip action equality.
    let reconstruct_out = near_cmd(&ctx.config_home)
        .args([
            "transaction",
            "reconstruct-transaction",
            tx_hash,
            "network-config",
            "sandbox",
        ])
        .output()?;
    assert!(
        reconstruct_out.status.success(),
        "reconstruct-transaction failed: {}",
        String::from_utf8_lossy(&reconstruct_out.stderr)
    );
    let reconstructed_cmd = String::from_utf8_lossy(&reconstruct_out.stdout)
        .trim()
        .to_string();
    let mut reconstructed_args = shell_words::split(&reconstructed_cmd)?;
    reconstructed_args.remove(0);
    reconstructed_args.extend([
        "sign-later".to_owned(),
        "--signer-public-key".to_owned(),
        DUMMY_PUBLIC_KEY.to_owned(),
        "--nonce".to_owned(),
        "0".to_owned(),
        "--block-hash".to_owned(),
        DUMMY_BLOCK_HASH.to_owned(),
        "display".to_owned(),
    ]);

    let rerun_out = near_cmd(&ctx.config_home)
        .args(&reconstructed_args)
        .output()?;
    assert!(
        rerun_out.status.success(),
        "reconstructed command failed: {}",
        String::from_utf8_lossy(&rerun_out.stderr)
    );
    let reconstructed_tx = extract_unsigned_tx(&String::from_utf8_lossy(&rerun_out.stdout));
    assert_eq!(reconstructed_tx.signer_id, funder.account_id);
    assert_eq!(reconstructed_tx.receiver_id, expected_receiver);
    assert_eq!(
        reconstructed_tx.actions,
        vec![Action::UniversalStateInit(Box::new(
            UniversalStateInitAction {
                state_init: expected_state_init.to_raw(),
                deposit: near_token::NearToken::from_near(1),
            }
        ))]
    );

    Ok(())
}
