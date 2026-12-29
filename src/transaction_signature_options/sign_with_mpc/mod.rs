use color_eyre::{eyre::Context, owo_colors::OwoColorize};
use inquire::CustomType;
use near_primitives::{
    action::delegate::DelegateAction,
    transaction::{Transaction, TransactionV0},
};
use strum::{EnumDiscriminants, EnumIter, EnumMessage};

use crate::common::{JsonRpcClientExt, RpcQueryResponseExt};

pub mod mpc_sign_request;
pub mod mpc_sign_result;
mod mpc_sign_with;

#[derive(Clone)]
enum MpcPayload {
    Transaction(Transaction),
    DelegateAction(DelegateAction),
}

impl MpcPayload {
    fn hash(&self) -> near_primitives::hash::CryptoHash {
        match self {
            Self::Transaction(transaction) => transaction.get_hash_and_size().0,
            Self::DelegateAction(delegate_action) => delegate_action.get_nep461_hash(),
        }
    }

    fn public_key(&self) -> &near_crypto::PublicKey {
        match self {
            Self::Transaction(transaction) => transaction.public_key(),
            Self::DelegateAction(delegate_action) => &delegate_action.public_key,
        }
    }

    fn signer_id(&self) -> &near_primitives::types::AccountId {
        match self {
            Self::Transaction(transaction) => transaction.signer_id(),
            Self::DelegateAction(delegate_action) => &delegate_action.sender_id,
        }
    }

    fn receiver_id(&self) -> &near_primitives::types::AccountId {
        match self {
            Self::Transaction(transaction) => transaction.receiver_id(),
            Self::DelegateAction(delegate_action) => &delegate_action.receiver_id,
        }
    }

    fn kind(&self) -> &'static str {
        match self {
            Self::Transaction(_) => "transaction",
            Self::DelegateAction(_) => "delegate action",
        }
    }

    fn into_signed(
        self,
        signature: near_crypto::Signature,
    ) -> crate::transaction_signature_options::SignedTransactionOrSignedDelegateAction {
        match self {
            Self::Transaction(transaction) => {
                near_primitives::transaction::SignedTransaction::new(signature, transaction).into()
            }
            Self::DelegateAction(delegate_action) => {
                near_primitives::action::delegate::SignedDelegateAction {
                    delegate_action,
                    signature,
                }
                .into()
            }
        }
    }
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = crate::commands::TransactionContext)]
#[interactive_clap(output_context = SignMpcContext)]
pub struct SignMpc {
    #[interactive_clap(skip_default_input_arg)]
    /// What is the Admin account address?
    admin_account_id: crate::types::account_id::AccountId,

    #[interactive_clap(long)]
    #[interactive_clap(skip_interactive_input)]
    meta_transaction_valid_for: Option<u64>,

    #[interactive_clap(subcommand)]
    /// What is key type for deriving key?
    mpc_key_type: MpcKeyType,
}

#[derive(Clone)]
pub struct SignMpcContext {
    admin_account_id: near_primitives::types::AccountId,
    meta_transaction_valid_for: Option<u64>,
    tx_context: crate::commands::TransactionContext,
}

impl SignMpcContext {
    pub fn from_previous_context(
        previous_context: crate::commands::TransactionContext,
        scope: &<SignMpc as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        if previous_context.global_context.offline {
            eprintln!("\nInternet connection is required to sign with MPC!");
            return Err(color_eyre::eyre::eyre!(
                "Internet connection is required to sign with MPC!"
            ));
        }

        if let Err(err) = previous_context
            .network_config
            .get_mpc_contract_account_id()
        {
            eprintln!(
                "\nCouldn't retrieve MPC contract account id from network config:\n    {err}"
            );
            return Err(color_eyre::eyre::eyre!(
                "Couldn't retrieve MPC contract account id from network config!"
            ));
        }

        Ok(SignMpcContext {
            admin_account_id: scope.admin_account_id.clone().into(),
            meta_transaction_valid_for: scope.meta_transaction_valid_for,
            tx_context: previous_context,
        })
    }
}

impl SignMpc {
    pub fn input_admin_account_id(
        context: &crate::commands::TransactionContext,
    ) -> color_eyre::eyre::Result<Option<crate::types::account_id::AccountId>> {
        crate::common::input_signer_account_id_from_used_account_list(
            &context.global_context.config.credentials_home_dir,
            "What is the Admin AccountId?",
        )
    }
}

#[derive(Debug, Clone, EnumDiscriminants, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = SignMpcContext)]
#[strum_discriminants(derive(EnumMessage, EnumIter))]
/// What is the MPC key type for derivation (if unsure choose Secp256K1)?
pub enum MpcKeyType {
    #[strum_discriminants(strum(message = "secp256k1 - use Secp256K1 key derivation"))]
    /// Use Secp256K1 key
    Secp256k1(MpcKeyTypeSecp),
    #[strum_discriminants(strum(message = "ed25519   - use Ed25519 key for derivation"))]
    /// Use Ed25519 key
    Ed25519(MpcKeyTypeEd),
}

#[derive(Clone)]
pub struct MpcKeyTypeContext {
    admin_account_id: near_primitives::types::AccountId,
    key_type: near_crypto::KeyType,
    meta_transaction_valid_for: Option<u64>,
    tx_context: crate::commands::TransactionContext,
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = SignMpcContext)]
#[interactive_clap(output_context = MpcKeyTypeSecpContext)]
pub struct MpcKeyTypeSecp {
    #[interactive_clap(named_arg)]
    /// What is the derivation path?
    derivation_path: MpcDeriveKey,
}

#[derive(Clone)]
pub struct MpcKeyTypeSecpContext(MpcKeyTypeContext);

impl MpcKeyTypeSecpContext {
    fn from_previous_context(
        previous_context: SignMpcContext,
        _scope: &<MpcKeyTypeSecp as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        Ok(Self(MpcKeyTypeContext {
            admin_account_id: previous_context.admin_account_id,
            key_type: near_crypto::KeyType::SECP256K1,
            meta_transaction_valid_for: previous_context.meta_transaction_valid_for,
            tx_context: previous_context.tx_context,
        }))
    }
}

impl From<MpcKeyTypeSecpContext> for MpcKeyTypeContext {
    fn from(item: MpcKeyTypeSecpContext) -> Self {
        item.0
    }
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = SignMpcContext)]
#[interactive_clap(output_context = MpcKeyTypeEdContext)]
pub struct MpcKeyTypeEd {
    #[interactive_clap(named_arg)]
    /// What is the derivation path?
    derivation_path: MpcDeriveKey,
}

