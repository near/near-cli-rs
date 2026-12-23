use color_eyre::eyre::Context;
use inquire::CustomType;
use strum::{EnumDiscriminants, EnumIter, EnumMessage};

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = super::FtContractContext)]
#[interactive_clap(output_context = AmountFtContext)]
pub struct AmountFt {
    #[interactive_clap(skip_default_input_arg)]
    /// What is the receiver account ID?
    receiver_account_id: crate::types::account_id::AccountId,
    #[interactive_clap(skip_default_input_arg)]
    /// Enter an amount FT to transfer:
    ft_transfer_amount: crate::types::ft_properties::FungibleTokenTransferAmount,
    #[interactive_clap(named_arg)]
    /// Enter a memo for transfer (optional):
    memo: FtTransferCallParams,
}

#[derive(Debug, Clone)]
pub struct AmountFtContext {
    global_context: crate::GlobalContext,
    signer_account_id: near_primitives::types::AccountId,
    receiver_account_id: near_primitives::types::AccountId,
    ft_contract: crate::types::ft_properties::FtContract,
    ft_transfer_amount: crate::types::ft_properties::FungibleTokenTransferAmount,
}

impl AmountFtContext {
    pub fn from_previous_context(
        previous_context: super::FtContractContext,
        scope: &<AmountFt as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        if previous_context.global_context.offline
            && let crate::types::ft_properties::FungibleTokenTransferAmount::ExactAmount(ft) =
                &scope.ft_transfer_amount
        {
            if previous_context.ft_contract.ft_metadata.symbol.is_empty() {
                return Err(color_eyre::Report::msg(
                    "Cannot enter an exact FT amount to transfer in offline mode when FT metadata does not contain symbol information, because the prompt for entering FT amount will not contain token symbol information, and the amount of decimals in the entered amount will not be validated against the decimals specified in FT metadata.",
                ));
            }
            ft.normalize(&previous_context.ft_contract.ft_metadata)?;
        }
        let ft_transfer_amount = scope.ft_transfer_amount.clone();

        Ok(Self {
            global_context: previous_context.global_context,
            signer_account_id: previous_context.signer_account_id,
            receiver_account_id: scope.receiver_account_id.clone().into(),
            ft_contract: previous_context.ft_contract,
            ft_transfer_amount,
        })
    }
}

impl AmountFt {
    pub fn input_receiver_account_id(
        context: &super::FtContractContext,
    ) -> color_eyre::eyre::Result<Option<crate::types::account_id::AccountId>> {
        crate::common::input_non_signer_account_id_from_used_account_list(
            &context.global_context.config.credentials_home_dir,
            "What is the receiver account ID?",
        )
    }

    fn input_ft_transfer_amount(
        context: &super::FtContractContext,
    ) -> color_eyre::eyre::Result<Option<crate::types::ft_properties::FungibleTokenTransferAmount>>
    {
        let ft_metadata = context.ft_contract.ft_metadata.clone();

        if context.global_context.offline && ft_metadata.symbol.is_empty() {
            return Err(color_eyre::Report::msg(format!(
                "FT metadata for contract <{}> does not contain symbol information. Cannot enter an exact FT amount to transfer in offline mode when FT metadata does not contain symbol information, because the prompt for entering FT amount will not contain token symbol information, and the amount of decimals in the entered amount will not be validated against the decimals specified in FT metadata.",
                context.ft_contract.ft_contract_account_id
            )));
        }

        let message = format!(
            "Enter an FT amount to transfer (example: 10 {symbol} or 0.5 {symbol} or \"all\" to transfer the entire amount of fungible tokens from your account):",
            symbol = ft_metadata.symbol
        );
        let mut prompt =
            CustomType::<crate::types::ft_properties::FungibleTokenTransferAmount>::new(&message)
                .with_formatter(&|ft| ft.to_string());

        if context.global_context.offline {
            prompt = prompt.with_validator(
                move |ft: &crate::types::ft_properties::FungibleTokenTransferAmount| match ft
                    .normalize(&ft_metadata)
                {
                    Err(err) => Ok(inquire::validator::Validation::Invalid(
                        inquire::validator::ErrorMessage::Custom(err.to_string()),
                    )),
                    Ok(_) => Ok(inquire::validator::Validation::Valid),
                },
            );
        }

        Ok(Some(prompt.prompt()?))
    }
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = AmountFtContext)]
#[interactive_clap(output_context = FtTransferCallParamsContext)]
pub struct FtTransferCallParams {
    /// Enter a memo for transfer (optional):
    memo: String,
    #[interactive_clap(long = "prepaid-gas")]
    #[interactive_clap(skip_interactive_input)]
    gas: Option<crate::common::NearGas>,
    #[interactive_clap(long = "attached-deposit")]
    #[interactive_clap(skip_interactive_input)]
    deposit: Option<crate::types::near_token::NearToken>,
    #[interactive_clap(subcommand)]
    /// How would you like to provide the msg for the receiving contract?
    msg_type: MsgType,
}

