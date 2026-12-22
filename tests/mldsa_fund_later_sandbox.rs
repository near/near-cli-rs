mod common;

use std::path::Path;
use std::process::Command;

use near_cli_rs::common::{KeyPairProperties, is_universal_account};
use near_jsonrpc_client::{JsonRpcClient, methods};
use near_jsonrpc_primitives::types::query::{QueryResponseKind, RpcQueryError};
use near_primitives::transaction::{
    Action, SignedTransaction, Transaction, TransactionV0, TransferAction,
};
use near_primitives::views::{QueryRequest, TxExecutionStatus};

const NEP649_MNEMONIC: &str = "orbit pill once attitude garbage prefer afford what banner weird path present dream tide unfold despair inject physical lens battle fancy finish fever toward";

fn near_cmd(config_home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_near"));
    command
        .current_dir(config_home)
        .env("HOME", config_home)
        .env("XDG_CONFIG_HOME", config_home)
        .env("APPDATA", config_home);
    command
}

async fn fund_account(
    client: &JsonRpcClient,
    funder: &near_sandbox::GenesisAccount,
    receiver_id: &near_primitives::types::AccountId,
    deposit: near_token::NearToken,
) -> Result<(), Box<dyn std::error::Error>> {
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
        panic!("expected AccessKey view");
    };
    let tx = Transaction::V0(TransactionV0 {
        signer_id: funder.account_id.clone(),
        public_key: signer.public_key(),
        nonce: funder_access_key.nonce + 1,
        receiver_id: receiver_id.clone(),
        block_hash: funder_key.block_hash,
        actions: vec![Action::Transfer(TransferAction { deposit })],
    });
    let (hash, _) = tx.get_hash_and_size();
    client
        .call(methods::send_tx::RpcSendTransactionRequest {
            signed_transaction: SignedTransaction::new(signer.sign(hash.as_ref()), tx),
            wait_until: TxExecutionStatus::Final,
        })
        .await?;
    Ok(())
}

async fn view_account_balance_and_bootstrap(
    client: &JsonRpcClient,
    account_id: &near_primitives::types::AccountId,
) -> Result<(near_token::NearToken, Option<u64>), Box<dyn std::error::Error>> {
    let resp = client
        .call(methods::query::RpcQueryRequest {
            block_reference: near_primitives::types::Finality::Final.into(),
            request: QueryRequest::ViewAccount {
                account_id: account_id.clone(),
            },
        })
        .await?;
    let QueryResponseKind::ViewAccount(view) = resp.kind else {
        panic!("expected ViewAccount");
    };
    Ok((view.amount, view.bootstrap_nonce))
}

