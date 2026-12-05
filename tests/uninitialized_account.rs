mod common;

use near_jsonrpc_client::{JsonRpcClient, methods};
use near_jsonrpc_primitives::types::query::{QueryResponseKind, RpcQueryError};
use near_primitives::transaction::{
    Action, SignedTransaction, Transaction, TransactionV0, TransferAction,
};
use near_primitives::universal_state_init::{UniversalStateInit, UniversalStateInitV1};
use near_primitives::views::{QueryRequest, TxExecutionStatus};

/// A transfer to a `0u` id creates a funded account that stays uninitialized until its state
/// init runs, and nearcore 2.15 answers `view_access_key` on it with `UNINITIALIZED_ACCOUNT`.
/// The access-key check must return that error instead of asking whether to try again.
#[tokio::test]
async fn access_key_check_reports_an_uninitialized_account()
-> Result<(), Box<dyn std::error::Error>> {
    let funder = near_sandbox::GenesisAccount::default_with_name("funder.near".parse()?);
    let ctx = common::prepare_tests_with_accounts(vec![funder.clone()]).await?;
    let client = JsonRpcClient::connect(ctx.sandbox.rpc_addr.as_str());

    // Any key works: it only has to be part of the state init that the `0u` id is derived from.
    let public_key: near_crypto::PublicKey = funder.public_key.parse()?;
    let state_init = UniversalStateInit::V1(UniversalStateInitV1 {
        code: None,
        data: Default::default(),
        access_keys: [(&public_key).into()].into(),
    })
    .to_raw();
    let account_id = near_primitives::utils::derive_universal_account_id(&state_init);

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
        panic!("expected an access key view, got {:?}", funder_key.kind);
    };
    let transaction = Transaction::V0(TransactionV0 {
        signer_id: funder.account_id.clone(),
        public_key: signer.public_key(),
        nonce: funder_access_key.nonce + 1,
        receiver_id: account_id.clone(),
        block_hash: funder_key.block_hash,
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

    let rpc_url: url::Url = format!("{}/", ctx.sandbox.rpc_addr).parse()?;
    let network_config = near_cli_rs::config::NetworkConfig {
        network_name: "sandbox".to_string(),
        rpc_url: rpc_url.clone(),
        rpc_api_key: None,
        wallet_url: rpc_url.clone(),
        explorer_transaction_url: rpc_url.join("transactions/")?,
        linkdrop_account_id: None,
        near_social_db_contract_account_id: None,
        faucet_url: None,
        meta_transaction_relayer_url: None,
        fastnear_url: None,
        staking_pools_factory_account_id: None,
        coingecko_url: None,
        mpc_contract_account_id: None,
        tx_wait_until: None,
        nearblocks_url: None,
    };
    let result = tokio::task::spawn_blocking(move || {
        near_cli_rs::common::verify_account_access_key(account_id, public_key, network_config)
    })
    .await?;

    match result {
        Err(near_cli_rs::common::AccountStateError::JsonRpcError(
            near_jsonrpc_client::errors::JsonRpcError::ServerError(
                near_jsonrpc_client::errors::JsonRpcServerError::HandlerError(
                    RpcQueryError::UninitializedAccount { .. },
                ),
            ),
        )) => Ok(()),
        other => panic!("expected UNINITIALIZED_ACCOUNT, got {other:?}"),
    }
}