#[derive(Clone)]
pub struct MpcKeyTypeEdContext(MpcKeyTypeContext);

impl MpcKeyTypeEdContext {
    fn from_previous_context(
        previous_context: SignMpcContext,
        _scope: &<MpcKeyTypeEd as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        Ok(Self(MpcKeyTypeContext {
            admin_account_id: previous_context.admin_account_id,
            key_type: near_crypto::KeyType::ED25519,
            meta_transaction_valid_for: previous_context.meta_transaction_valid_for,
            tx_context: previous_context.tx_context,
        }))
    }
}

impl From<MpcKeyTypeEdContext> for MpcKeyTypeContext {
    fn from(item: MpcKeyTypeEdContext) -> Self {
        item.0
    }
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = MpcKeyTypeContext)]
#[interactive_clap(output_context = MpcDeriveKeyContext)]
pub struct MpcDeriveKey {
    #[interactive_clap(skip_default_input_arg, always_quote)]
    /// What is the derivation path?
    derivation_path: String,
    #[interactive_clap(named_arg)]
    /// Prepaid Gas for calling MPC contract
    prepaid_gas: PrepaidGas,
}

#[derive(Clone)]
pub struct MpcDeriveKeyContext {
    admin_account_id: near_primitives::types::AccountId,
    derived_public_key: near_crypto::PublicKey,
    derivation_path: String,
    nonce: near_primitives::types::Nonce,
    block_hash: near_primitives::hash::CryptoHash,
    block_height: u64,
    meta_transaction_valid_for: Option<u64>,
    tx_context: crate::commands::TransactionContext,
}

impl MpcDeriveKeyContext {
    pub fn from_previous_context(
        previous_context: MpcKeyTypeContext,
        scope: &<MpcDeriveKey as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        let network_config = previous_context.tx_context.network_config.clone();
        let controllable_account = previous_context
            .tx_context
            .prepopulated_transaction
            .signer_id
            .clone();

        let derived_public_key = derive_public_key(
            &network_config.get_mpc_contract_account_id()?,
            &previous_context.admin_account_id,
            &scope.derivation_path,
            &previous_context.key_type,
            &network_config,
        )?;

        let json_rpc_response = network_config
                .json_rpc_client()
                .blocking_call_view_access_key(
                    &controllable_account,
                    &derived_public_key.clone(),
                    near_primitives::types::BlockReference::latest(),
                )
                .inspect_err(|err| {
                    if let near_jsonrpc_client::errors::JsonRpcError::ServerError(
                        near_jsonrpc_client::errors::JsonRpcServerError::HandlerError(
                            near_jsonrpc_primitives::types::query::RpcQueryError::UnknownAccessKey { .. },
                        ),
                    ) = &**err {
                        tracing::error!(
                            "Couldn't find a key on rpc. You can add it to controllable account using following command:"
                        );
                        eprintln!("{}",
                            format!(
                                "    {} account add-key {} grant-full-access use-manually-provided-public-key {}",
                                crate::common::get_near_exec_path(),
                                controllable_account,
                                derived_public_key
                            ).yellow()
                        );
                    }
                })
                .wrap_err_with(||
                    format!("Cannot sign MPC transaction for <{}> due to an error while checking if derived key exists on network <{}>", controllable_account, network_config.network_name)
                )?;

        tracing::info!(
            "Derived public key for <{}>:{}",
            controllable_account,
            crate::common::indent_payload(&format!("\n{derived_public_key}\n"))
        );

        Ok(Self {
            admin_account_id: previous_context.admin_account_id,
            derived_public_key,
            derivation_path: scope.derivation_path.clone(),
            nonce: json_rpc_response
                .access_key_view()
                .wrap_err("Error current_nonce")?
                .nonce
                + 1,
            block_hash: json_rpc_response.block_hash,
            block_height: json_rpc_response.block_height,
            meta_transaction_valid_for: previous_context.meta_transaction_valid_for,
            tx_context: previous_context.tx_context,
        })
    }
}

impl MpcDeriveKey {
    pub fn input_derivation_path(
        context: &MpcKeyTypeContext,
    ) -> color_eyre::eyre::Result<Option<String>> {
        let derivation_path = inquire::Text::new("What is the derivation path?")
            .with_initial_value(&format!(
                "{}-{}",
                context.admin_account_id, context.tx_context.prepopulated_transaction.signer_id
            ))
            .prompt()?;
        Ok(Some(derivation_path))
    }
}

#[tracing::instrument(name = "Retrieving derived public key from MPC contract ...", skip_all)]
pub fn derive_public_key(
    mpc_contract_address: &near_primitives::types::AccountId,
    admin_account_id: &near_primitives::types::AccountId,
    derivation_path: &str,
    key_type: &near_crypto::KeyType,
    network_config: &crate::config::NetworkConfig,
) -> color_eyre::eyre::Result<near_crypto::PublicKey> {
    tracing::info!(target: "near_teach_me", "Retrieving derived public key from MPC contract ...");
    let rpc_result = network_config
        .json_rpc_client()
        .blocking_call_view_function(
            mpc_contract_address,
            "derived_public_key",
            serde_json::to_vec(&serde_json::json!({
                "path": derivation_path,
                "predecessor": admin_account_id,
                "domain_id": near_key_type_to_mpc_domain_id(*key_type)
            }))?,
            near_primitives::types::BlockReference::latest(),
        )?;

    let public_key: near_crypto::PublicKey = serde_json::from_slice(&rpc_result.result)?;

    Ok(public_key)
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = MpcDeriveKeyContext)]
#[interactive_clap(output_context = PrepaidGasContext)]
pub struct PrepaidGas {
    #[interactive_clap(skip_default_input_arg)]
    /// What is the gas limit for signing MPC?
    gas: crate::common::NearGas,

    #[interactive_clap(named_arg)]
    /// Deposit for contract call
    attached_deposit: Deposit,
}

#[derive(Clone)]
pub struct PrepaidGasContext {
    admin_account_id: near_primitives::types::AccountId,
    derived_public_key: near_crypto::PublicKey,
    derivation_path: String,
    nonce: near_primitives::types::Nonce,
    block_hash: near_primitives::hash::CryptoHash,
    block_height: u64,
    meta_transaction_valid_for: Option<u64>,
    tx_context: crate::commands::TransactionContext,
    gas: crate::common::NearGas,
}