#[derive(Debug, Clone)]
pub struct FtTransferCallParamsContext {
    global_context: crate::GlobalContext,
    signer_account_id: near_primitives::types::AccountId,
    ft_contract_account_id: near_primitives::types::AccountId,
    ft_metadata: crate::types::ft_properties::FtMetadata,
    receiver_account_id: near_primitives::types::AccountId,
    ft_transfer_amount: crate::types::ft_properties::FungibleTokenTransferAmount,
    memo: String,
    gas: crate::common::NearGas,
    deposit: crate::types::near_token::NearToken,
}

impl FtTransferCallParamsContext {
    pub fn from_previous_context(
        previous_context: AmountFtContext,
        scope: &<FtTransferCallParams as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        let gas = scope.gas.unwrap_or(near_gas::NearGas::from_tgas(100));
        let deposit = scope
            .deposit
            .unwrap_or(crate::types::near_token::NearToken::from_yoctonear(1));

        Ok(Self {
            global_context: previous_context.global_context,
            signer_account_id: previous_context.signer_account_id,
            ft_contract_account_id: previous_context.ft_contract.ft_contract_account_id,
            ft_metadata: previous_context.ft_contract.ft_metadata,
            receiver_account_id: previous_context.receiver_account_id,
            ft_transfer_amount: previous_context.ft_transfer_amount,
            memo: scope.memo.trim().to_string(),
            gas,
            deposit,
        })
    }
}

#[derive(Debug, EnumDiscriminants, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(context = FtTransferCallParamsContext)]
#[strum_discriminants(derive(EnumMessage, EnumIter))]
/// How would you like to provide the msg for the receiving contract?
pub enum MsgType {
    #[strum_discriminants(strum(message = "msg-args   - Pass the msg string directly"))]
    /// Pass the msg string directly
    MsgArgs(MsgArgs),
    #[strum_discriminants(strum(message = "msg-file   - Read msg from a file"))]
    /// Read msg from a file
    MsgFile(MsgFile),
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = FtTransferCallParamsContext)]
#[interactive_clap(output_context = MsgArgsContext)]
pub struct MsgArgs {
    /// Enter the msg for the receiving contract:
    msg: String,
    #[interactive_clap(named_arg)]
    /// Select network
    network_config: crate::network_for_transaction::NetworkForTransactionArgs,
}

#[derive(Clone)]
pub struct MsgArgsContext(crate::commands::ActionContext);

impl MsgArgsContext {
    pub fn from_previous_context(
        previous_context: FtTransferCallParamsContext,
        scope: &<MsgArgs as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        let msg = scope.msg.clone();
        Ok(Self(build_action_context(previous_context, msg)?))
    }
}

