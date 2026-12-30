use color_eyre::eyre::{ContextCompat, WrapErr};
use near_primitives::transaction::TransactionV0;

use crate::common::{JsonRpcClientExt, RpcQueryResponseExt};

pub struct OfflineSignParams {
    pub nonce: Option<u64>,
    pub block_hash: Option<crate::types::crypto_hash::CryptoHash>,
    pub block_height: Option<near_primitives::types::BlockHeight>,
    pub nonce_index: Option<u64>,
    pub meta_transaction_valid_for: Option<u64>,
}

pub fn is_universal_uninitialized_rpc_error(
    account_id: &near_primitives::types::AccountId,
    err: &near_jsonrpc_client::errors::JsonRpcError<
        near_jsonrpc_primitives::types::query::RpcQueryError,
    >,
) -> bool {
    crate::common::is_universal_account(account_id)
        && matches!(
            err,
            near_jsonrpc_client::errors::JsonRpcError::ServerError(
                near_jsonrpc_client::errors::JsonRpcServerError::HandlerError(
                    near_jsonrpc_primitives::types::query::RpcQueryError::UninitializedAccount { .. }
                        | near_jsonrpc_primitives::types::query::RpcQueryError::UnknownAccessKey { .. }
                )
            )
        )
}

fn is_unknown_account_rpc_error(
    err: &near_jsonrpc_client::errors::JsonRpcError<
        near_jsonrpc_primitives::types::query::RpcQueryError,
    >,
) -> bool {
    matches!(
        err,
        near_jsonrpc_client::errors::JsonRpcError::ServerError(
            near_jsonrpc_client::errors::JsonRpcServerError::HandlerError(
                near_jsonrpc_primitives::types::query::RpcQueryError::UnknownAccount { .. }
            )
        )
    )
}

pub fn actions_contain_matching_universal_state_init(
    actions: &[near_primitives::transaction::Action],
    signer_id: &near_primitives::types::AccountId,
    public_key: &near_crypto::PublicKey,
) -> bool {
    let handle = near_crypto::PublicKeyHandle::from(public_key);
    actions.iter().any(|action| match action {
        near_primitives::transaction::Action::UniversalStateInit(action) => {
            near_primitives::utils::derive_universal_account_id(&action.state_init) == *signer_id
                && near_primitives::universal_state_init::UniversalStateInit::from_raw_lenient(
                    &action.state_init,
                )
                .is_ok_and(|state_init| state_init.access_keys().contains(&handle))
        }
        _ => false,
    })
}

pub fn find_matching_universal_key_file(
    signer_keychain_folder: &std::path::Path,
    fallback_account_file: &std::path::Path,
    signer_id: &near_primitives::types::AccountId,
) -> Option<std::path::PathBuf> {
    if let Ok(entries) = signer_keychain_folder.read_dir() {
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            if let Ok(bytes) = std::fs::read(&path)
                && let Ok(key_pair) = serde_json::from_slice::<super::AccountKeyPair>(&bytes)
                && crate::common::derive_key_only_universal_account_id(&key_pair.public_key)
                    == *signer_id
            {
                return Some(path);
            }
        }
    }
    if fallback_account_file.is_file() {
        return Some(fallback_account_file.to_path_buf());
    }
    None
}

enum OnlineSignPlan {
    Normal {
        nonce_resolution: super::NonceResolution,
        block_hash: near_primitives::hash::CryptoHash,
        block_height: near_primitives::types::BlockHeight,
        prepend_key_only_state_init: bool,
    },
    DeferredBootstrap {
        bootstrap_transaction: Box<near_primitives::transaction::SignedTransaction>,
    },
}

fn build_key_only_universal_state_init_action(
    public_key: &near_crypto::PublicKey,
) -> near_primitives::transaction::Action {
    near_primitives::transaction::Action::UniversalStateInit(Box::new(
        near_primitives::action::UniversalStateInitAction {
            state_init: crate::common::key_only_universal_state_init(public_key),
            deposit: near_token::NearToken::from_yoctonear(0),
        },
    ))
}

