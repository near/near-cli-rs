use inquire::CustomType;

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
    memo: FtTransferParams,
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
#[interactive_clap(output_context = FtTransferParamsContext)]
pub struct FtTransferParams {
    /// Enter a memo for transfer (optional):
    memo: String,
    #[interactive_clap(long = "prepaid-gas")]
    #[interactive_clap(skip_interactive_input)]
    gas: Option<crate::common::NearGas>,
    #[interactive_clap(long = "attached-deposit")]
    #[interactive_clap(skip_interactive_input)]
    deposit: Option<crate::types::near_token::NearToken>,
    #[interactive_clap(named_arg)]
    /// Select network
    network_config: crate::network_for_transaction::NetworkForTransactionArgs,
}

#[derive(Clone)]
pub struct FtTransferParamsContext(crate::commands::ActionContext);

impl FtTransferParamsContext {
    pub fn from_previous_context(
        previous_context: AmountFtContext,
        scope: &<FtTransferParams as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        let get_prepopulated_transaction_after_getting_network_callback: crate::commands::GetPrepopulatedTransactionAfterGettingNetworkCallback =
            std::sync::Arc::new({
                let signer_account_id = previous_context.signer_account_id.clone();
                let ft_contract_account_id = previous_context.ft_contract.ft_contract_account_id.clone();
                let receiver_account_id = previous_context.receiver_account_id.clone();
                let ft_transfer_amount = previous_context.ft_transfer_amount.clone();
                let memo = scope.memo.trim().to_string();
                let gas = scope.gas.unwrap_or(near_gas::NearGas::from_tgas(100));
                let deposit = scope.deposit.unwrap_or(crate::types::near_token::NearToken::from_yoctonear(1));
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

                    let amount_ft = match &ft_transfer_amount {
                        crate::types::ft_properties::FungibleTokenTransferAmount::ExactAmount(ft) => {
                            let metadata = if previous_context.global_context.offline {
                                previous_context.ft_contract.ft_metadata.clone()
                            } else {
                                crate::types::ft_properties::params_ft_metadata(
                                    ft_contract_account_id.clone(),
                                    network_config,
                                    near_primitives::types::Finality::Final.into(),
                                )?
                            };
                            ft.normalize(&metadata)?
                        }
                        crate::types::ft_properties::FungibleTokenTransferAmount::MaxAmount => {
                            if previous_context.global_context.offline {
                                return Err(color_eyre::Report::msg(
                            "It is not possible to calculate the full amount of fungible tokens in your account offline."
                                ));
                            }
                            super::get_ft_balance_for_account(
                                network_config,
                                &signer_account_id,
                                &ft_contract_account_id,
                                near_primitives::types::Finality::Final.into()
                            )?
                        }
                    };

                    super::get_prepopulated_transaction(
                        previous_context.global_context.offline,
                        network_config,
                        &ft_contract_account_id,
                        &receiver_account_id,
                        &signer_account_id,
                        &amount_ft,
                        &memo,
                        deposit,
                        gas
                    )
                }
            });

        let on_after_sending_transaction_callback: crate::transaction_signature_options::OnAfterSendingTransactionCallback = std::sync::Arc::new({
            let signer_account_id = previous_context.signer_account_id.clone();
            let ft_contract_account_id = previous_context.ft_contract.ft_contract_account_id.clone();
            let receiver_account_id = previous_context.receiver_account_id.clone();
            let verbosity = previous_context.global_context.verbosity;

            move |outcome_view, network_config| {
                if let near_primitives::views::FinalExecutionStatus::SuccessValue(_) = outcome_view.status {
                    match outcome_view.transaction {
                        near_primitives::views::TransactionEnvelopeView::Signed(ref signed_transaction_view) => {
                            for action in signed_transaction_view.actions.clone() {
                                if let near_primitives::views::ActionView::FunctionCall { method_name: _, args, gas: _, deposit: _ } = action
                                    && let Ok(ft_transfer) = serde_json::from_slice::<crate::types::ft_properties::FtTransfer>(&args)
                                        && let Ok(ft_balance) = super::get_ft_balance_for_account(
                                            network_config,
                                            &signer_account_id,
                                            &ft_contract_account_id,
                                            near_primitives::types::BlockId::Hash(outcome_view.receipts_outcome.last().expect("FT transfer should have at least one receipt outcome, but none was received").block_hash).into()
                                        ) {
                                            let ft_transfer_amount = crate::types::ft_properties::FungibleToken::from_params_ft(
                                                ft_transfer.amount,
                                                ft_balance.decimals(),
                                                ft_balance.symbol().to_string()
                                            );
                                            if let crate::Verbosity::Interactive | crate::Verbosity::TeachMe = verbosity {
                                                tracing_indicatif::suspend_tracing_indicatif(|| eprintln!(
                                                    "<{signer_account_id}> has successfully transferred {ft_transfer_amount} (FT-contract: {ft_contract_account_id}) to <{receiver_account_id}>.\nRemaining balance: {ft_balance}",
                                                ));
                                            }
                                            return Ok(());
                                        }
                            }
                            if let crate::Verbosity::Interactive | crate::Verbosity::TeachMe = verbosity {
                                tracing_indicatif::suspend_tracing_indicatif(|| eprintln!(
                                    "<{signer_account_id}> has successfully transferred fungible tokens (FT-contract: {ft_contract_account_id}) to <{receiver_account_id}>.",
                                ));
                            }
                            return Ok(());
                        },
                        near_primitives::views::TransactionEnvelopeView::Unsigned(ref _ecc_transaction_view) => {
                            // TODO(vsavchyn-dev): Change to parsing ECC opaque bytes if we decide to
                            // convert standard actions to ECC ones.
                            return Err(color_eyre::eyre::eyre!("Error: Unexpected external contract call outcome for a signed transaction."));
                        },
                    }
                }
                Ok(())
            }
        });

        Ok(Self(crate::commands::ActionContext {
            global_context: previous_context.global_context,
            interacting_with_account_ids: vec![
                previous_context.ft_contract.ft_contract_account_id,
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
            suppress_function_return_value: false,
            on_sending_delegate_action_callback: None,
        }))
    }
}

impl From<FtTransferParamsContext> for crate::commands::ActionContext {
    fn from(item: FtTransferParamsContext) -> Self {
        item.0
    }
}