impl PrepaidGasContext {
    pub fn from_previous_context(
        previous_context: MpcDeriveKeyContext,
        scope: &<PrepaidGas as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        Ok(PrepaidGasContext {
            admin_account_id: previous_context.admin_account_id,
            derived_public_key: previous_context.derived_public_key,
            derivation_path: previous_context.derivation_path,
            nonce: previous_context.nonce,
            block_hash: previous_context.block_hash,
            block_height: previous_context.block_height,
            meta_transaction_valid_for: previous_context.meta_transaction_valid_for,
            tx_context: previous_context.tx_context,
            gas: scope.gas,
        })
    }
}

impl PrepaidGas {
    pub fn input_gas(
        _context: &MpcDeriveKeyContext,
    ) -> color_eyre::eyre::Result<Option<crate::common::NearGas>> {
        Ok(Some(
            CustomType::new(
                "What is the gas limit for signing with MPC (if you're not sure, keep 15 Tgas)?",
            )
            .with_starting_input("15 Tgas")
            .with_parser(&crate::common::parse_near_gas)
            .with_validator(move |gas: &crate::common::NearGas| {
                if gas < &near_gas::NearGas::from_tgas(15) {
                    Ok(inquire::validator::Validation::Invalid(
                        inquire::validator::ErrorMessage::Custom(
                            "Sign call to MPC contract requires minimum of 15 TeraGas".to_string(),
                        ),
                    ))
                } else if gas > &near_gas::NearGas::from_tgas(1000) {
                    Ok(inquire::validator::Validation::Invalid(
                        inquire::validator::ErrorMessage::Custom(
                            "You need to enter a value of no more than 1000 TeraGas".to_string(),
                        ),
                    ))
                } else {
                    Ok(inquire::validator::Validation::Valid)
                }
            })
            .prompt()?,
        ))
    }
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = PrepaidGasContext)]
#[interactive_clap(output_context = DepositContext)]
pub struct Deposit {
    #[interactive_clap(skip_default_input_arg)]
    /// Enter deposit for MPC contract call:
    deposit: crate::types::near_token::NearToken,

    #[interactive_clap(subcommand)]
    transaction_signature_options: mpc_sign_with::MpcSignWith,
}

#[derive(Clone)]
pub struct DepositContext {
    admin_account_id: near_primitives::types::AccountId,
    mpc_contract_address: near_primitives::types::AccountId,
    gas: crate::common::NearGas,
    deposit: crate::types::near_token::NearToken,
    original_payload: MpcPayload,
    mpc_sign_request_serialized: Vec<u8>,
    global_context: crate::GlobalContext,
    network_config: crate::config::NetworkConfig,
    on_before_sending_transaction_callback:
        crate::transaction_signature_options::OnBeforeSendingTransactionCallback,
    on_after_sending_transaction_callback:
        crate::transaction_signature_options::OnAfterSendingTransactionCallback,
    suppress_function_return_value: bool,
    on_sending_delegate_action_callback:
        Option<crate::transaction_signature_options::OnSendingDelegateActionCallback>,
    sign_as_delegate_action: bool,
}

impl DepositContext {
    pub fn from_previous_context(
        previous_context: PrepaidGasContext,
        scope: &<Deposit as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        let controllable_account = previous_context
            .tx_context
            .prepopulated_transaction
            .signer_id;

        let mut payload = TransactionV0 {
            signer_id: controllable_account.clone(),
            receiver_id: previous_context
                .tx_context
                .prepopulated_transaction
                .receiver_id,
            public_key: previous_context.derived_public_key.clone(),
            nonce: previous_context.nonce,
            block_hash: previous_context.block_hash,
            actions: previous_context.tx_context.prepopulated_transaction.actions,
        };

        (previous_context.tx_context.on_before_signing_callback)(
            &mut payload,
            &previous_context.tx_context.network_config,
        )?;

        let transaction = Transaction::V0(payload);
        let original_payload = if previous_context.tx_context.sign_as_delegate_action {
            let max_block_height = previous_context.block_height
                + previous_context
                    .meta_transaction_valid_for
                    .unwrap_or(super::META_TRANSACTION_VALID_FOR_DEFAULT);
            MpcPayload::DelegateAction(super::delegate_action_from_transaction(
                transaction,
                max_block_height,
            )?)
        } else {
            MpcPayload::Transaction(transaction)
        };
        let hashed_payload = original_payload.hash();

        let payload: mpc_sign_request::MpcSignPayload =
            match previous_context.derived_public_key.key_type() {
                near_crypto::KeyType::ED25519 => {
                    mpc_sign_request::MpcSignPayload::Eddsa(hashed_payload.as_ref().to_vec())
                }
                near_crypto::KeyType::SECP256K1 => {
                    mpc_sign_request::MpcSignPayload::Ecdsa(hashed_payload.0)
                }
                near_crypto::KeyType::MLDSA65 => {
                    return Err(color_eyre::eyre::eyre!(
                        "MPC signing does not support post-quantum ML-DSA-65 keys."
                    ));
                }
            };

        let mpc_sign_request = mpc_sign_request::MpcSignRequest {
            request: mpc_sign_request::MpcSignRequestArgs {
                payload,
                path: previous_context.derivation_path,
                domain_id: near_key_type_to_mpc_domain_id(
                    previous_context.derived_public_key.key_type(),
                ),
            },
        };

        let mpc_sign_request_serialized = serde_json::to_vec(&mpc_sign_request)?;

        Ok(Self {
            admin_account_id: previous_context.admin_account_id,
            mpc_contract_address: previous_context
                .tx_context
                .network_config
                .get_mpc_contract_account_id()?,
            gas: previous_context.gas,
            deposit: scope.deposit,
            original_payload,
            mpc_sign_request_serialized,
            global_context: previous_context.tx_context.global_context,
            network_config: previous_context.tx_context.network_config,
            on_before_sending_transaction_callback: previous_context
                .tx_context
                .on_before_sending_transaction_callback,
            on_after_sending_transaction_callback: previous_context
                .tx_context
                .on_after_sending_transaction_callback,
            suppress_function_return_value: previous_context
                .tx_context
                .suppress_function_return_value,
            on_sending_delegate_action_callback: previous_context
                .tx_context
                .on_sending_delegate_action_callback,
            sign_as_delegate_action: previous_context.tx_context.sign_as_delegate_action,
        })
    }
}

impl Deposit {
    pub fn input_deposit(
        _context: &PrepaidGasContext,
    ) -> color_eyre::eyre::Result<Option<crate::types::near_token::NearToken>> {
        Ok(Some(
            CustomType::new(
                "What is the deposit for MPC contract call (if unsure, keep 1 yoctoNEAR)?",
            )
            .with_starting_input("1 yoctoNEAR")
            .with_validator(move |deposit: &crate::types::near_token::NearToken| {
                if deposit < &crate::types::near_token::NearToken::from_yoctonear(1) {
                    Ok(inquire::validator::Validation::Invalid(
                        inquire::validator::ErrorMessage::Custom(
                            "Sign call to MPC contract requires deposit no lower than 1 yoctoNEAR"
                                .to_string(),
                        ),
                    ))
                } else {
                    Ok(inquire::validator::Validation::Valid)
                }
            })
            .prompt()?,
        ))
    }
}

