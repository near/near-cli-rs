use serde::Deserialize;
use strum::{EnumDiscriminants, EnumIter, EnumMessage};

pub mod display;
pub mod save_to_file;
pub mod send;
pub mod sign_later;
pub mod sign_with_access_key_file;
pub mod sign_with_keychain;
#[cfg(feature = "ledger")]
pub mod sign_with_ledger;
pub mod sign_with_legacy_keychain;
pub mod sign_with_mpc;
pub mod sign_with_private_key;
pub mod sign_with_seed_phrase;
pub mod submit_dao_proposal;
pub mod universal_bootstrap;

pub const META_TRANSACTION_VALID_FOR_DEFAULT: u64 = 1000;

#[derive(Debug, EnumDiscriminants, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(context = crate::commands::TransactionContext)]
#[strum_discriminants(derive(EnumMessage, EnumIter))]
/// Select a tool for signing the transaction:
pub enum SignWith {
    #[strum_discriminants(strum(
        message = "sign-with-keychain               - Sign the transaction with a key saved in the secure keychain"
    ))]
    /// Sign the transaction with a key saved in keychain
    SignWithKeychain(self::sign_with_keychain::SignKeychain),
    #[strum_discriminants(strum(
        message = "sign-with-legacy-keychain        - Sign the transaction with a key saved in legacy keychain (compatible with the old near CLI)"
    ))]
    /// Sign the transaction with a key saved in legacy keychain (compatible with the old near CLI)
    SignWithLegacyKeychain(self::sign_with_legacy_keychain::SignLegacyKeychain),
    #[cfg(feature = "ledger")]
    #[strum_discriminants(strum(
        message = "sign-with-ledger                 - Sign the transaction with Ledger Nano device"
    ))]
    /// Sign the transaction with Ledger Nano device
    SignWithLedger(self::sign_with_ledger::SignLedger),
    #[strum_discriminants(strum(
        message = "sign-with-plaintext-private-key  - Sign the transaction with a plaintext private key"
    ))]
    /// Sign the transaction with a plaintext private key
    SignWithPlaintextPrivateKey(self::sign_with_private_key::SignPrivateKey),
    #[strum_discriminants(strum(
        message = "sign-with-access-key-file        - Sign the transaction using the account access key file (access-key-file.json)"
    ))]
    /// Sign the transaction using the account access key file (access-key-file.json)
    SignWithAccessKeyFile(self::sign_with_access_key_file::SignAccessKeyFile),
    #[strum_discriminants(strum(
        message = "sign-with-seed-phrase            - Sign the transaction using the seed phrase"
    ))]
    /// Sign the transaction using the seed phrase
    SignWithSeedPhrase(self::sign_with_seed_phrase::SignSeedPhrase),
    #[strum_discriminants(strum(
        message = "sign-with-mpc                    - Sign and send the transaction with MPC"
    ))]
    /// Sign and send the transaction with MPC
    SignWithMpc(crate::transaction_signature_options::sign_with_mpc::SignMpc),
    #[strum_discriminants(strum(
        message = "sign-later                       - Prepare an unsigned transaction to sign it later"
    ))]
    /// Prepare unsigned transaction to sign it later
    SignLater(self::sign_later::SignLater),
    #[strum_discriminants(strum(
        message = "submit-as-dao-proposal           - Convert current transaction to DAO proposal"
    ))]
    /// Prepare transaction as dao proposal
    SubmitAsDaoProposal(self::submit_dao_proposal::DaoProposal),
}

#[derive(Debug, EnumDiscriminants, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(context = SubmitContext)]
#[strum_discriminants(derive(EnumMessage, EnumIter))]
/// How would you like to proceed?
pub enum Submit {
    #[strum_discriminants(strum(
        message = "send             - Send the transaction to the network"
    ))]
    /// Send the transaction to the network
    Send(self::send::Send),
    #[strum_discriminants(strum(
        message = "save-to-file     - Save the signed transaction to file (if you want to send it later)"
    ))]
    /// Save the signed transaction to file (if you want to send it later)
    SaveToFile(self::save_to_file::SaveToFile),
    #[strum_discriminants(strum(
        message = "display          - Print the signed transaction to terminal (if you want to send it later)"
    ))]
    /// Print the signed transaction to terminal (if you want to send it later)
    Display(self::display::Display),
}