#[tokio::test]
async fn sandbox_fund_later_mldsa65_self_addressed_bootstrap_and_subsequent_tx()
-> Result<(), Box<dyn std::error::Error>> {
    let funder = near_sandbox::GenesisAccount::default_with_name("funder.near".parse()?);
    let ctx = common::prepare_tests_with_accounts(vec![funder.clone()]).await?;
    let client = JsonRpcClient::connect(ctx.sandbox.rpc_addr.as_str());

    // 1. Create a 0u ML-DSA-65 account via `create-account fund-later use-auto-generation`.
    let keys_dir = ctx.temp_dir.path().join("implicit");
    let created = near_cmd(&ctx.config_home)
        .args([
            "account",
            "create-account",
            "fund-later",
            "use-auto-generation",
            "--signature-scheme",
            "ml-dsa-65",
            "save-to-folder",
        ])
        .arg(&keys_dir)
        .output()?;
    assert!(
        created.status.success(),
        "fund-later failed: {}",
        String::from_utf8_lossy(&created.stderr)
    );
    let key_file = std::fs::read_dir(&keys_dir)?.next().unwrap()?.path();
    let props: KeyPairProperties = serde_json::from_slice(&std::fs::read(&key_file)?)?;
    let account_id = props.implicit_account_id.clone();
    let public_key: near_crypto::PublicKey = props.public_key_str.parse()?;
    let expected_handle = near_crypto::PublicKeyHandle::from(&public_key);
    assert!(is_universal_account(&account_id));

    // 2. Fund the 0u account so it exists in the Uninitialized state.
    fund_account(
        &client,
        &funder,
        &account_id,
        near_token::NearToken::from_near(2),
    )
    .await?;
    let (_, bootstrap_nonce) = view_account_balance_and_bootstrap(&client, &account_id).await?;
    assert!(
        bootstrap_nonce.is_some(),
        "funded 0u account should be uninitialized with a bootstrap_nonce"
    );
    let key_check = client
        .call(methods::query::RpcQueryRequest {
            block_reference: near_primitives::types::Finality::Final.into(),
            request: QueryRequest::ViewAccessKey {
                account_id: account_id.clone(),
                public_key: public_key.clone(),
            },
        })
        .await;
    assert!(matches!(
        key_check,
        Err(near_jsonrpc_client::errors::JsonRpcError::ServerError(
            near_jsonrpc_client::errors::JsonRpcServerError::HandlerError(
                RpcQueryError::UninitializedAccount { .. }
            )
        ))
    ));

    // 3. First transaction (self-addressed `add-key`): CLI prepends UniversalStateInit and uses bootstrap_nonce + 1.
    let extra_pk = near_crypto::SecretKey::from_random(near_crypto::KeyType::ED25519).public_key();
    let add_key = near_cmd(&ctx.config_home)
        .args([
            "account",
            "add-key",
            account_id.as_str(),
            "grant-full-access",
            "use-manually-provided-public-key",
            &extra_pk.to_string(),
            "network-config",
            "sandbox",
            "sign-with-access-key-file",
        ])
        .arg(&key_file)
        .args(["send"])
        .output()?;
    assert!(
        add_key.status.success(),
        "self-addressed bootstrap add-key failed: {}",
        String::from_utf8_lossy(&add_key.stderr)
    );

    // 4. Account is now initialized with both the ML-DSA-65 handle and the added Ed25519 key.
    let (_, bootstrap_after) = view_account_balance_and_bootstrap(&client, &account_id).await?;
    assert!(
        bootstrap_after.is_none(),
        "0u account should be initialized after bootstrap"
    );
    let keys_resp = client
        .call(methods::query::RpcQueryRequest {
            block_reference: near_primitives::types::Finality::Final.into(),
            request: QueryRequest::ViewAccessKeyList {
                account_id: account_id.clone(),
                after_key: None,
                limit: None,
            },
        })
        .await?;
    let QueryResponseKind::AccessKeyList(key_list) = keys_resp.kind else {
        panic!("expected AccessKeyList");
    };
    let handles: Vec<String> = key_list
        .keys
        .iter()
        .map(|k| k.public_key.to_string())
        .collect();
    assert!(
        handles.contains(&expected_handle.to_string()),
        "{handles:?}"
    );
    assert!(handles.contains(&extra_pk.to_string()), "{handles:?}");

    // 5. Subsequent transaction uses the saved ML-DSA-65 credentials over the ordinary nonce path.
    let (funder_before, _) =
        view_account_balance_and_bootstrap(&client, &funder.account_id).await?;
    let transfer = near_cmd(&ctx.config_home)
        .args([
            "tokens",
            account_id.as_str(),
            "send-near",
            funder.account_id.as_str(),
            "0.1 NEAR",
            "network-config",
            "sandbox",
            "sign-with-access-key-file",
        ])
        .arg(&key_file)
        .args(["send"])
        .output()?;
    assert!(
        transfer.status.success(),
        "subsequent ML-DSA-65 transfer failed: {}",
        String::from_utf8_lossy(&transfer.stderr)
    );
    let (funder_after, _) = view_account_balance_and_bootstrap(&client, &funder.account_id).await?;
    assert_eq!(
        funder_after.as_yoctonear() - funder_before.as_yoctonear(),
        near_token::NearToken::from_millinear(100).as_yoctonear()
    );

    Ok(())
}