impl From<DepositContext> for crate::commands::TransactionContext {
    fn from(item: DepositContext) -> Self {
        let mpc_sign_transaction = crate::commands::PrepopulatedTransaction {
            signer_id: item.admin_account_id.clone(),
            receiver_id: item.mpc_contract_address.clone(),
            actions: vec![near_primitives::transaction::Action::FunctionCall(
                Box::new(near_primitives::transaction::FunctionCallAction {
                    method_name: "sign".to_string(),
                    args: item.mpc_sign_request_serialized,
                    gas: near_primitives::gas::Gas::from_gas(item.gas.as_gas()),
                    deposit: item.deposit.into(),
                }),
            )],
        };

        tracing::info!(
            "{}{}",
            "Unsigned transaction for signing with MPC contract",
            crate::common::indent_payload(&crate::common::print_unsigned_transaction(
                &mpc_sign_transaction,
            ))
        );

        debug_assert_eq!(
            item.sign_as_delegate_action,
            matches!(&item.original_payload, MpcPayload::DelegateAction(_))
        );
        let original_payload_for_signing = item.original_payload.clone();
        let original_payload_for_after_send = item.original_payload.clone();
        let original_payload_hash_for_after_send = item.original_payload.hash();
        let original_payload_hash_for_before_send = item.original_payload.hash();
        let global_context_for_after_send = item.global_context.clone();
        let original_on_before_sending_transaction_callback =
            item.on_before_sending_transaction_callback.clone();
        let original_on_before_sending_transaction_callback_for_dao =
            original_on_before_sending_transaction_callback.clone();
        let original_on_after_sending_transaction_callback =
            item.on_after_sending_transaction_callback.clone();
        let original_on_after_sending_transaction_callback_for_dao =
            original_on_after_sending_transaction_callback.clone();
        let original_on_sending_delegate_action_callback_for_dao =
            item.on_sending_delegate_action_callback.clone();
        let suppress_function_return_value = item.suppress_function_return_value;
        let mpc_contract_address = item.mpc_contract_address.clone();

        let on_after_signing_callback: crate::commands::OnAfterSigningCallback =
            std::sync::Arc::new({
                move |signed_transaction_or_signed_delegate_action, network_config| {
                    if let crate::transaction_signature_options::SignedTransactionOrSignedDelegateAction::SignedTransaction(signed_transaction) =
                        signed_transaction_or_signed_delegate_action
                        && let Some(near_primitives::action::Action::FunctionCall(function_call)) =
                            signed_transaction.transaction.actions().first()
                        && function_call.method_name == "add_proposal"
                    {
                        return Ok(());
                    }

                    let sign_request_transaction = match signed_transaction_or_signed_delegate_action {
                        crate::transaction_signature_options::SignedTransactionOrSignedDelegateAction::SignedTransaction(
                            transaction,
                        ) => transaction,
                        crate::transaction_signature_options::SignedTransactionOrSignedDelegateAction::SignedDelegateAction(_) => {
                            return Err(color_eyre::eyre::eyre!(
                                "The MPC sign request must be sent as a regular transaction"
                            ));
                        }
                    };

                    let sign_outcome_view =
                        match crate::transaction_signature_options::send::sending_signed_transaction(
                            network_config,
                            sign_request_transaction,
                            near_primitives::views::TxExecutionStatus::Final,
                        ) {
                            Ok(Some(outcome_view)) => outcome_view,
                            Ok(None) => {
                                return Err(color_eyre::eyre::eyre!(
                                    "MPC sign request has no final outcome yet. Check its status with the command above instead of sending a new request"
                                ));
                            }
                            Err(error) => return Err(error),
                        };

                    match sign_outcome_view.status {
                        near_primitives::views::FinalExecutionStatus::SuccessValue(result) => {
                            let sign_result: mpc_sign_result::SignResult =
                                serde_json::from_slice(&result)?;
                            let signature: near_crypto::Signature = sign_result.try_into()?;

                            if !signature.verify(
                                original_payload_for_signing.hash().as_ref(),
                                original_payload_for_signing.public_key(),
                            ) {
                                return Err(color_eyre::eyre::eyre!(
                                    "MPC contract returned a signature that does not match the original {}",
                                    original_payload_for_signing.kind()
                                ));
                            }

                            let signed_payload =
                                original_payload_for_signing.clone().into_signed(signature);
                            tracing::info!(
                                parent: &tracing::Span::none(),
                                "Successfully signed original {} from <{}> to <{}> via MPC contract <{}>:{}",
                                original_payload_for_signing.kind(),
                                original_payload_for_signing.signer_id(),
                                original_payload_for_signing.receiver_id(),
                                mpc_contract_address,
                                crate::common::indent_payload(&format!(
                                    "\nSignature:  {}\n",
                                    match &signed_payload {
                                        crate::transaction_signature_options::SignedTransactionOrSignedDelegateAction::SignedTransaction(transaction) => &transaction.signature,
                                        crate::transaction_signature_options::SignedTransactionOrSignedDelegateAction::SignedDelegateAction(delegate_action) => &delegate_action.signature,
                                    }
                                ))
                            );

                            *signed_transaction_or_signed_delegate_action = signed_payload;
                        }
                        _ => {
                            let error_msg = format!(
                                "Failed to sign MPC {} for <{}>\nUnexpected outcome view after sending to \"sign\" to <{}> contract.",
                                original_payload_for_signing.kind(),
                                original_payload_for_signing.signer_id(),
                                mpc_contract_address
                            );
                            eprintln!("{error_msg}");
                            return Err(color_eyre::eyre::eyre!(error_msg));
                        }
                    };

                    Ok(())
                }
            });

        let on_after_sending_transaction_callback: crate::transaction_signature_options::OnAfterSendingTransactionCallback = std::sync::Arc::new({
            move |outcome_view, network_config| {
                let global_context = global_context_for_after_send.clone();
                let original_payload = original_payload_for_after_send.clone();

                // NOTE: checking if outcome view status is not failure is not necessary, as this
                // callback will be called only after `crate::common::print_transaction_status`,
                // which will check for failure of transaction already

                match outcome_view.transaction {
                    near_primitives::views::TransactionEnvelopeView::Signed(ref signed_transaction_view) => {
                        if outcome_view.transaction_outcome.id == original_payload_hash_for_after_send {
                            original_on_after_sending_transaction_callback(
                                outcome_view,
                                network_config,
                            )?;
                        } else if let Some(near_primitives::views::ActionView::FunctionCall { method_name, args, .. }) =
                            signed_transaction_view.actions.first()
                                && method_name == "add_proposal"
                                    && let Ok(Some(proposal)) = serde_json::from_slice::<serde_json::Value>(args).map(|parsed_args| parsed_args.get("proposal").cloned())
                                        && let Some(kind) = proposal.get("kind")
                                            && serde_json::from_value::<super::submit_dao_proposal::dao_kind_arguments::ProposalKind>(kind.clone()).is_ok() {
                                                dao_sign_with_mpc_after_send_flow(
                                                    &global_context,
                                                    network_config,
                                                    &original_payload,
                                                    original_on_before_sending_transaction_callback_for_dao
                                                        .clone(),
                                                    original_on_after_sending_transaction_callback_for_dao
                                                        .clone(),
                                                    original_on_sending_delegate_action_callback_for_dao
                                                        .clone(),
                                                    suppress_function_return_value,
                                                )?;
                                            }
                        Ok(())
                    },
                    near_primitives::views::TransactionEnvelopeView::Unsigned(ref _ecc_transaction_view) => {
                        // TODO(vsavchyn-dev): Change to parsing ECC opaque bytes if we decide to
                        // convert standard actions to ECC ones.
                        Err(color_eyre::eyre::eyre!("Error: unexpected external contract call outcome for a signed transaction"))
                    },
                }
            }
        });

        let on_before_sending_transaction_callback: crate::transaction_signature_options::OnBeforeSendingTransactionCallback =
            std::sync::Arc::new(move |signed_transaction_or_signed_delegate_action, network_config| {
                match signed_transaction_or_signed_delegate_action {
                    crate::transaction_signature_options::SignedTransactionOrSignedDelegateAction::SignedTransaction(
                        transaction,
                    ) if transaction.get_hash() == original_payload_hash_for_before_send => {
                        original_on_before_sending_transaction_callback(
                            signed_transaction_or_signed_delegate_action,
                            network_config,
                        )
                    }
                    crate::transaction_signature_options::SignedTransactionOrSignedDelegateAction::SignedDelegateAction(
                        signed_delegate_action,
                    ) if signed_delegate_action.delegate_action.get_nep461_hash()
                        == original_payload_hash_for_before_send =>
                    {
                        original_on_before_sending_transaction_callback(
                            signed_transaction_or_signed_delegate_action,
                            network_config,
                        )
                    }
                    _ => Ok(String::new()),
                }
            });

        Self {
            global_context: item.global_context,
            network_config: item.network_config,
            prepopulated_transaction: mpc_sign_transaction,
            on_before_signing_callback: std::sync::Arc::new(
                |_prepopulated_unsigned_transaction, _network_config| Ok(()),
            ),
            on_after_signing_callback,
            on_before_sending_transaction_callback,
            on_after_sending_transaction_callback,
            on_sending_delegate_action_callback: item.on_sending_delegate_action_callback,
            sign_as_delegate_action: false,
            suppress_function_return_value,
        }
    }
}