#[derive(Debug, Deserialize)]
pub struct AccountKeyPair {
    pub public_key: near_crypto::PublicKey,
    pub private_key: near_crypto::SecretKey,
}

pub type OnBeforeSendingTransactionCallback = std::sync::Arc<
    dyn Fn(
        &SignedTransactionOrSignedDelegateAction,
        &crate::config::NetworkConfig,
    ) -> color_eyre::eyre::Result<String>,
>;

pub type OnAfterSendingTransactionCallback = std::sync::Arc<
    dyn Fn(
        &near_primitives::views::FinalExecutionOutcomeView,
        &crate::config::NetworkConfig,
    ) -> crate::CliResult,
>;

pub type OnSendingDelegateActionCallback = std::sync::Arc<
    dyn Fn(
        near_primitives::action::delegate::SignedDelegateAction,
        &crate::config::NetworkConfig,
    ) -> crate::CliResult,
>;

pub type SignAfterBootstrapCallback = std::sync::Arc<
    dyn Fn(
        &crate::config::NetworkConfig,
    ) -> color_eyre::eyre::Result<SignedTransactionOrSignedDelegateAction>,
>;

#[derive(Clone)]
pub struct PendingUniversalBootstrap {
    pub account_id: near_primitives::types::AccountId,
    pub bootstrap_transaction: near_primitives::transaction::SignedTransaction,
    pub sign_after_bootstrap_callback: SignAfterBootstrapCallback,
}