impl From<MsgArgsContext> for crate::commands::ActionContext {
    fn from(item: MsgArgsContext) -> Self {
        item.0
    }
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = FtTransferCallParamsContext)]
#[interactive_clap(output_context = MsgFileContext)]
pub struct MsgFile {
    /// Enter the path to the file containing the msg for the receiving contract:
    file_path: crate::types::path_buf::PathBuf,
    #[interactive_clap(named_arg)]
    /// Select network
    network_config: crate::network_for_transaction::NetworkForTransactionArgs,
}

#[derive(Clone)]
pub struct MsgFileContext(crate::commands::ActionContext);

impl MsgFileContext {
    pub fn from_previous_context(
        previous_context: FtTransferCallParamsContext,
        scope: &<MsgFile as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        let msg = std::fs::read_to_string(&scope.file_path)
            .wrap_err_with(|| format!("Failed to read msg from file: {:?}", scope.file_path))?
            .trim()
            .to_string();
        Ok(Self(build_action_context(previous_context, msg)?))
    }
}

impl From<MsgFileContext> for crate::commands::ActionContext {
    fn from(item: MsgFileContext) -> Self {
        item.0
    }
}

fn build_action_context(
    previous_context: FtTransferCallParamsContext,
    msg: String,
) -> color_eyre::eyre::Result<crate::commands::ActionContext> {
    let selected_ft_metadata = std::sync::Arc::new(std::sync::Mutex::new(None));
    let get_prepopulated_transaction_after_getting_network_callback: crate::commands::GetPrepopulatedTransactionAfterGettingNetworkCallback =
        std::sync::Arc::new({
            let signer_account_id = previous_context.signer_account_id.clone();
            let ft_contract_account_id = previous_context.ft_contract_account_id.clone();
            let receiver_account_id = previous_context.receiver_account_id.clone();
            let ft_transfer_amount = previous_context.ft_transfer_amount.clone();
            let selected_ft_metadata = selected_ft_metadata.clone();
            let memo = previous_context.memo.clone();
            let msg = msg.clone();
            let gas = previous_context.gas;
            let deposit = previous_context.deposit;
            let verbosity = previous_context.global_context.verbosity;

            move |network_config| {
                if !crate::common::validate_receiver_account_id(
                    network_config,
                    &receiver_account_id,
                    verbosity,
                    previous_context.global_context.offline,
                )? {
                    return Ok(crate::commands::PrepopulatedTransaction {
                        signer_id: signer_account_id.clone(),
                        receiver_id: ft_contract_account_id.clone(),
                        actions: vec![],
                    });
                }

                let (amount_ft, metadata) = match &ft_transfer_amount {
                    crate::types::ft_properties::FungibleTokenTransferAmount::ExactAmount(ft) => {
                        let metadata = if previous_context.global_context.offline {
                            previous_context.ft_metadata.clone()
                        } else {
                            crate::types::ft_properties::params_ft_metadata(
                                ft_contract_account_id.clone(),
                                network_config,
                                near_primitives::types::Finality::Final.into(),
                            )?
                        };
                        (ft.normalize(&metadata)?, metadata)
                    }
                    crate::types::ft_properties::FungibleTokenTransferAmount::MaxAmount => {
                        if previous_context.global_context.offline {
                            return Err(color_eyre::Report::msg(
                        "It is not possible to calculate the full amount of fungible tokens in your account offline."
                            ));
                        }
                        let amount_ft =
                            crate::commands::tokens::send_ft::get_ft_balance_for_account(
                                network_config,
                                &signer_account_id,
                                &ft_contract_account_id,
                                near_primitives::types::Finality::Final.into(),
                            )?;
                        let metadata = crate::types::ft_properties::FtMetadata {
                            decimals: amount_ft.decimals(),
                            symbol: amount_ft.symbol().to_string(),
                        };
                        (amount_ft, metadata)
                    }
                };
                *selected_ft_metadata
                    .lock()
                    .map_err(|_| color_eyre::eyre::eyre!("Failed to store selected FT metadata"))? =
                    Some(metadata);

                super::get_prepopulated_transaction(
                    previous_context.global_context.offline,
                    network_config,
                    &ft_contract_account_id,
                    &receiver_account_id,
                    &signer_account_id,
                    &amount_ft,
                    &memo,
                    &msg,
                    deposit,
                    gas,
                )
            }
        });

    let on_after_sending_transaction_callback: crate::transaction_signature_options::OnAfterSendingTransactionCallback = std::sync::Arc::new({
        let signer_account_id = previous_context.signer_account_id.clone();
        let ft_contract_account_id = previous_context.ft_contract_account_id.clone();
        let selected_ft_metadata = selected_ft_metadata.clone();
        let receiver_account_id = previous_context.receiver_account_id.clone();
        let verbosity = previous_context.global_context.verbosity;

        move |outcome_view, network_config| {
            match outcome_view.transaction {
                near_primitives::views::TransactionEnvelopeView::Signed(ref outcome_view_signed_tx) => {
                    let ft_transfer_call = outcome_view_signed_tx.actions.iter().find_map(|action| {
                        if let near_primitives::views::ActionView::FunctionCall {
                            method_name, args, ..
                        } = action
                            && method_name == "ft_transfer_call"
                        {
                            serde_json::from_slice::<crate::types::ft_properties::FtTransferCall>(args)
                                .ok()
                        } else {
                            None
                        }
                    });
                    let receiver_callback_status = outcome_view
                        .receipts_outcome
                        .iter()
                        .find(|receipt| receipt.outcome.executor_id == receiver_account_id)
                        .map(|receipt| &receipt.outcome.status);
                    // A failure after the initial FT receipt may happen after its transfer was committed.
                    let initial_ft_transfer_failed = matches!(
                        &outcome_view.transaction_outcome.outcome.status,
                        near_primitives::views::ExecutionStatusView::Failure(_)
                    ) || outcome_view
                        .transaction_outcome
                        .outcome
                        .receipt_ids
                        .iter()
                        .filter_map(|receipt_id| {
                            outcome_view
                                .receipts_outcome
                                .iter()
                                .find(|receipt| receipt.id == *receipt_id)
                        })
                        .any(|receipt| {
                            receipt.outcome.executor_id == ft_contract_account_id
                                && matches!(
                                    &receipt.outcome.status,
                                    near_primitives::views::ExecutionStatusView::Failure(_)
                                )
                        });
                    let transferred_amount = match &outcome_view.status {
                        // The resolver's successful result reports the amount retained by the receiver.
                        // See NEP-141: https://github.com/near/NEPs/blob/master/neps/nep-0141.md?plain=1#L292-L331
                        near_primitives::views::FinalExecutionStatus::SuccessValue(return_value) => {
                            ft_transfer_call.as_ref().and_then(|ft_transfer_call| {
                                parse_ft_transfer_call_transferred_amount(
                                    return_value,
                                    ft_transfer_call.amount,
                                )
                            })
                        }
                        // Report zero only when the initial FT-contract execution failed; a later failure
                        // may occur after the transfer was committed, so its amount is unknown.
                        near_primitives::views::FinalExecutionStatus::Failure(_) => {
                            initial_ft_transfer_failed.then_some(0)
                        }
                        // The outcome is not final, so the transferred amount cannot yet be determined.
                        near_primitives::views::FinalExecutionStatus::NotStarted
                        | near_primitives::views::FinalExecutionStatus::Started => None,
                    };
                    let failure_reason = match &outcome_view.status {
                        near_primitives::views::FinalExecutionStatus::Failure(error) => {
                            Some(format!("{error:?}"))
                        }
                        near_primitives::views::FinalExecutionStatus::SuccessValue(_) => {
                            receiver_callback_status.and_then(|status| match status {
                                near_primitives::views::ExecutionStatusView::Failure(error) => {
                                    Some(format!("{error:?}"))
                                }
                                _ => None,
                            })
                        }
                        near_primitives::views::FinalExecutionStatus::NotStarted
                        | near_primitives::views::FinalExecutionStatus::Started => None,
                    };

                    let ft_metadata = selected_ft_metadata
                        .lock()
                        .map_err(|_| color_eyre::eyre::eyre!("Failed to read selected FT metadata"))?
                        .clone()
                        .ok_or_else(|| color_eyre::eyre::eyre!("Selected FT metadata is unavailable"))?;
                    let requested_amount = ft_transfer_call.as_ref().map(|ft_transfer_call| {
                        crate::types::ft_properties::FungibleToken::from_params_ft(
                            ft_transfer_call.amount,
                            ft_metadata.decimals,
                            ft_metadata.symbol.clone(),
                        )
                    });
                    let transfer_message = transfer_message(
                        &signer_account_id,
                        &receiver_account_id,
                        &ft_contract_account_id,
                        requested_amount.as_ref(),
                        transferred_amount,
                        &ft_metadata,
                        failure_reason.as_deref(),
                    )?;

                    if let crate::Verbosity::Quiet = verbosity {
                        return Ok(());
                    }
                    let remaining_balance_block_hash =
                        find_final_ft_transfer_receipt(outcome_view, &ft_contract_account_id)
                            .map(|receipt| receipt.block_hash);
                    let remaining_balance = remaining_balance_block_hash
                        .and_then(|block_hash| {
                            crate::commands::tokens::send_ft::get_ft_balance_for_account(
                                network_config,
                                &signer_account_id,
                                &ft_contract_account_id,
                                near_primitives::types::BlockId::Hash(block_hash).into(),
                            )
                            .ok()
                        })
                        .map(|balance| balance.to_string())
                        .unwrap_or_else(|| "N/A".to_string());

                    tracing_indicatif::suspend_tracing_indicatif(|| eprintln!(
                        "{transfer_message}\nRemaining balance: {remaining_balance}",
                    ));
                    Ok(())
                },
                near_primitives::views::TransactionEnvelopeView::Unsigned(ref _outcome_view_ecc_tx) => {
                    // TODO(vsavchyn-dev): Change to parsing ECC opaque bytes if we decide to
                    // convert standard actions to ECC ones.
                    Err(color_eyre::eyre::eyre!("Error: Unexpected external contract call outcome for a signed transaction."))
                }
            }
        }
    });

    Ok(crate::commands::ActionContext {
        global_context: previous_context.global_context,
        interacting_with_account_ids: vec![
            previous_context.ft_contract_account_id,
            previous_context.signer_account_id,
            previous_context.receiver_account_id,
        ],
        get_prepopulated_transaction_after_getting_network_callback,
        on_before_signing_callback: std::sync::Arc::new(
            |_prepopulated_unsigned_transaction, _network_config| Ok(()),
        ),
        on_before_sending_transaction_callback: std::sync::Arc::new(
            |_signed_transaction, _network_config| Ok(String::new()),
        ),
        on_after_sending_transaction_callback,
        sign_as_delegate_action: false,
        suppress_function_return_value: true,
        on_sending_delegate_action_callback: None,
    })
}