pub fn near_key_type_to_mpc_domain_id(key_type: near_crypto::KeyType) -> u64 {
    match key_type {
        near_crypto::KeyType::SECP256K1 => 0u64,
        near_crypto::KeyType::ED25519 => 1u64,
        // MPC has no domain for post-quantum keys. Both callers exclude
        // ML-DSA-65 before reaching here: the signing payload match returns an
        // error for it, and `derive_public_key` is only ever given a key type
        // chosen from `MpcKeyType`, which offers ed25519 / secp256k1 only.
        near_crypto::KeyType::MLDSA65 => {
            unreachable!("MPC does not support post-quantum ML-DSA-65 keys")
        }
    }
}

fn dao_sign_with_mpc_after_send_flow(
    global_context: &crate::GlobalContext,
    network_config: &crate::config::NetworkConfig,
    mpc_payload: &MpcPayload,
    on_before_sending_transaction_callback: crate::transaction_signature_options::OnBeforeSendingTransactionCallback,
    on_after_sending_transaction_callback: crate::transaction_signature_options::OnAfterSendingTransactionCallback,
    on_sending_delegate_action_callback: Option<
        crate::transaction_signature_options::OnSendingDelegateActionCallback,
    >,
    suppress_function_return_value: bool,
) -> color_eyre::eyre::Result<()> {
    use tracing_indicatif::suspend_tracing_indicatif;

    let signed_payload = loop {
        let transaction_hash = match suspend_tracing_indicatif(|| {
            inquire::CustomType::new("Enter the transaction hash of the executed DAO proposal:")
                .prompt()
        }) {
            Ok(tx_hash) => tx_hash,
            Err(
                inquire::error::InquireError::OperationCanceled
                | inquire::error::InquireError::OperationInterrupted,
            ) => {
                return Ok(());
            }
            Err(err) => {
                suspend_tracing_indicatif(|| eprintln!("{}", format!("{err}").red()));
                continue;
            }
        };

        match fetch_mpc_signature_from_dao_tx(network_config, transaction_hash, mpc_payload) {
            Ok(signature) => break mpc_payload.clone().into_signed(signature),
            Err(err) => {
                suspend_tracing_indicatif(|| {
                    eprintln!(
                        "{}",
                        format!("Failed to get signature from MPC contract:\n   {err:#}").red()
                    )
                });
                continue;
            }
        }
    };

    let submit_context = super::SubmitContext {
        network_config: network_config.clone(),
        global_context: global_context.clone(),
        signed_transaction_or_signed_delegate_action: signed_payload,
        pending_universal_bootstrap: None,
        on_before_sending_transaction_callback,
        on_after_sending_transaction_callback,
        on_sending_delegate_action_callback,
        suppress_function_return_value,
    };

    prompt_and_submit(submit_context)
}