fn resolve_online_sign_plan(
    network_config: &crate::config::NetworkConfig,
    prepopulated: &crate::commands::PrepopulatedTransaction,
    public_key: &near_crypto::PublicKey,
    private_key: &near_crypto::SecretKey,
    nonce_index: Option<near_primitives::types::NonceIndex>,
    sign_as_delegate_action: bool,
) -> color_eyre::eyre::Result<OnlineSignPlan> {
    let json_rpc_client = network_config.json_rpc_client();
    let signer_id = &prepopulated.signer_id;

    match json_rpc_client.blocking_call_view_access_key(
        signer_id,
        public_key,
        near_primitives::types::BlockReference::latest(),
    ) {
        Ok(rpc_query_response) => {
            let (nonce_resolution, block_hash, block_height) = super::resolve_nonce_from_key_view(
                &json_rpc_client,
                signer_id,
                public_key,
                nonce_index,
                &network_config.network_name,
                rpc_query_response,
            )?;
            Ok(OnlineSignPlan::Normal {
                nonce_resolution,
                block_hash,
                block_height,
                prepend_key_only_state_init: false,
            })
        }
        Err(err)
            if crate::common::is_universal_account(signer_id)
                && is_unknown_account_rpc_error(&err)
                && crate::common::derive_key_only_universal_account_id(public_key)
                    == *signer_id =>
        {
            color_eyre::eyre::bail!(
                "Universal account <{signer_id}> does not exist on network <{}> yet (zero balance). Fund <{signer_id}> with NEAR first so `UniversalStateInit` can be attached automatically on the first transaction.",
                network_config.network_name
            );
        }
        Err(err) if is_universal_uninitialized_rpc_error(signer_id, &err) => {
            let account_response = match json_rpc_client.blocking_call_view_account(
                signer_id,
                near_primitives::types::BlockReference::latest(),
            ) {
                Ok(resp) => resp,
                Err(_) => {
                    return Err(err).wrap_err_with(|| {
                        format!(
                            "Cannot sign a transaction due to an error while fetching the most recent nonce value on network <{}>",
                            network_config.network_name
                        )
                    });
                }
            };
            let account_view = account_response.account_view()?;
            let Some(bootstrap_nonce) = account_view.bootstrap_nonce else {
                return Err(err).wrap_err_with(|| {
                    format!(
                        "Cannot sign a transaction due to an error while fetching the most recent nonce value on network <{}>",
                        network_config.network_name
                    )
                });
            };

            if let Some(nonce_index) = nonce_index {
                color_eyre::eyre::bail!(
                    "--nonce-index {nonce_index} cannot be used on uninitialized universal account <{signer_id}>: gas keys cannot bootstrap an uninitialized 0u account."
                );
            }

            let next_nonce = bootstrap_nonce.checked_add(1).ok_or_else(|| {
                color_eyre::eyre::eyre!(
                    "Cannot bootstrap universal account <{signer_id}>: bootstrap_nonce overflow"
                )
            })?;

            let is_self_addressed = prepopulated.signer_id == prepopulated.receiver_id;
            if is_self_addressed
                && !sign_as_delegate_action
                && actions_contain_matching_universal_state_init(
                    &prepopulated.actions,
                    signer_id,
                    public_key,
                )
            {
                return Ok(OnlineSignPlan::Normal {
                    nonce_resolution: super::NonceResolution::Plain { nonce: next_nonce },
                    block_hash: account_response.block_hash,
                    block_height: account_response.block_height,
                    prepend_key_only_state_init: false,
                });
            }

            if crate::common::derive_key_only_universal_account_id(public_key) != *signer_id {
                color_eyre::eyre::bail!(
                    "Universal account <{signer_id}> is funded but not initialized yet, and its ID is not derived solely from this access key. Submit its full `UniversalStateInit` action first."
                );
            }

            if is_self_addressed && !sign_as_delegate_action {
                tracing::info!(
                    parent: &tracing::Span::none(),
                    "Account <{signer_id}> is uninitialized; prepending UniversalStateInit action (nonce {next_nonce})."
                );
                return Ok(OnlineSignPlan::Normal {
                    nonce_resolution: super::NonceResolution::Plain { nonce: next_nonce },
                    block_hash: account_response.block_hash,
                    block_height: account_response.block_height,
                    prepend_key_only_state_init: true,
                });
            }

            let bootstrap_unsigned =
                near_primitives::transaction::Transaction::V0(TransactionV0 {
                    signer_id: signer_id.clone(),
                    public_key: public_key.clone(),
                    nonce: next_nonce,
                    receiver_id: signer_id.clone(),
                    block_hash: account_response.block_hash,
                    actions: vec![build_key_only_universal_state_init_action(public_key)],
                });
            let bootstrap_signature =
                private_key.sign(bootstrap_unsigned.get_hash_and_size().0.as_ref());
            let bootstrap_transaction = near_primitives::transaction::SignedTransaction::new(
                bootstrap_signature,
                bootstrap_unsigned,
            );

            Ok(OnlineSignPlan::DeferredBootstrap {
                bootstrap_transaction: Box::new(bootstrap_transaction),
            })
        }
        Err(err) => Err(err).wrap_err_with(|| {
            format!(
                "Cannot sign a transaction due to an error while fetching the most recent nonce value on network <{}>",
                network_config.network_name
            )
        }),
    }
}