fn find_final_ft_transfer_receipt<'a>(
    outcome_view: &'a near_primitives::views::FinalExecutionOutcomeView,
    ft_contract_account_id: &near_primitives::types::AccountId,
) -> Option<&'a near_primitives::views::ExecutionOutcomeWithIdView> {
    let near_primitives::views::ExecutionStatusView::SuccessReceiptId(first_receipt_id) =
        &outcome_view.transaction_outcome.outcome.status
    else {
        return None;
    };
    let mut receipt_id = *first_receipt_id;
    let mut visited_receipt_ids = Vec::new();

    loop {
        if visited_receipt_ids.contains(&receipt_id) {
            return None;
        }
        visited_receipt_ids.push(receipt_id);

        let receipt = outcome_view
            .receipts_outcome
            .iter()
            .find(|receipt| receipt.id == receipt_id)?;

        match &receipt.outcome.status {
            near_primitives::views::ExecutionStatusView::SuccessReceiptId(next_receipt_id) => {
                receipt_id = *next_receipt_id;
            }
            near_primitives::views::ExecutionStatusView::SuccessValue(value)
                if receipt.outcome.executor_id == *ft_contract_account_id
                    && matches!(
                        &outcome_view.status,
                        near_primitives::views::FinalExecutionStatus::SuccessValue(final_value)
                            if final_value == value
                    ) =>
            {
                return Some(receipt);
            }
            near_primitives::views::ExecutionStatusView::Failure(error)
                if receipt.outcome.executor_id == *ft_contract_account_id
                    && matches!(
                        &outcome_view.status,
                        near_primitives::views::FinalExecutionStatus::Failure(final_error)
                            if final_error == error
                    ) =>
            {
                return Some(receipt);
            }
            near_primitives::views::ExecutionStatusView::Unknown
            | near_primitives::views::ExecutionStatusView::Failure(_)
            | near_primitives::views::ExecutionStatusView::SuccessValue(_) => return None,
        }
    }
}