#[derive(Clone)]
pub struct SubmitContext {
    pub network_config: crate::config::NetworkConfig,
    pub global_context: crate::GlobalContext,
    pub signed_transaction_or_signed_delegate_action: SignedTransactionOrSignedDelegateAction,
    pub pending_universal_bootstrap: Option<PendingUniversalBootstrap>,
    pub on_before_sending_transaction_callback: OnBeforeSendingTransactionCallback,
    pub on_after_sending_transaction_callback: OnAfterSendingTransactionCallback,
    pub on_sending_delegate_action_callback: Option<OnSendingDelegateActionCallback>,
    pub suppress_function_return_value: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum SignedTransactionOrSignedDelegateAction {
    SignedTransaction(near_primitives::transaction::SignedTransaction),
    SignedDelegateAction(near_primitives::action::delegate::SignedDelegateAction),
}

impl From<near_primitives::transaction::SignedTransaction>
    for SignedTransactionOrSignedDelegateAction
{
    fn from(signed_transaction: near_primitives::transaction::SignedTransaction) -> Self {
        Self::SignedTransaction(signed_transaction)
    }
}

impl From<near_primitives::action::delegate::SignedDelegateAction>
    for SignedTransactionOrSignedDelegateAction
{
    fn from(
        signed_delegate_action: near_primitives::action::delegate::SignedDelegateAction,
    ) -> Self {
        Self::SignedDelegateAction(signed_delegate_action)
    }
}

/// A gas key cannot be used to sign a meta-transaction: a
/// `DelegateAction` only carries a plain `nonce`, so delegating a gas-key
/// transaction would drop its `nonce_index` and the runtime would reject the
/// result (`DelegateActionRequiresNonGasKey`). Reject the combination up front
/// with a clear error. Called from every delegate-action path (the shared
/// [`get_signed_delegate_action`] and the two Ledger manual branches).
pub fn ensure_gas_key_not_delegated(
    unsigned_transaction: &near_primitives::transaction::Transaction,
) -> color_eyre::eyre::Result<()> {
    if unsigned_transaction.nonce().nonce_index().is_some() {
        color_eyre::eyre::bail!(
            "Signing with a gas key is not supported for meta-transactions (--sign-as-delegate-action): a DelegateAction cannot carry the gas key's nonce index. Re-run without --sign-as-delegate-action, or sign with an ordinary access key."
        );
    }
    Ok(())
}

pub fn delegate_action_from_transaction(
    unsigned_transaction: near_primitives::transaction::Transaction,
    max_block_height: u64,
) -> color_eyre::eyre::Result<near_primitives::action::delegate::DelegateAction> {
    ensure_gas_key_not_delegated(&unsigned_transaction)?;

    let mut delegate_action = near_primitives::action::delegate::DelegateAction {
        sender_id: unsigned_transaction.signer_id().clone(),
        receiver_id: unsigned_transaction.receiver_id().clone(),
        actions: vec![],
        nonce: unsigned_transaction.nonce().nonce(),
        max_block_height,
        public_key: unsigned_transaction.public_key().clone(),
    };

    delegate_action.actions = unsigned_transaction
        .take_actions()
        .into_iter()
        .map(near_primitives::action::delegate::NonDelegateAction::try_from)
        .collect::<Result<_, _>>()
        .expect("Internal error: can not convert the action to non delegate action (delegate action can not be delegated again).");

    Ok(delegate_action)
}

pub fn get_signed_delegate_action(
    unsigned_transaction: near_primitives::transaction::Transaction,
    public_key: &near_crypto::PublicKey,
    private_key: near_crypto::SecretKey,
    max_block_height: u64,
) -> color_eyre::eyre::Result<near_primitives::action::delegate::SignedDelegateAction> {
    use near_primitives::signable_message::{SignableMessage, SignableMessageType};

    let delegate_action = delegate_action_from_transaction(unsigned_transaction, max_block_height)?;

    // create a new signature here signing the delegate action + discriminant
    let signable = SignableMessage::new(&delegate_action, SignableMessageType::DelegateAction);
    let signer = near_crypto::InMemorySigner::from_secret_key(
        delegate_action.sender_id.clone(),
        private_key,
    );
    let signature = signable.sign(&signer);

    tracing::info!(
        parent: &tracing::Span::none(),
        "Your delegating action was signed successfully.{}",
        crate::common::indent_payload(&format!(
            "\nNote that the signed transaction is valid until block {max_block_height}. You can change the validity of a transaction by setting a flag in the command: --meta-transaction-valid-for 2000\nPublic key: {public_key}\nSignature:  {signature}\n"
        ))
    );

    Ok(near_primitives::action::delegate::SignedDelegateAction {
        delegate_action,
        signature,
    })
}

/// The nonce (and, for gas keys, the nonce index) to use for the next transaction.
///
/// Determined once by [`resolve_online_nonce`] / [`resolve_offline_nonce`] and then
/// consumed by [`build_unsigned_transaction`] to pick the transaction version.
#[derive(Debug, Clone, Copy)]
pub enum NonceResolution {
    /// Ordinary access key: a plain nonce, builds a (V0) transaction.
    Plain {
        nonce: near_primitives::types::Nonce,
    },
    /// Gas key: a nonce at a specific parallel-nonce index, builds a V1 transaction.
    GasKey {
        nonce: near_primitives::types::Nonce,
        nonce_index: near_primitives::types::NonceIndex,
    },
}

impl NonceResolution {
    /// The nonce value, used to populate the intermediate `TransactionV0.nonce` field
    /// (which is preserved as-is for the plain path and superseded for the gas-key path).
    pub fn nonce(&self) -> near_primitives::types::Nonce {
        match self {
            NonceResolution::Plain { nonce } | NonceResolution::GasKey { nonce, .. } => *nonce,
        }
    }
}

/// `interactive-clap` only implements `ToCli` for `u64`/`u128`, not `u16`, so the
/// `--nonce-index` CLI field is collected as `u64` and narrowed here, bounded by the
/// protocol limit `AccessKeyPermission::MAX_NONCES_FOR_GAS_KEY`.
pub fn nonce_index_from_cli(
    nonce_index: u64,
) -> color_eyre::eyre::Result<near_primitives::types::NonceIndex> {
    let max = near_primitives::account::AccessKeyPermission::MAX_NONCES_FOR_GAS_KEY;
    if nonce_index >= u64::from(max) {
        color_eyre::eyre::bail!(
            "--nonce-index must be less than {max}, the maximum number of parallel nonces a gas key can have, got {nonce_index}"
        );
    }
    Ok(nonce_index as near_primitives::types::NonceIndex)
}

/// Returns `true` if the access key permission is a gas key.
pub(crate) fn is_gas_key_permission(
    permission: &near_primitives::views::AccessKeyPermissionView,
) -> bool {
    matches!(
        permission,
        near_primitives::views::AccessKeyPermissionView::GasKeyFullAccess { .. }
            | near_primitives::views::AccessKeyPermissionView::GasKeyFunctionCall { .. }
    )
}

/// Returns the on-chain keys that can sign: gas keys if `nonce_index` is given, full-access
/// keys otherwise. Gas keys that have the requested nonce come first, then gas keys with a
/// balance, then gas keys with full access, then post-quantum keys; the order is otherwise
/// unchanged.
pub(crate) fn signing_key_candidates(
    access_keys: Vec<near_primitives::views::AccessKeyInfoView>,
    nonce_index: Option<u64>,
) -> Vec<near_crypto::PublicKeyHandle> {
    use near_primitives::views::AccessKeyPermissionView;

    let mut candidates = access_keys
        .into_iter()
        .filter_map(|key| {
            let has_nonce = match (nonce_index, &key.access_key.permission) {
                (None, AccessKeyPermissionView::FullAccess) => true,
                (
                    Some(nonce_index),
                    AccessKeyPermissionView::GasKeyFullAccess { num_nonces, .. }
                    | AccessKeyPermissionView::GasKeyFunctionCall { num_nonces, .. },
                ) => nonce_index < u64::from(*num_nonces),
                _ => return None,
            };
            // A gas key pays for gas from its own balance, so an empty one cannot sign.
            let is_empty = matches!(
                key.access_key.permission,
                AccessKeyPermissionView::GasKeyFullAccess { balance, .. }
                | AccessKeyPermissionView::GasKeyFunctionCall { balance, .. }
                    if balance.is_zero()
            );
            // A function-call key may not be allowed to sign this transaction.
            let is_function_call = matches!(
                key.access_key.permission,
                AccessKeyPermissionView::GasKeyFunctionCall { .. }
            );
            Some((has_nonce, is_empty, is_function_call, key.public_key))
        })
        .collect::<Vec<_>>();
    // Keys without the requested nonce or without a balance stay in the list, so that signing
    // with one of them still reports the reason.
    candidates.sort_by_key(|(has_nonce, is_empty, is_function_call, public_key)| {
        (
            !has_nonce,
            *is_empty,
            *is_function_call,
            !public_key.key_type().is_post_quantum(),
        )
    });
    candidates
        .into_iter()
        .map(|(_, _, _, public_key)| public_key)
        .collect()
}

/// Online path: query the access key for `signer_id`/`public_key` and resolve the next
/// nonce, the recent block hash and block height.
///
/// For an ordinary access key this is `access_key.nonce + 1` (unchanged behavior). For a
/// gas key it queries `view_gas_key_nonces` and uses `nonces[nonce_index] + 1`; when no
/// `--nonce-index` was given, index 0 is used.
pub fn resolve_online_nonce(
    json_rpc_client: &near_jsonrpc_client::JsonRpcClient,
    signer_id: &near_primitives::types::AccountId,
    public_key: &near_crypto::PublicKey,
    nonce_index: Option<near_primitives::types::NonceIndex>,
    network_name: &str,
) -> color_eyre::eyre::Result<(
    NonceResolution,
    near_primitives::hash::CryptoHash,
    near_primitives::types::BlockHeight,
)> {
    use crate::common::JsonRpcClientExt;
    use color_eyre::eyre::WrapErr;

    let rpc_query_response = json_rpc_client
        .blocking_call_view_access_key(
            signer_id,
            public_key,
            near_primitives::types::BlockReference::latest(),
        )
        .wrap_err_with(|| {
            format!("Cannot sign a transaction due to an error while fetching the most recent nonce value on network <{network_name}>")
        })?;
    resolve_nonce_from_key_view(
        json_rpc_client,
        signer_id,
        public_key,
        nonce_index,
        network_name,
        rpc_query_response,
    )
}

pub(crate) fn resolve_nonce_from_key_view(
    json_rpc_client: &near_jsonrpc_client::JsonRpcClient,
    signer_id: &near_primitives::types::AccountId,
    public_key: &near_crypto::PublicKey,
    nonce_index: Option<near_primitives::types::NonceIndex>,
    network_name: &str,
    rpc_query_response: near_jsonrpc_primitives::types::query::RpcQueryResponse,
) -> color_eyre::eyre::Result<(
    NonceResolution,
    near_primitives::hash::CryptoHash,
    near_primitives::types::BlockHeight,
)> {
    use crate::common::JsonRpcClientExt;
    use crate::common::RpcQueryResponseExt;
    use color_eyre::eyre::WrapErr;

    let access_key = rpc_query_response
        .access_key_view()
        .wrap_err("Error current_nonce")?;
    let block_hash = rpc_query_response.block_hash;
    let block_height = rpc_query_response.block_height;

    let resolution = if is_gas_key_permission(&access_key.permission) {
        let nonce_index = nonce_index.unwrap_or(0);
        let gas_key_nonces = json_rpc_client
            .blocking_call_view_gas_key_nonces(
                signer_id,
                public_key,
                near_primitives::types::BlockReference::latest(),
            )
            .wrap_err_with(|| {
                format!("Cannot sign a transaction due to an error while fetching gas key nonces on network <{network_name}>")
            })?
            .gas_key_nonces_view()?;
        let current = *gas_key_nonces
            .nonces
            .get(usize::from(nonce_index))
            .ok_or_else(|| {
                color_eyre::eyre::eyre!(
                    "Gas key has {} parallel nonce(s); --nonce-index {} is out of range",
                    gas_key_nonces.nonces.len(),
                    nonce_index
                )
            })?;
        NonceResolution::GasKey {
            nonce: current + 1,
            nonce_index,
        }
    } else {
        if let Some(nonce_index) = nonce_index {
            // Refuse rather than silently sign with a plain nonce: the user asked
            // for a specific gas-key parallel nonce, but this key isn't a gas key.
            color_eyre::eyre::bail!(
                "--nonce-index {nonce_index} was provided, but access key {public_key} on {signer_id} is not a gas key. Only gas keys have parallel nonces; omit --nonce-index to sign with an ordinary access key."
            );
        }
        NonceResolution::Plain {
            nonce: access_key.nonce + 1,
        }
    };

    Ok((resolution, block_hash, block_height))
}

/// Offline path: build the nonce resolution from a user-provided nonce and optional
/// `--nonce-index` (a gas-key nonce when an index is given, otherwise a plain nonce).
pub fn resolve_offline_nonce(
    nonce: near_primitives::types::Nonce,
    nonce_index: Option<near_primitives::types::NonceIndex>,
) -> NonceResolution {
    match nonce_index {
        Some(nonce_index) => NonceResolution::GasKey { nonce, nonce_index },
        None => NonceResolution::Plain { nonce },
    }
}

/// Wrap a (post-`on_before_signing_callback`) [`TransactionV0`] into the right transaction
/// version: V0 for an ordinary nonce, V1 with `TransactionNonce::GasKeyNonce` for a gas key.
///
/// All gas-key / versioning logic lives here so the signer modules stay version-agnostic.
pub fn build_unsigned_transaction(
    tx: near_primitives::transaction::TransactionV0,
    resolution: NonceResolution,
) -> near_primitives::transaction::Transaction {
    match resolution {
        NonceResolution::Plain { .. } => near_primitives::transaction::Transaction::V0(tx),
        NonceResolution::GasKey { nonce, nonce_index } => {
            near_primitives::transaction::Transaction::V1(
                near_primitives::transaction::TransactionV1 {
                    signer_id: tx.signer_id,
                    public_key: tx.public_key,
                    nonce: near_primitives::transaction::TransactionNonce::GasKeyNonce {
                        nonce,
                        nonce_index,
                    },
                    receiver_id: tx.receiver_id,
                    block_hash: tx.block_hash,
                    actions: tx.actions,
                    nonce_mode: near_primitives::transaction::NonceMode::default(),
                },
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_tx_v0() -> near_primitives::transaction::TransactionV0 {
        near_primitives::transaction::TransactionV0 {
            signer_id: "alice.near".parse().unwrap(),
            public_key: near_crypto::SecretKey::from_random(near_crypto::KeyType::ED25519)
                .public_key(),
            nonce: 1,
            receiver_id: "bob.near".parse().unwrap(),
            block_hash: near_primitives::hash::CryptoHash::default(),
            actions: vec![],
        }
    }

    #[test]
    fn signing_key_candidates_put_post_quantum_keys_first() {
        use near_crypto::{KeyType, PublicKeyHandle, SecretKey};
        use near_primitives::views::{AccessKeyInfoView, AccessKeyPermissionView, AccessKeyView};

        let full_access = AccessKeyPermissionView::FullAccess;
        let gas_key = |num_nonces, balance| AccessKeyPermissionView::GasKeyFullAccess {
            balance: near_token::NearToken::from_near(balance),
            num_nonces,
        };
        let function_call_gas_key = |num_nonces| AccessKeyPermissionView::GasKeyFunctionCall {
            balance: near_token::NearToken::from_near(1),
            num_nonces,
            allowance: None,
            receiver_id: "receiver.testnet".to_owned(),
            method_names: vec![],
        };
        let access_keys: Vec<_> = [
            (KeyType::ED25519, full_access.clone()),
            (KeyType::ED25519, gas_key(4, 1)),
            (KeyType::SECP256K1, full_access.clone()),
            (KeyType::MLDSA65, full_access),
            (KeyType::MLDSA65, gas_key(1, 1)),
            (KeyType::MLDSA65, function_call_gas_key(4)),
            (KeyType::MLDSA65, gas_key(4, 0)),
        ]
        .into_iter()
        .map(|(key_type, permission)| AccessKeyInfoView {
            public_key: PublicKeyHandle::from(&SecretKey::from_random(key_type).public_key()),
            access_key: AccessKeyView {
                nonce: 0,
                permission,
            },
        })
        .collect();
        let expected = |indexes: &[usize]| -> Vec<PublicKeyHandle> {
            indexes
                .iter()
                .map(|&index| access_keys[index].public_key.clone())
                .collect()
        };

        assert_eq!(
            signing_key_candidates(access_keys.clone(), None),
            expected(&[3, 0, 2])
        );
        assert_eq!(
            signing_key_candidates(access_keys.clone(), Some(0)),
            expected(&[4, 1, 5, 6])
        );
        // The full-access ML-DSA-65 gas key has a single nonce.
        assert_eq!(
            signing_key_candidates(access_keys.clone(), Some(2)),
            expected(&[1, 5, 6, 4])
        );
    }

    #[test]
    fn nonce_index_from_cli_bounds() {
        let max = u64::from(near_primitives::account::AccessKeyPermission::MAX_NONCES_FOR_GAS_KEY);
        // The largest valid index is `max - 1`; `max` and above are rejected.
        assert!(nonce_index_from_cli(max - 1).is_ok());
        assert!(nonce_index_from_cli(max).is_err());
    }

    #[test]
    fn plain_transactions_may_be_delegated() {
        let tx = build_unsigned_transaction(sample_tx_v0(), NonceResolution::Plain { nonce: 1 });
        assert!(ensure_gas_key_not_delegated(&tx).is_ok());
    }

    #[test]
    fn gas_key_transactions_cannot_be_delegated() {
        // A gas-key nonce carries a nonce_index that a v1 DelegateAction can't
        // encode, so meta-transactions must be refused up front.
        let tx = build_unsigned_transaction(
            sample_tx_v0(),
            NonceResolution::GasKey {
                nonce: 1,
                nonce_index: 0,
            },
        );
        assert!(ensure_gas_key_not_delegated(&tx).is_err());
    }
}