struct SignFinalizeRequest<'a> {
    prepopulated: crate::commands::PrepopulatedTransaction,
    public_key: &'a near_crypto::PublicKey,
    private_key: near_crypto::SecretKey,
    nonce_resolution: super::NonceResolution,
    block_hash: near_primitives::hash::CryptoHash,
    block_height: near_primitives::types::BlockHeight,
    prepend_key_only_state_init: bool,
    sign_as_delegate_action: bool,
    meta_transaction_valid_for: Option<u64>,
    network_config: &'a crate::config::NetworkConfig,
    on_before_signing_callback: &'a crate::commands::OnBeforeSigningCallback,
    on_after_signing_callback: &'a crate::commands::OnAfterSigningCallback,
}

fn finalize_signed_payload(
    request: SignFinalizeRequest<'_>,
) -> color_eyre::eyre::Result<super::SignedTransactionOrSignedDelegateAction> {
    let mut unsigned_transaction = TransactionV0 {
        public_key: request.public_key.clone(),
        block_hash: request.block_hash,
        nonce: request.nonce_resolution.nonce(),
        signer_id: request.prepopulated.signer_id,
        receiver_id: request.prepopulated.receiver_id,
        actions: request.prepopulated.actions,
    };

    (request.on_before_signing_callback)(&mut unsigned_transaction, request.network_config)?;

    if request.prepend_key_only_state_init
        && !matches!(
            unsigned_transaction.actions.first(),
            Some(near_primitives::transaction::Action::UniversalStateInit(_))
        )
    {
        unsigned_transaction.actions.insert(
            0,
            build_key_only_universal_state_init_action(request.public_key),
        );
    }

    let unsigned_transaction =
        super::build_unsigned_transaction(unsigned_transaction, request.nonce_resolution);

    if request.sign_as_delegate_action {
        let max_block_height = request.block_height
            + request
                .meta_transaction_valid_for
                .unwrap_or(super::META_TRANSACTION_VALID_FOR_DEFAULT);
        let signed_delegate_action = super::get_signed_delegate_action(
            unsigned_transaction,
            request.public_key,
            request.private_key,
            max_block_height,
        )?;
        return Ok(signed_delegate_action.into());
    }

    let signature = request
        .private_key
        .sign(unsigned_transaction.get_hash_and_size().0.as_ref());
    let signed_transaction = near_primitives::transaction::SignedTransaction::new(
        signature.clone(),
        unsigned_transaction,
    );

    tracing::info!(
        parent: &tracing::Span::none(),
        "Your transaction was signed successfully.{}",
        crate::common::indent_payload(&format!(
            "\nPublic key: {}\nSignature:  {}\n ",
            crate::common::format_public_key_for_log(request.public_key),
            crate::common::format_signature_for_log(&signature),
        ))
    );

    let mut signed_transaction_or_signed_delegate_action =
        super::SignedTransactionOrSignedDelegateAction::from(signed_transaction);
    (request.on_after_signing_callback)(
        &mut signed_transaction_or_signed_delegate_action,
        request.network_config,
    )?;

    Ok(signed_transaction_or_signed_delegate_action)
}