fn transfer_message(
    signer_account_id: &near_primitives::types::AccountId,
    receiver_account_id: &near_primitives::types::AccountId,
    ft_contract_account_id: &near_primitives::types::AccountId,
    requested_amount: Option<&crate::types::ft_properties::FungibleToken>,
    transferred_amount: Option<u128>,
    ft_metadata: &crate::types::ft_properties::FtMetadata,
    failure_reason: Option<&str>,
) -> color_eyre::eyre::Result<String> {
    match transferred_amount {
        Some(amount)
            if let Some(requested_amount) = requested_amount
                && amount > 0
                && amount < requested_amount.amount() =>
        {
            let transferred_amount = crate::types::ft_properties::FungibleToken::from_params_ft(
                amount,
                ft_metadata.decimals,
                ft_metadata.symbol.clone(),
            );
            let returned_amount = crate::types::ft_properties::FungibleToken::from_params_ft(
                requested_amount.amount() - amount,
                ft_metadata.decimals,
                ft_metadata.symbol.clone(),
            );
            Ok(format!(
                "<{signer_account_id}> has transferred {transferred_amount} of the requested {requested_amount} (FT-contract: {ft_contract_account_id}) to <{receiver_account_id}>; {returned_amount} was returned to the sender."
            ))
        }
        Some(amount) if amount > 0 => {
            let transferred_amount = crate::types::ft_properties::FungibleToken::from_params_ft(
                amount,
                ft_metadata.decimals,
                ft_metadata.symbol.clone(),
            );
            Ok(format!(
                "<{signer_account_id}> has successfully transferred {transferred_amount} (FT-contract: {ft_contract_account_id}) to <{receiver_account_id}>."
            ))
        }
        Some(_) => Err(color_eyre::eyre::eyre!(
            "{}",
            failure_reason.unwrap_or("The full amount was returned to the sender.")
        )),
        None => {
            let failure_reason = failure_reason
                .map(|reason| format!(" Reason: {reason}"))
                .unwrap_or_default();
            match requested_amount {
                Some(requested_amount) => Ok(format!(
                    "<{signer_account_id}> could not determine the transferred amount of {requested_amount} (FT-contract: {ft_contract_account_id}) to <{receiver_account_id}>.{failure_reason}"
                )),
                None => Ok(format!(
                    "<{signer_account_id}> could not determine the transferred amount (FT-contract: {ft_contract_account_id}) to <{receiver_account_id}>.{failure_reason}"
                )),
            }
        }
    }
}