#[tracing::instrument(name = "Fetching executed DAO proposal ...", skip_all)]
fn fetch_mpc_signature_from_dao_tx(
    network_config: &crate::config::NetworkConfig,
    tx_hash: near_primitives::hash::CryptoHash,
    mpc_payload: &MpcPayload,
) -> color_eyre::eyre::Result<near_crypto::Signature> {
    tracing::info!(target: "near_teach_me", "Fetching executed DAO proposal ...");

    // NOTE: `sender_account_id` is only used by the RPC node to route the request to the
    // shard tracking the sender. With a relayed (meta) transaction the sender is the relayer,
    // which we don't know. RPC nodes track all shards, so any valid account ID works here.
    let request = near_jsonrpc_client::methods::tx::RpcTransactionStatusRequest {
        transaction_info: near_jsonrpc_client::methods::tx::TransactionInfo::TransactionId {
            tx_hash,
            sender_account_id: "near".parse()?,
        },
        wait_until: near_primitives::views::TxExecutionStatus::Final,
    };

    let exec_outcome_view = network_config
        .json_rpc_client()
        .blocking_call(request)
        .wrap_err("Couldn't fetch DAO transaction")?
        .final_execution_outcome
        .ok_or(color_eyre::eyre::eyre!("No final execution outcome"))?
        .into_outcome();

    if !matches!(
        exec_outcome_view.status,
        near_primitives::views::FinalExecutionStatus::SuccessValue(_)
    ) {
        return Err(color_eyre::eyre::eyre!("Transaction did not succeed"));
    }

    find_mpc_signature_in_receipts(
        &exec_outcome_view.receipts_outcome,
        mpc_payload,
        &network_config.get_mpc_contract_account_id()?,
    )
}

/// Scans `receipts` for a successful outcome whose value is an MPC sign result that
/// verifies as a signature of the MPC payload under its own public key.
fn find_mpc_signature_in_receipts(
    receipts: &[near_primitives::views::ExecutionOutcomeWithIdView],
    mpc_payload: &MpcPayload,
    mpc_contract_address: &near_primitives::types::AccountId,
) -> color_eyre::eyre::Result<near_crypto::Signature> {
    let expected_hash = mpc_payload.hash();
    let expected_public_key = mpc_payload.public_key();

    let mut candidates_found = 0usize;

    for receipt in receipts {
        let near_primitives::views::ExecutionStatusView::SuccessValue(bytes) =
            &receipt.outcome.status
        else {
            continue;
        };

        let Ok(sign_result) = serde_json::from_slice::<mpc_sign_result::SignResult>(bytes) else {
            continue;
        };
        candidates_found += 1;

        let signature = match near_crypto::Signature::try_from(sign_result) {
            Ok(signature) => signature,
            Err(err) => {
                tracing::debug!(
                    "Receipt <{}> from <{}> looks like an MPC sign result but is malformed: {err}",
                    receipt.id,
                    receipt.outcome.executor_id
                );
                continue;
            }
        };

        if signature.verify(expected_hash.as_ref(), expected_public_key) {
            if receipt.outcome.executor_id != *mpc_contract_address {
                tracing::warn!(
                    "Valid MPC signature was found in a receipt executed by <{}>, not by the configured MPC contract <{}>",
                    receipt.outcome.executor_id,
                    mpc_contract_address
                );
            }
            return Ok(signature);
        }
    }

    if candidates_found == 0 {
        return Err(color_eyre::eyre::eyre!(
            "Couldn't find a response from MPC contract <{mpc_contract_address}> among the receipts of this transaction"
        ));
    }

    Err(color_eyre::eyre::eyre!(
        "Found {candidates_found} MPC sign result(s) in the receipts of this transaction, but none of them is a valid signature for the {} prepared in this session (signer <{}>, public key <{expected_public_key}>). Make sure you entered the hash of the transaction that executed this exact DAO proposal.",
        mpc_payload.kind(),
        mpc_payload.signer_id(),
    ))
}

