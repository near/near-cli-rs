use color_eyre::{eyre::Context, owo_colors::OwoColorize};
use inquire::CustomType;
use near_primitives::transaction::{Transaction, TransactionV0};
use strum::{EnumDiscriminants, EnumIter, EnumMessage};

use crate::common::{JsonRpcClientExt, RpcQueryResponseExt};

pub mod mpc_sign_request;
pub mod mpc_sign_result;
mod mpc_sign_with;

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = crate::commands::TransactionContext)]
#[interactive_clap(output_context = SignMpcContext)]
pub struct SignMpc {
    #[interactive_clap(skip_default_input_arg)]
    /// What is the Admin account address?
    admin_account_id: crate::types::account_id::AccountId,

    #[interactive_clap(subcommand)]
    /// What is key type for deriving key?
    mpc_key_type: MpcKeyType,
}

#[derive(Clone)]
pub struct SignMpcContext {
    admin_account_id: near_primitives::types::AccountId,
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
    original_payload_transaction: Transaction,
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

        let mpc_tx_payload = Transaction::V0(payload);
        let hashed_payload = near_primitives::hash::CryptoHash::hash_borsh(&mpc_tx_payload).0;

        let payload: mpc_sign_request::MpcSignPayload =
            match previous_context.derived_public_key.key_type() {
                near_crypto::KeyType::ED25519 => {
                    mpc_sign_request::MpcSignPayload::Eddsa(hashed_payload.to_vec())
                }
                near_crypto::KeyType::SECP256K1 => {
                    mpc_sign_request::MpcSignPayload::Ecdsa(hashed_payload)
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
            original_payload_transaction: mpc_tx_payload,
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

        let original_transaction_for_signing = item.original_payload_transaction.clone();
        let original_transaction_for_after_send = item.original_payload_transaction.clone();
        let original_transaction_hash = item.original_payload_transaction.get_hash_and_size().0;
        let global_context_for_after_send = item.global_context.clone();
        let original_on_before_sending_transaction_callback =
            item.on_before_sending_transaction_callback.clone();
        let original_on_before_sending_transaction_callback_for_dao =
            original_on_before_sending_transaction_callback.clone();
        let original_on_after_sending_transaction_callback =
            item.on_after_sending_transaction_callback.clone();
        let original_on_after_sending_transaction_callback_for_dao =
            original_on_after_sending_transaction_callback.clone();
        let suppress_function_return_value = item.suppress_function_return_value;

        let on_after_signing_callback: crate::commands::OnAfterSigningCallback =
            std::sync::Arc::new({
                move |signed_transaction_to_replace, network_config| {
                    if let Some(near_primitives::action::Action::FunctionCall(fc)) =
                        signed_transaction_to_replace.transaction.actions().first()
                    {
                        // NOTE: Early exit if it is a DAO, it will be required to enter different
                        // flow for it
                        if fc.method_name == "add_proposal" {
                            return Ok(());
                        }
                    }

                    let unsigned_transaction = original_transaction_for_signing.clone();

                    let sender_id = unsigned_transaction.signer_id().clone();
                    let receiver_id = unsigned_transaction.receiver_id().clone();
                    let contract_id = item.mpc_contract_address.clone();
                    let sign_request_tx = signed_transaction_to_replace.clone();

                    let sign_outcome_view =
                        match crate::transaction_signature_options::send::sending_signed_transaction(
                            network_config,
                            &sign_request_tx,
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

                    let signed_transaction = match sign_outcome_view.status {
                        near_primitives::views::FinalExecutionStatus::SuccessValue(result) => {
                            let sign_result: mpc_sign_result::SignResult =
                                serde_json::from_slice(&result)?;
                            let signature: near_crypto::Signature = sign_result.try_into()?;

                            near_primitives::transaction::SignedTransaction::new(
                                signature,
                                unsigned_transaction,
                            )
                        }
                        _ => {
                            let error_msg = format!(
                                "Failed to sign MPC transaction for <{sender_id}>\nUnexpected outcome view after sending to \"sign\" to <{contract_id}> contract."
                            );
                            eprintln!("{error_msg}");
                            return Err(color_eyre::eyre::eyre!(error_msg));
                        }
                    };

                    tracing::info!(
                        parent: &tracing::Span::none(),
                        "Successfully signed original transaction from <{}> to <{}> via MPC contract <{}>:{}",
                        sender_id,
                        receiver_id,
                        contract_id,
                        crate::common::indent_payload(&format!(
                            "\nSignature:  {}\n",
                            signed_transaction.signature,
                        ))
                    );

                    *signed_transaction_to_replace = signed_transaction;

                    Ok(())
                }
            });

        let on_after_sending_transaction_callback: crate::transaction_signature_options::OnAfterSendingTransactionCallback = std::sync::Arc::new({
            move |outcome_view, network_config| {
                let global_context = global_context_for_after_send.clone();
                let unsigned_transaction = original_transaction_for_after_send.clone();

                // NOTE: checking if outcome view status is not failure is not necessary, as this
                // callback will be called only after `crate::common::print_transaction_status`,
                // which will check for failure of transaction already

                match outcome_view.transaction {
                    near_primitives::views::TransactionEnvelopeView::Signed(ref signed_transaction_view) => {
                        if outcome_view.transaction_outcome.id == original_transaction_hash {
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
                                                    &unsigned_transaction,
                                                    original_on_before_sending_transaction_callback_for_dao
                                                        .clone(),
                                                    original_on_after_sending_transaction_callback_for_dao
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
            std::sync::Arc::new(move |signed_transaction, network_config| {
                match signed_transaction {
                    crate::transaction_signature_options::SignedTransactionOrSignedDelegateAction::SignedTransaction(
                        transaction,
                    ) if transaction.get_hash() == original_transaction_hash => {
                        original_on_before_sending_transaction_callback(
                            signed_transaction,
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
            sign_as_delegate_action: item.sign_as_delegate_action,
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

pub fn dao_sign_with_mpc_after_send_flow(
    global_context: &crate::GlobalContext,
    network_config: &crate::config::NetworkConfig,
    unsigned_mpc_transaction: &near_primitives::transaction::Transaction,
    on_before_sending_transaction_callback: crate::transaction_signature_options::OnBeforeSendingTransactionCallback,
    on_after_sending_transaction_callback: crate::transaction_signature_options::OnAfterSendingTransactionCallback,
    suppress_function_return_value: bool,
) -> color_eyre::eyre::Result<()> {
    use tracing_indicatif::suspend_tracing_indicatif;

    let signed_transaction = loop {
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

        match fetch_mpc_signature_from_dao_tx(
            network_config,
            transaction_hash,
            unsigned_mpc_transaction,
        ) {
            Ok(signature) => {
                break near_primitives::transaction::SignedTransaction::new(
                    signature,
                    unsigned_mpc_transaction.clone(),
                );
            }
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
        signed_transaction_or_signed_delegate_action:
            crate::transaction_signature_options::SignedTransactionOrSignedDelegateAction::SignedTransaction(
                signed_transaction
            ),
        pending_universal_bootstrap: None,
        on_before_sending_transaction_callback,
        on_after_sending_transaction_callback,
        on_sending_delegate_action_callback: None,
        suppress_function_return_value,
    };

    prompt_and_submit(submit_context)
}

#[tracing::instrument(name = "Fetching executed DAO proposal ...", skip_all)]
fn fetch_mpc_signature_from_dao_tx(
    network_config: &crate::config::NetworkConfig,
    tx_hash: near_primitives::hash::CryptoHash,
    unsigned_mpc_transaction: &near_primitives::transaction::Transaction,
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
        unsigned_mpc_transaction,
        &network_config.get_mpc_contract_account_id()?,
    )
}

/// Scans `receipts` for a successful outcome whose value is an MPC sign result that
/// verifies as a signature of `unsigned_mpc_transaction` under its own public key.
fn find_mpc_signature_in_receipts(
    receipts: &[near_primitives::views::ExecutionOutcomeWithIdView],
    unsigned_mpc_transaction: &near_primitives::transaction::Transaction,
    mpc_contract_address: &near_primitives::types::AccountId,
) -> color_eyre::eyre::Result<near_crypto::Signature> {
    let expected_hash = unsigned_mpc_transaction.get_hash_and_size().0;
    let expected_public_key = unsigned_mpc_transaction.public_key();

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
        "Found {candidates_found} MPC sign result(s) in the receipts of this transaction, but none of them is a valid signature for the transaction prepared in this session (signer <{}>, public key <{expected_public_key}>). Make sure you entered the hash of the transaction that executed this exact DAO proposal.",
        unsigned_mpc_transaction.signer_id(),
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

    use super::DepositContext;
    use crate::transaction_signature_options::SignedTransactionOrSignedDelegateAction;

    fn transaction(receiver_id: &str) -> Transaction {
        Transaction::V0(TransactionV0 {
            signer_id: "signer.testnet".parse().unwrap(),
            receiver_id: receiver_id.parse().unwrap(),
            public_key: near_crypto::PublicKey::empty(near_crypto::KeyType::ED25519),
            nonce: 1,
            block_hash: CryptoHash::default(),
            actions: Vec::new(),
        })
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
    fn callbacks_only_run_for_the_original_transaction_and_preserve_suppression() {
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

        let deposit_context = DepositContext {
            admin_account_id: "admin.testnet".parse().unwrap(),
            mpc_contract_address: "v1.signer-prod.testnet".parse().unwrap(),
            gas: crate::common::NearGas::from_tgas(15),
            deposit: crate::types::near_token::NearToken::from_yoctonear(1),
            original_payload_transaction: original_transaction.clone(),
            mpc_sign_request_serialized: Vec::new(),
            global_context,
            network_config,
            on_before_sending_transaction_callback,
            on_after_sending_transaction_callback,
            suppress_function_return_value: true,
            on_sending_delegate_action_callback: None,
            sign_as_delegate_action: false,
        };
        let transaction_context: crate::commands::TransactionContext = deposit_context.into();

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
    }
}