fn parse_ft_transfer_call_transferred_amount(
    resolver_return_value: &[u8],
    requested_amount: u128,
) -> Option<u128> {
    // ft_resolve_transfer returns the amount kept by the receiver; ft_on_transfer returns the unused amount.
    let transferred_amount = serde_json::from_slice::<String>(resolver_return_value)
        .ok()?
        .parse::<u128>()
        .ok()?;
    (transferred_amount <= requested_amount).then_some(transferred_amount)
}

#[cfg(test)]
mod tests {
    use super::{
        find_final_ft_transfer_receipt, parse_ft_transfer_call_transferred_amount, transfer_message,
    };
    use near_primitives::{
        hash::CryptoHash,
        views::{
            ExecutionMetadataView, ExecutionOutcomeView, ExecutionOutcomeWithIdView,
            ExecutionStatusView, FinalExecutionOutcomeView, FinalExecutionStatus,
            SignedTransactionView, TransactionEnvelopeView,
        },
    };

    fn receipt(
        id: CryptoHash,
        executor_id: &str,
        status: ExecutionStatusView,
        receipt_ids: Vec<CryptoHash>,
        block_hash: CryptoHash,
    ) -> ExecutionOutcomeWithIdView {
        ExecutionOutcomeWithIdView {
            proof: Vec::new(),
            block_hash,
            id,
            outcome: ExecutionOutcomeView {
                logs: Vec::new(),
                receipt_ids,
                gas_burnt: near_primitives::types::Gas::ZERO,
                tokens_burnt: near_token::NearToken::ZERO,
                executor_id: executor_id.parse().unwrap(),
                status,
                metadata: ExecutionMetadataView {
                    version: 1,
                    gas_profile: None,
                    contracts: None,
                },
            },
        }
    }