pub fn sign_transaction_with_software_key(
    previous_context: crate::commands::TransactionContext,
    public_key: near_crypto::PublicKey,
    private_key: near_crypto::SecretKey,
    offline_params: OfflineSignParams,
) -> color_eyre::eyre::Result<super::SubmitContext> {
    let network_config = previous_context.network_config.clone();
    let nonce_index = offline_params
        .nonce_index
        .map(super::nonce_index_from_cli)
        .transpose()?;

    if previous_context.global_context.offline {
        let nonce_resolution = super::resolve_offline_nonce(
            offline_params
                .nonce
                .wrap_err("Nonce is required to sign a transaction in offline mode")?,
            nonce_index,
        );
        let block_hash = offline_params
            .block_hash
            .wrap_err("Block Hash is required to sign a transaction in offline mode")?
            .0;
        let block_height = offline_params
            .block_height
            .wrap_err("Block Height is required to sign a transaction in offline mode")?;

        let signed = finalize_signed_payload(SignFinalizeRequest {
            prepopulated: previous_context.prepopulated_transaction,
            public_key: &public_key,
            private_key,
            nonce_resolution,
            block_hash,
            block_height,
            prepend_key_only_state_init: false,
            sign_as_delegate_action: previous_context.sign_as_delegate_action,
            meta_transaction_valid_for: offline_params.meta_transaction_valid_for,
            network_config: &network_config,
            on_before_signing_callback: &previous_context.on_before_signing_callback,
            on_after_signing_callback: &previous_context.on_after_signing_callback,
        })?;

        return Ok(super::SubmitContext {
            network_config: previous_context.network_config,
            global_context: previous_context.global_context,
            signed_transaction_or_signed_delegate_action: signed,
            pending_universal_bootstrap: None,
            on_before_sending_transaction_callback: previous_context
                .on_before_sending_transaction_callback,
            on_after_sending_transaction_callback: previous_context
                .on_after_sending_transaction_callback,
            on_sending_delegate_action_callback: previous_context
                .on_sending_delegate_action_callback,
            suppress_function_return_value: previous_context.suppress_function_return_value,
        });
    }

    match resolve_online_sign_plan(
        &network_config,
        &previous_context.prepopulated_transaction,
        &public_key,
        &private_key,
        nonce_index,
        previous_context.sign_as_delegate_action,
    )? {
        OnlineSignPlan::Normal {
            nonce_resolution,
            block_hash,
            block_height,
            prepend_key_only_state_init,
        } => {
            let signed = finalize_signed_payload(SignFinalizeRequest {
                prepopulated: previous_context.prepopulated_transaction,
                public_key: &public_key,
                private_key,
                nonce_resolution,
                block_hash,
                block_height,
                prepend_key_only_state_init,
                sign_as_delegate_action: previous_context.sign_as_delegate_action,
                meta_transaction_valid_for: offline_params.meta_transaction_valid_for,
                network_config: &network_config,
                on_before_signing_callback: &previous_context.on_before_signing_callback,
                on_after_signing_callback: &previous_context.on_after_signing_callback,
            })?;

            Ok(super::SubmitContext {
                network_config: previous_context.network_config,
                global_context: previous_context.global_context,
                signed_transaction_or_signed_delegate_action: signed,
                pending_universal_bootstrap: None,
                on_before_sending_transaction_callback: previous_context
                    .on_before_sending_transaction_callback,
                on_after_sending_transaction_callback: previous_context
                    .on_after_sending_transaction_callback,
                on_sending_delegate_action_callback: previous_context
                    .on_sending_delegate_action_callback,
                suppress_function_return_value: previous_context.suppress_function_return_value,
            })
        }
        OnlineSignPlan::DeferredBootstrap {
            bootstrap_transaction,
        } => {
            let bootstrap_transaction = *bootstrap_transaction;
            let account_id = previous_context.prepopulated_transaction.signer_id.clone();
            let prepopulated = previous_context.prepopulated_transaction;
            let sign_as_delegate_action = previous_context.sign_as_delegate_action;
            let meta_transaction_valid_for = offline_params.meta_transaction_valid_for;
            let on_before_signing_callback = previous_context.on_before_signing_callback;
            let on_after_signing_callback = previous_context.on_after_signing_callback;

            let sign_after_bootstrap_callback: super::SignAfterBootstrapCallback =
                std::sync::Arc::new(move |net_config| {
                    let (nonce_resolution, block_hash, block_height) = super::resolve_online_nonce(
                        &net_config.json_rpc_client(),
                        &prepopulated.signer_id,
                        &public_key,
                        nonce_index,
                        &net_config.network_name,
                    )?;
                    finalize_signed_payload(SignFinalizeRequest {
                        prepopulated: prepopulated.clone(),
                        public_key: &public_key,
                        private_key: private_key.clone(),
                        nonce_resolution,
                        block_hash,
                        block_height,
                        prepend_key_only_state_init: false,
                        sign_as_delegate_action,
                        meta_transaction_valid_for,
                        network_config: net_config,
                        on_before_signing_callback: &on_before_signing_callback,
                        on_after_signing_callback: &on_after_signing_callback,
                    })
                });

            Ok(super::SubmitContext {
                network_config: previous_context.network_config,
                global_context: previous_context.global_context,
                signed_transaction_or_signed_delegate_action: bootstrap_transaction.clone().into(),
                pending_universal_bootstrap: Some(super::PendingUniversalBootstrap {
                    account_id,
                    bootstrap_transaction,
                    sign_after_bootstrap_callback,
                }),
                on_before_sending_transaction_callback: previous_context
                    .on_before_sending_transaction_callback,
                on_after_sending_transaction_callback: previous_context
                    .on_after_sending_transaction_callback,
                on_sending_delegate_action_callback: previous_context
                    .on_sending_delegate_action_callback,
                suppress_function_return_value: previous_context.suppress_function_return_value,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use near_primitives::transaction::Action;

    #[test]
    fn finalize_signed_payload_preserves_state_init_when_callback_replaces_actions() {
        let secret_key = near_crypto::SecretKey::from_random(near_crypto::KeyType::MLDSA65);
        let public_key = secret_key.public_key();
        let account_id = crate::common::derive_key_only_universal_account_id(&public_key);
        let network_config = crate::config::Config::default()
            .network_connection
            .get("testnet")
            .expect("testnet network config should exist")
            .clone();

        let on_before_signing_callback: crate::commands::OnBeforeSigningCallback =
            std::sync::Arc::new(|unsigned_tx, _| {
                unsigned_tx.actions = vec![Action::Transfer(
                    near_primitives::transaction::TransferAction {
                        deposit: near_token::NearToken::from_yoctonear(1),
                    },
                )];
                Ok(())
            });
        let on_after_signing_callback: crate::commands::OnAfterSigningCallback =
            std::sync::Arc::new(|_, _| Ok(()));

        let signed = finalize_signed_payload(SignFinalizeRequest {
            prepopulated: crate::commands::PrepopulatedTransaction {
                signer_id: account_id.clone(),
                receiver_id: account_id,
                actions: vec![],
            },
            public_key: &public_key,
            private_key: secret_key,
            nonce_resolution: super::super::NonceResolution::Plain { nonce: 101 },
            block_hash: near_primitives::hash::CryptoHash::default(),
            block_height: 100,
            prepend_key_only_state_init: true,
            sign_as_delegate_action: false,
            meta_transaction_valid_for: None,
            network_config: &network_config,
            on_before_signing_callback: &on_before_signing_callback,
            on_after_signing_callback: &on_after_signing_callback,
        })
        .expect("finalize_signed_payload should succeed");

        let super::super::SignedTransactionOrSignedDelegateAction::SignedTransaction(tx) = signed
        else {
            panic!("expected SignedTransaction");
        };
        let actions = tx.transaction.actions();
        assert_eq!(actions.len(), 2);
        assert!(matches!(actions[0], Action::UniversalStateInit(_)));
        assert!(matches!(actions[1], Action::Transfer(_)));
    }
}