fn prompt_and_submit(submit_context: super::SubmitContext) -> color_eyre::eyre::Result<()> {
    use strum::IntoEnumIterator;

    let choices: Vec<_> = super::SubmitDiscriminants::iter()
        .map(|variant| {
            let message = variant.get_message().unwrap_or("Unknown");
            (message.to_string(), variant)
        })
        .collect();

    let display_options: Vec<&str> = choices.iter().map(|(msg, _)| msg.as_str()).collect();

    let selected_msg = tracing_indicatif::suspend_tracing_indicatif(|| {
        inquire::Select::new("How would you like to proceed?", display_options).prompt()
    })?;

    let selected = choices
        .iter()
        .find(|(msg, _)| msg.as_str() == selected_msg)
        .map(|(_, variant)| variant)
        .unwrap();

    match selected {
        super::SubmitDiscriminants::Send => {
            super::send::SendContext::from_previous_context(
                submit_context,
                &super::send::InteractiveClapContextScopeForSend { wait_until: None },
            )?;
        }
        super::SubmitDiscriminants::Display => {
            super::display::DisplayContext::from_previous_context(
                submit_context,
                &super::display::InteractiveClapContextScopeForDisplay {},
            )?;
        }
        super::SubmitDiscriminants::SaveToFile => {
            let file_path: crate::types::path_buf::PathBuf = loop {
                match tracing_indicatif::suspend_tracing_indicatif(|| {
                    CustomType::new(
                        "What is the location of the file to save the transaction information?",
                    )
                    .with_starting_input("signed-transaction-info.json")
                    .prompt()
                }) {
                    Ok(file_path) => break file_path,
                    Err(
                        inquire::error::InquireError::OperationCanceled
                        | inquire::error::InquireError::OperationInterrupted,
                    ) => {
                        return Ok(());
                    }
                    Err(err) => {
                        eprintln!("{err}");
                        continue;
                    }
                }
            };
            super::save_to_file::SaveToFileContext::from_previous_context(
                submit_context,
                &super::save_to_file::InteractiveClapContextScopeForSaveToFile { file_path },
            )?;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use near_primitives::{
        hash::CryptoHash,
        transaction::{Transaction, TransactionV0},
        views::{
            ExecutionMetadataView, ExecutionOutcomeView, ExecutionOutcomeWithIdView,
            ExecutionStatusView, FinalExecutionOutcomeView, FinalExecutionStatus,
            SignedTransactionView, TransactionEnvelopeView,
        },
    };

    use super::{DepositContext, MpcPayload};
    use crate::transaction_signature_options::SignedTransactionOrSignedDelegateAction;

    fn transaction(receiver_id: &str) -> Transaction {
        transaction_with_public_key(
            receiver_id,
            near_crypto::PublicKey::empty(near_crypto::KeyType::ED25519),
        )
    }

    fn transaction_with_public_key(
        receiver_id: &str,
        public_key: near_crypto::PublicKey,
    ) -> Transaction {
        Transaction::V0(TransactionV0 {
            signer_id: "signer.testnet".parse().unwrap(),
            receiver_id: receiver_id.parse().unwrap(),
            public_key,
            nonce: 1,
            block_hash: CryptoHash::default(),
            actions: Vec::new(),
        })
    }

    fn deposit_context(
        original_payload: MpcPayload,
        sign_as_delegate_action: bool,
    ) -> DepositContext {
        let config = crate::config::Config::default();
        let network_config = config.network_connection.get("testnet").unwrap().clone();
        DepositContext {
            admin_account_id: "admin.testnet".parse().unwrap(),
            mpc_contract_address: "mpc.testnet".parse().unwrap(),
            gas: crate::common::NearGas::from_tgas(15),
            deposit: crate::types::near_token::NearToken::from_yoctonear(1),
            original_payload,
            mpc_sign_request_serialized: Vec::new(),
            global_context: crate::GlobalContext {
                config,
                offline: false,
                verbosity: crate::Verbosity::Quiet,
            },
            network_config,
            on_before_sending_transaction_callback: Arc::new(|_, _| Ok(String::new())),
            on_after_sending_transaction_callback: Arc::new(|_, _| Ok(())),
            suppress_function_return_value: false,
            on_sending_delegate_action_callback: None,
            sign_as_delegate_action,
        }
    }

    fn outcome_view(transaction_outcome_id: CryptoHash) -> FinalExecutionOutcomeView {
        FinalExecutionOutcomeView {
            status: FinalExecutionStatus::SuccessValue(Vec::new()),
            transaction: TransactionEnvelopeView::Signed(SignedTransactionView {
                signer_id: "signer.testnet".parse().unwrap(),
                public_key: near_crypto::PublicKey::empty(near_crypto::KeyType::ED25519),
                nonce: 1,
                receiver_id: "receiver.testnet".parse().unwrap(),
                actions: Vec::new(),
                _priority_fee: 0,
                signature: near_crypto::Signature::empty(near_crypto::KeyType::ED25519),
                hash: CryptoHash::default(),
                nonce_index: None,
                nonce_mode: None,
            }),
            transaction_outcome: ExecutionOutcomeWithIdView {
                proof: Vec::new(),
                block_hash: CryptoHash::default(),
                id: transaction_outcome_id,
                outcome: ExecutionOutcomeView {
                    logs: Vec::new(),
                    receipt_ids: Vec::new(),
                    gas_burnt: near_primitives::types::Gas::ZERO,
                    tokens_burnt: crate::types::near_token::NearToken::from_yoctonear(0).into(),
                    executor_id: "signer.testnet".parse().unwrap(),
                    status: ExecutionStatusView::SuccessValue(Vec::new()),
                    metadata: ExecutionMetadataView {
                        version: 1,
                        gas_profile: None,
                        contracts: None,
                    },
                },
            },
            receipts_outcome: Vec::new(),
        }
    }

    #[test]
    fn callbacks_only_run_for_the_original_payload_and_preserve_suppression() {
        let original_transaction = transaction("receiver.testnet");
        let original_transaction_hash = original_transaction.get_hash_and_size().0;
        let other_transaction = transaction("other.testnet");
        let before_calls = Arc::new(AtomicUsize::new(0));
        let after_calls = Arc::new(AtomicUsize::new(0));

        let before_calls_for_callback = before_calls.clone();
        let on_before_sending_transaction_callback: crate::transaction_signature_options::OnBeforeSendingTransactionCallback =
            Arc::new(move |_signed_transaction, _network_config| {
                before_calls_for_callback.fetch_add(1, Ordering::SeqCst);
                Ok("saved".to_string())
            });

        let after_calls_for_callback = after_calls.clone();
        let on_after_sending_transaction_callback: crate::transaction_signature_options::OnAfterSendingTransactionCallback =
            Arc::new(move |_outcome_view, _network_config| {
                after_calls_for_callback.fetch_add(1, Ordering::SeqCst);
                Ok(())
            });

        let config = crate::config::Config::default();
        let network_config = config.network_connection.get("testnet").unwrap().clone();
        let global_context = crate::GlobalContext {
            config,
            offline: false,
            verbosity: crate::Verbosity::Quiet,
        };

        let context = DepositContext {
            admin_account_id: "admin.testnet".parse().unwrap(),
            mpc_contract_address: "v1.signer-prod.testnet".parse().unwrap(),
            gas: crate::common::NearGas::from_tgas(15),
            deposit: crate::types::near_token::NearToken::from_yoctonear(1),
            original_payload: MpcPayload::Transaction(original_transaction.clone()),
            mpc_sign_request_serialized: Vec::new(),
            global_context,
            network_config,
            on_before_sending_transaction_callback,
            on_after_sending_transaction_callback,
            suppress_function_return_value: true,
            on_sending_delegate_action_callback: None,
            sign_as_delegate_action: false,
        };
        let transaction_context: crate::commands::TransactionContext = context.into();

        let original_signed_transaction = near_primitives::transaction::SignedTransaction::new(
            near_crypto::Signature::empty(near_crypto::KeyType::ED25519),
            original_transaction,
        );
        let original_signed_transaction =
            SignedTransactionOrSignedDelegateAction::SignedTransaction(original_signed_transaction);
        assert_eq!(
            (transaction_context.on_before_sending_transaction_callback)(
                &original_signed_transaction,
                &transaction_context.network_config,
            )
            .unwrap(),
            "saved"
        );
        assert_eq!(before_calls.load(Ordering::SeqCst), 1);

        let other_signed_transaction = SignedTransactionOrSignedDelegateAction::SignedTransaction(
            near_primitives::transaction::SignedTransaction::new(
                near_crypto::Signature::empty(near_crypto::KeyType::ED25519),
                other_transaction,
            ),
        );
        assert_eq!(
            (transaction_context.on_before_sending_transaction_callback)(
                &other_signed_transaction,
                &transaction_context.network_config,
            )
            .unwrap(),
            ""
        );
        assert_eq!(before_calls.load(Ordering::SeqCst), 1);

        (transaction_context.on_after_sending_transaction_callback)(
            &outcome_view(original_transaction_hash),
            &transaction_context.network_config,
        )
        .unwrap();
        assert_eq!(after_calls.load(Ordering::SeqCst), 1);

        (transaction_context.on_after_sending_transaction_callback)(
            &outcome_view(CryptoHash::hash_bytes(b"other transaction")),
            &transaction_context.network_config,
        )
        .unwrap();
        assert_eq!(after_calls.load(Ordering::SeqCst), 1);
        assert!(transaction_context.suppress_function_return_value);

        let delegate_action =
            crate::transaction_signature_options::delegate_action_from_transaction(
                transaction("delegate-receiver.testnet"),
                100,
            )
            .unwrap();
        let delegate_calls = Arc::new(AtomicUsize::new(0));
        let delegate_calls_for_callback = delegate_calls.clone();
        let mut delegate_deposit_context =
            deposit_context(MpcPayload::DelegateAction(delegate_action.clone()), true);
        delegate_deposit_context.on_before_sending_transaction_callback = Arc::new(move |_, _| {
            delegate_calls_for_callback.fetch_add(1, Ordering::SeqCst);
            Ok("delegate".to_string())
        });
        let delegate_context: crate::commands::TransactionContext = delegate_deposit_context.into();
        let signed_delegate_action = SignedTransactionOrSignedDelegateAction::SignedDelegateAction(
            near_primitives::action::delegate::SignedDelegateAction {
                delegate_action: delegate_action.clone(),
                signature: near_crypto::Signature::empty(near_crypto::KeyType::ED25519),
            },
        );
        assert_eq!(
            (delegate_context.on_before_sending_transaction_callback)(
                &signed_delegate_action,
                &delegate_context.network_config,
            )
            .unwrap(),
            "delegate"
        );
        assert_eq!(delegate_calls.load(Ordering::SeqCst), 1);

        let other_delegate_action =
            crate::transaction_signature_options::delegate_action_from_transaction(
                transaction("other-delegate-receiver.testnet"),
                100,
            )
            .unwrap();
        let signed_other_delegate_action =
            SignedTransactionOrSignedDelegateAction::SignedDelegateAction(
                near_primitives::action::delegate::SignedDelegateAction {
                    delegate_action: other_delegate_action,
                    signature: near_crypto::Signature::empty(near_crypto::KeyType::ED25519),
                },
            );
        assert_eq!(
            (delegate_context.on_before_sending_transaction_callback)(
                &signed_other_delegate_action,
                &delegate_context.network_config,
            )
            .unwrap(),
            ""
        );
        assert_eq!(delegate_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn mpc_sign_context_keeps_the_admin_call_as_a_regular_transaction() {
        let original_payload = MpcPayload::DelegateAction(
            crate::transaction_signature_options::delegate_action_from_transaction(
                transaction("receiver.testnet"),
                100,
            )
            .unwrap(),
        );
        let transaction_context: crate::commands::TransactionContext =
            deposit_context(original_payload, true).into();

        assert!(!transaction_context.sign_as_delegate_action);
        assert_eq!(
            transaction_context
                .prepopulated_transaction
                .receiver_id
                .as_str(),
            "mpc.testnet"
        );
        assert!(matches!(
            transaction_context.prepopulated_transaction.actions.first(),
            Some(near_primitives::transaction::Action::FunctionCall(function_call))
                if function_call.method_name == "sign"
        ));
    }

    #[test]
    fn delegate_action_signatures_use_the_mpc_payload_hash() {
        let secret_key =
            near_crypto::SecretKey::from_seed(near_crypto::KeyType::ED25519, "delegate-payload");
        let public_key = secret_key.public_key();
        let signed_delegate_action =
            crate::transaction_signature_options::get_signed_delegate_action(
                transaction_with_public_key("receiver.testnet", public_key.clone()),
                &public_key,
                secret_key,
                100,
            )
            .unwrap();
        let payload = MpcPayload::DelegateAction(signed_delegate_action.delegate_action.clone());

        assert_eq!(
            payload.hash(),
            signed_delegate_action.delegate_action.get_nep461_hash()
        );
        assert!(
            signed_delegate_action
                .signature
                .verify(payload.hash().as_ref(), payload.public_key())
        );
    }

    fn receipt_with_signature(
        signature: near_crypto::Signature,
        executor_id: &near_primitives::types::AccountId,
    ) -> ExecutionOutcomeWithIdView {
        let near_crypto::Signature::ED25519(signature) = signature else {
            unreachable!("the test signs with an ed25519 key")
        };
        let sign_result = serde_json::to_vec(&serde_json::json!({
            "scheme": "ED25519",
            "signature": signature.to_bytes().to_vec()
        }))
        .unwrap();
        ExecutionOutcomeWithIdView {
            proof: Vec::new(),
            block_hash: CryptoHash::default(),
            id: CryptoHash::default(),
            outcome: ExecutionOutcomeView {
                logs: Vec::new(),
                receipt_ids: Vec::new(),
                gas_burnt: near_primitives::types::Gas::ZERO,
                tokens_burnt: crate::types::near_token::NearToken::from_yoctonear(0).into(),
                executor_id: executor_id.clone(),
                status: ExecutionStatusView::SuccessValue(sign_result),
                metadata: ExecutionMetadataView {
                    version: 1,
                    gas_profile: None,
                    contracts: None,
                },
            },
        }
    }

    #[test]
    fn receipt_signatures_are_checked_against_the_payload_type_and_hash() {
        let secret_key =
            near_crypto::SecretKey::from_seed(near_crypto::KeyType::ED25519, "receipt-payload");
        let public_key = secret_key.public_key();
        let transaction_payload = MpcPayload::Transaction(transaction_with_public_key(
            "receiver.testnet",
            public_key.clone(),
        ));
        let signed_delegate_action =
            crate::transaction_signature_options::get_signed_delegate_action(
                transaction_with_public_key("receiver.testnet", public_key),
                &secret_key.public_key(),
                secret_key.clone(),
                100,
            )
            .unwrap();
        let delegate_payload =
            MpcPayload::DelegateAction(signed_delegate_action.delegate_action.clone());
        let transaction_signature = secret_key.sign(transaction_payload.hash().as_ref());
        let delegate_signature = secret_key.sign(delegate_payload.hash().as_ref());
        let mpc_contract_address = "mpc.testnet".parse().unwrap();
        let transaction_receipt =
            receipt_with_signature(transaction_signature, &mpc_contract_address);
        let delegate_receipt = receipt_with_signature(delegate_signature, &mpc_contract_address);

        assert!(
            super::find_mpc_signature_in_receipts(
                &[transaction_receipt.clone()],
                &transaction_payload,
                &mpc_contract_address,
            )
            .is_ok()
        );
        assert!(
            super::find_mpc_signature_in_receipts(
                &[transaction_receipt],
                &delegate_payload,
                &mpc_contract_address,
            )
            .is_err()
        );
        assert!(
            super::find_mpc_signature_in_receipts(
                &[delegate_receipt.clone()],
                &delegate_payload,
                &mpc_contract_address,
            )
            .is_ok()
        );
        assert!(
            super::find_mpc_signature_in_receipts(
                &[delegate_receipt],
                &transaction_payload,
                &mpc_contract_address,
            )
            .is_err()
        );
    }
}