    fn outcome_view(
        root_id: CryptoHash,
        receipts_outcome: Vec<ExecutionOutcomeWithIdView>,
        status: FinalExecutionStatus,
    ) -> FinalExecutionOutcomeView {
        let transaction_id = CryptoHash::hash_bytes(b"transaction");
        FinalExecutionOutcomeView {
            status,
            transaction: TransactionEnvelopeView::Signed(SignedTransactionView {
                signer_id: "sender.testnet".parse().unwrap(),
                public_key: near_crypto::PublicKey::empty(near_crypto::KeyType::ED25519),
                nonce: 1,
                receiver_id: "token.testnet".parse().unwrap(),
                actions: Vec::new(),
                _priority_fee: 0,
                signature: near_crypto::Signature::empty(near_crypto::KeyType::ED25519),
                hash: transaction_id,
                nonce_index: None,
                nonce_mode: None,
            }),
            transaction_outcome: receipt(
                transaction_id,
                "sender.testnet",
                ExecutionStatusView::SuccessReceiptId(root_id),
                vec![root_id],
                CryptoHash::default(),
            ),
            receipts_outcome,
        }
    }

    #[test]
    fn finds_ft_resolution_receipt_through_returned_receipt_id() {
        let ft_contract_id = "token.testnet".parse().unwrap();
        let root_id = CryptoHash::hash_bytes(b"root");
        let decoy_id = CryptoHash::hash_bytes(b"decoy");
        let resolver_id = CryptoHash::hash_bytes(b"resolver");
        let decoy_block_hash = CryptoHash::hash_bytes(b"decoy block");
        let resolver_block_hash = CryptoHash::hash_bytes(b"resolver block");
        let return_value = br#""50""#.to_vec();
        let receipts = vec![
            receipt(
                root_id,
                "token.testnet",
                ExecutionStatusView::SuccessReceiptId(resolver_id),
                vec![decoy_id, resolver_id],
                CryptoHash::default(),
            ),
            receipt(
                decoy_id,
                "token.testnet",
                ExecutionStatusView::SuccessValue(return_value.clone()),
                Vec::new(),
                decoy_block_hash,
            ),
            receipt(
                resolver_id,
                "token.testnet",
                ExecutionStatusView::SuccessValue(return_value.clone()),
                Vec::new(),
                resolver_block_hash,
            ),
        ];
        let outcome_view = outcome_view(
            root_id,
            receipts,
            FinalExecutionStatus::SuccessValue(return_value),
        );
        let final_receipt = find_final_ft_transfer_receipt(&outcome_view, &ft_contract_id).unwrap();

        assert_eq!(final_receipt.id, resolver_id);
        assert_eq!(final_receipt.block_hash, resolver_block_hash);
    }