#[tokio::test]
async fn sandbox_fund_later_seed_phrase_deferred_bootstrap_and_sign_with_seed_phrase()
-> Result<(), Box<dyn std::error::Error>> {
    let funder = near_sandbox::GenesisAccount::default_with_name("funder.near".parse()?);
    let recipient = near_sandbox::GenesisAccount::default_with_name("recipient.near".parse()?);
    let ctx = common::prepare_tests_with_accounts(vec![funder.clone(), recipient.clone()]).await?;
    let client = JsonRpcClient::connect(ctx.sandbox.rpc_addr.as_str());

    let keys_dir = ctx.temp_dir.path().join("implicit");
    let created = near_cmd(&ctx.config_home)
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
        .output()?;
    assert!(
        created.status.success(),
        "use-seed-phrase failed: {}",
        String::from_utf8_lossy(&created.stderr)
    );
    let key_file = std::fs::read_dir(&keys_dir)?.next().unwrap()?.path();
    let props: KeyPairProperties = serde_json::from_slice(&std::fs::read(&key_file)?)?;
    let account_id = props.implicit_account_id.clone();

    fund_account(
        &client,
        &funder,
        &account_id,
        near_token::NearToken::from_near(2),
    )
    .await?;

    // First transaction is addressed to a different account (`recipient.near`):
    // CLI sends the self-signed UniversalStateInit bootstrap first, then signs & sends the transfer.
    let (recipient_before, _) =
        view_account_balance_and_bootstrap(&client, &recipient.account_id).await?;
    let first_send = near_cmd(&ctx.config_home)
        .args([
            "tokens",
            account_id.as_str(),
            "send-near",
            recipient.account_id.as_str(),
            "0.25 NEAR",
            "network-config",
            "sandbox",
            "sign-with-access-key-file",
        ])
        .arg(&key_file)
        .args(["send"])
        .output()?;
    assert!(
        first_send.status.success(),
        "deferred bootstrap send-near failed: {}",
        String::from_utf8_lossy(&first_send.stderr)
    );

    let (_, bootstrap_after) = view_account_balance_and_bootstrap(&client, &account_id).await?;
    assert!(bootstrap_after.is_none());
    let (recipient_after, _) =
        view_account_balance_and_bootstrap(&client, &recipient.account_id).await?;
    assert_eq!(
        recipient_after.as_yoctonear() - recipient_before.as_yoctonear(),
        near_token::NearToken::from_millinear(250).as_yoctonear()
    );

    // Subsequent transaction using `sign-with-seed-phrase` (auto-detecting ML-DSA-65 for 0u).
    let second_send = near_cmd(&ctx.config_home)
        .args([
            "tokens",
            account_id.as_str(),
            "send-near",
            recipient.account_id.as_str(),
            "0.1 NEAR",
            "network-config",
            "sandbox",
            "sign-with-seed-phrase",
            NEP649_MNEMONIC,
            "--seed-phrase-hd-path",
            "m/44'/397'/0'",
            "send",
        ])
        .output()?;
    assert!(
        second_send.status.success(),
        "sign-with-seed-phrase on 0u failed: {}",
        String::from_utf8_lossy(&second_send.stderr)
    );
    let (recipient_final, _) =
        view_account_balance_and_bootstrap(&client, &recipient.account_id).await?;
    assert_eq!(
        recipient_final.as_yoctonear() - recipient_after.as_yoctonear(),
        near_token::NearToken::from_millinear(100).as_yoctonear()
    );

    Ok(())
}

#[tokio::test]
async fn sandbox_sign_with_legacy_keychain_bootstraps_uninitialized_0u_account()
-> Result<(), Box<dyn std::error::Error>> {
    let funder = near_sandbox::GenesisAccount::default_with_name("funder.near".parse()?);
    let recipient = near_sandbox::GenesisAccount::default_with_name("recipient.near".parse()?);
    let ctx = common::prepare_tests_with_accounts(vec![funder.clone(), recipient.clone()]).await?;
    let client = JsonRpcClient::connect(ctx.sandbox.rpc_addr.as_str());

    let keys_dir = ctx.temp_dir.path().join("implicit");
    let created = near_cmd(&ctx.config_home)
        .args([
            "account",
            "create-account",
            "fund-later",
            "use-auto-generation",
            "--signature-scheme",
            "ml-dsa-65",
            "save-to-folder",
        ])
        .arg(&keys_dir)
        .output()?;
    assert!(created.status.success());
    let key_file = std::fs::read_dir(&keys_dir)?.next().unwrap()?.path();
    let props: KeyPairProperties = serde_json::from_slice(&std::fs::read(&key_file)?)?;
    let account_id = props.implicit_account_id.clone();

    // Import into legacy keychain (creates `<network>/<0u>/<ml-dsa-65-hash_...>.json`).
    let imported = near_cmd(&ctx.config_home)
        .args([
            "account",
            "import-account",
            "using-private-key",
            &props.secret_keypair_str,
            account_id.as_str(),
            "network-config",
            "sandbox",
            "save-to-legacy-keychain",
        ])
        .output()?;
    assert!(
        imported.status.success(),
        "import-account failed: {}",
        String::from_utf8_lossy(&imported.stderr)
    );

    fund_account(
        &client,
        &funder,
        &account_id,
        near_token::NearToken::from_near(2),
    )
    .await?;

    let (recipient_before, _) =
        view_account_balance_and_bootstrap(&client, &recipient.account_id).await?;
    let sent = near_cmd(&ctx.config_home)
        .args([
            "tokens",
            account_id.as_str(),
            "send-near",
            recipient.account_id.as_str(),
            "0.1 NEAR",
            "network-config",
            "sandbox",
            "sign-with-legacy-keychain",
            "send",
        ])
        .output()?;
    assert!(
        sent.status.success(),
        "sign-with-legacy-keychain bootstrap failed: {}",
        String::from_utf8_lossy(&sent.stderr)
    );
    let (recipient_after, _) =
        view_account_balance_and_bootstrap(&client, &recipient.account_id).await?;
    assert_eq!(
        recipient_after.as_yoctonear() - recipient_before.as_yoctonear(),
        near_token::NearToken::from_millinear(100).as_yoctonear()
    );

    Ok(())
}