    fn transfer_message_for_test(
        requested_amount: Option<u128>,
        transferred_amount: Option<u128>,
        failure_reason: Option<&str>,
    ) -> color_eyre::eyre::Result<String> {
        let signer_account_id = "sender.testnet".parse().unwrap();
        let receiver_account_id = "receiver.testnet".parse().unwrap();
        let ft_contract_account_id = "token.testnet".parse().unwrap();
        let requested_amount = requested_amount.map(|amount| {
            crate::types::ft_properties::FungibleToken::from_params_ft(amount, 2, "TOK".to_string())
        });
        let ft_metadata = crate::types::ft_properties::FtMetadata {
            symbol: "TOK".to_string(),
            decimals: 2,
        };

        transfer_message(
            &signer_account_id,
            &receiver_account_id,
            &ft_contract_account_id,
            requested_amount.as_ref(),
            transferred_amount,
            &ft_metadata,
            failure_reason,
        )
    }

    #[test]
    fn formats_partial_transfer_message() {
        assert_eq!(
            transfer_message_for_test(Some(100), Some(25), None).unwrap(),
            "<sender.testnet> has transferred 0.25 TOK of the requested 1 TOK (FT-contract: token.testnet) to <receiver.testnet>; 0.75 TOK was returned to the sender."
        );
    }

    #[test]
    fn formats_successful_transfer_message() {
        assert_eq!(
            transfer_message_for_test(Some(100), Some(100), None).unwrap(),
            "<sender.testnet> has successfully transferred 1 TOK (FT-contract: token.testnet) to <receiver.testnet>."
        );
    }

    #[test]
    fn full_refund_returns_an_error_with_failure_reason() {
        assert_eq!(
            transfer_message_for_test(Some(100), Some(0), Some("receiver failed"))
                .unwrap_err()
                .to_string(),
            "receiver failed"
        );
    }

    #[test]
    fn full_refund_without_failure_reason_returns_a_short_error() {
        assert_eq!(
            transfer_message_for_test(Some(100), Some(0), None)
                .unwrap_err()
                .to_string(),
            "The full amount was returned to the sender."
        );
    }

    #[test]
    fn unknown_transfer_amount_message_includes_failure_reason() {
        assert_eq!(
            transfer_message_for_test(Some(100), None, Some("resolver failed")).unwrap(),
            "<sender.testnet> could not determine the transferred amount of 1 TOK (FT-contract: token.testnet) to <receiver.testnet>. Reason: resolver failed"
        );
    }

    #[test]
    fn parses_transferred_amount_from_resolver_result() {
        assert_eq!(
            parse_ft_transfer_call_transferred_amount(br#""25""#, 100),
            Some(25)
        );
    }

    #[test]
    fn returns_zero_when_resolver_reports_a_full_refund() {
        assert_eq!(
            parse_ft_transfer_call_transferred_amount(br#""0""#, 100),
            Some(0)
        );
    }

    #[test]
    fn returns_requested_amount_when_resolver_reports_full_acceptance() {
        assert_eq!(
            parse_ft_transfer_call_transferred_amount(br#""100""#, 100),
            Some(100)
        );
    }

    #[test]
    fn rejects_invalid_or_inconsistent_resolver_results() {
        assert_eq!(parse_ft_transfer_call_transferred_amount(b"", 100), None);
        assert_eq!(
            parse_ft_transfer_call_transferred_amount(br#""not-a-number""#, 100),
            None
        );
        assert_eq!(
            parse_ft_transfer_call_transferred_amount(br#""101""#, 100),
            None
        );
    }
}
