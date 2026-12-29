use color_eyre::eyre::{ContextCompat, WrapErr};
use color_eyre::owo_colors::OwoColorize;
use inquire::{Confirm, CustomType};
use strum::{EnumDiscriminants, EnumIter, EnumMessage};
use tracing_indicatif::span_ext::IndicatifSpanExt;

use crate::common::{JsonRpcClientExt, RpcQueryResponseExt};

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = crate::GlobalContext)]
#[interactive_clap(output_context = ExternalCallContext)]
pub struct ExternalCall {
    #[interactive_clap(skip_default_input_arg)]
    /// What is the contract account ID?
    contract_account_id: crate::types::account_id::AccountId,
    #[interactive_clap(subargs)]
    /// Enter the payload
    payload: Payload,
}

#[derive(Clone)]
pub struct ExternalCallContext {
    global_context: crate::GlobalContext,
    contract_account_id: near_primitives::types::AccountId,
}

impl ExternalCallContext {
    pub fn from_previous_context(
        previous_context: crate::GlobalContext,
        scope: &<ExternalCall as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        Ok(Self {
            global_context: previous_context,
            contract_account_id: scope.contract_account_id.clone().into(),
        })
    }
}

impl ExternalCall {
    pub fn input_contract_account_id(
        context: &crate::GlobalContext,
    ) -> color_eyre::eyre::Result<Option<crate::types::account_id::AccountId>> {
        crate::common::input_non_signer_account_id_from_used_account_list(
            &context.config.credentials_home_dir,
            "What is the contract account ID?",
        )
    }
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = ExternalCallContext)]
#[interactive_clap(output_context = PayloadContext)]
pub struct Payload {
    #[interactive_clap(value_enum)]
    #[interactive_clap(skip_default_input_arg)]
    /// How do you want to pass the payload?
    payload_type: super::call_function_args_type::FunctionArgsType,
    /// Enter the payload (the input of `__external_call`):
    payload: String,
    #[interactive_clap(long)]
    #[interactive_clap(skip_default_input_arg)]
    /// The state init of an uninitialized universal account (borsh-serialized, base64-encoded)
    state_init: Option<crate::types::base64_bytes::Base64Bytes>,
    #[interactive_clap(named_arg)]
    /// Select network
    network_config: Network,
}

#[derive(Clone)]
pub struct PayloadContext {
    global_context: crate::GlobalContext,
    external_call: near_primitives::transaction::EccTransaction,
}

impl PayloadContext {
    pub fn from_previous_context(
        previous_context: ExternalCallContext,
        scope: &<Payload as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        let payload = super::call_function_args_type::function_args(
            scope.payload.clone(),
            scope.payload_type.clone(),
        )?;
        let state_init = scope
            .state_init
            .clone()
            .map(|state_init| {
                checked_state_init(
                    state_init.into_bytes(),
                    &previous_context.contract_account_id,
                )
            })
            .transpose()?;
        Ok(Self {
            global_context: previous_context.global_context,
            external_call: near_primitives::transaction::EccTransaction::new_with_state_init(
                previous_context.contract_account_id,
                payload,
                state_init,
            ),
        })
    }
}

impl Payload {
    fn input_payload_type(
        _context: &ExternalCallContext,
    ) -> color_eyre::eyre::Result<Option<super::call_function_args_type::FunctionArgsType>> {
        super::call_function_args_type::input_function_args_type()
    }

    fn input_state_init(
        context: &ExternalCallContext,
    ) -> color_eyre::eyre::Result<Option<crate::types::base64_bytes::Base64Bytes>> {
        use std::io::IsTerminal;
        if context.contract_account_id.get_account_type()
            != near_primitives::account::id::AccountType::UniversalAccount
            || !std::io::stdin().is_terminal()
        {
            return Ok(None);
        }
        if !Confirm::new(
            "Does the call carry the state init of this universal account (needed while the account is uninitialized)?",
        )
        .with_default(false)
        .prompt()?
        {
            return Ok(None);
        }
        Ok(Some(
            CustomType::<crate::types::base64_bytes::Base64Bytes>::new(
                "Enter the state init (borsh-serialized, base64-encoded):",
            )
            .prompt()?,
        ))
    }
}

fn checked_state_init(
    bytes: Vec<u8>,
    contract_account_id: &near_primitives::types::AccountId,
) -> color_eyre::eyre::Result<near_primitives::universal_state_init::RawStateInit> {
    let state_init = near_primitives::universal_state_init::RawStateInit(bytes);
    near_primitives::universal_state_init::UniversalStateInit::from_raw_strict(&state_init)
        .map_err(|err| color_eyre::eyre::eyre!("The state init does not decode: {err:?}"))?;
    let derived_account_id = near_primitives::utils::derive_universal_account_id(&state_init);
    if &derived_account_id != contract_account_id {
        return Err(color_eyre::eyre::eyre!(
            "The state init belongs to universal account <{derived_account_id}>, not to <{contract_account_id}>."
        ));
    }
    Ok(state_init)
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = PayloadContext)]
#[interactive_clap(output_context = NetworkContext)]
pub struct Network {
    /// What is the name of the network?
    #[interactive_clap(skip_default_input_arg)]
    network_name: String,
    #[interactive_clap(subcommand)]
    submit: Submit,
}

#[derive(Clone)]
pub struct NetworkContext {
    global_context: crate::GlobalContext,
    external_call: near_primitives::transaction::EccTransaction,
    network_config: crate::config::NetworkConfig,
}

impl NetworkContext {
    pub fn from_previous_context(
        previous_context: PayloadContext,
        scope: &<Network as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        let network_config = previous_context
            .global_context
            .config
            .network_connection
            .get(&scope.network_name)
            .wrap_err("Failed to get network config!")?
            .clone();
        Ok(Self {
            global_context: previous_context.global_context,
            external_call: previous_context.external_call,
            network_config,
        })
    }
}

impl Network {
    fn input_network_name(context: &PayloadContext) -> color_eyre::eyre::Result<Option<String>> {
        crate::common::input_network_name(
            &context.global_context.config,
            &[context.external_call.contract_id().clone()],
        )
    }
}

#[derive(Debug, EnumDiscriminants, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(context = NetworkContext)]
#[strum_discriminants(derive(EnumMessage, EnumIter))]
/// How would you like to proceed?
pub enum Submit {
    #[strum_discriminants(strum(
        message = "send     - Dry-run the external call, then send it to the network"
    ))]
    /// Dry-run the external call, then send it to the network
    Send(Send),
    #[strum_discriminants(strum(
        message = "display  - Print the external call (serialized as base64) without sending it"
    ))]
    /// Print the external call (serialized as base64) without sending it
    Display(Display),
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = NetworkContext)]
#[interactive_clap(output_context = SendContext)]
pub struct Send {
    /// Wait until the external call reaches a specific execution status before returning (default: final)
    #[interactive_clap(long)]
    #[interactive_clap(skip_interactive_input)]
    wait_until: Option<crate::types::tx_execution_status::TxExecutionStatus>,
}

#[derive(Debug, Clone)]
pub struct SendContext;

impl SendContext {
    pub fn from_previous_context(
        previous_context: NetworkContext,
        scope: &<Send as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        if previous_context.global_context.offline {
            return Err(color_eyre::eyre::eyre!(
                "Cannot send an external call in offline mode. Please use 'display' instead."
            ));
        }
        let wait_until: near_primitives::views::TxExecutionStatus = scope
            .wait_until
            .clone()
            .or_else(|| previous_context.network_config.tx_wait_until.clone())
            .map(Into::into)
            .unwrap_or(near_primitives::views::TxExecutionStatus::Final);

        dry_run_external_call(
            &previous_context.network_config,
            &previous_context.external_call,
        )?;

        if let Some(transaction_info) = send_external_call(
            &previous_context.network_config,
            &previous_context.external_call,
            wait_until,
        )? {
            crate::common::print_transaction_status(
                &transaction_info,
                &previous_context.network_config,
                previous_context.global_context.verbosity,
                false,
            )?;
        }
        Ok(Self)
    }
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = NetworkContext)]
#[interactive_clap(output_context = DisplayContext)]
pub struct Display;

#[derive(Debug, Clone)]
pub struct DisplayContext;

impl DisplayContext {
    pub fn from_previous_context(
        previous_context: NetworkContext,
        _scope: &<Display as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        let external_call_base64 = near_primitives::serialize::to_base64(
            &borsh::to_vec(&previous_context.external_call)
                .wrap_err("Failed to serialize the external call")?,
        );
        if let crate::Verbosity::Quiet = previous_context.global_context.verbosity {
            println!("{external_call_base64}");
            return Ok(Self);
        }
        eprintln!("\nExternal call (serialized as base64):");
        println!("{external_call_base64}");
        eprintln!(
            "\nSend it with the `send_tx` JSON RPC method, in the `external_call_base64` field. It is not signed, so anyone can send it. Dry-run it first with a view call of `{}` on <{}>.\n",
            near_primitives::transaction::ECC_METHOD_NAME,
            previous_context.external_call.contract_id(),
        );
        Ok(Self)
    }
}

#[tracing::instrument(name = "Dry-running the external call", skip_all)]
fn dry_run_external_call(
    network_config: &crate::config::NetworkConfig,
    external_call: &near_primitives::transaction::EccTransaction,
) -> crate::CliResult {
    let contract_id = external_call.contract_id();
    tracing::Span::current().pb_set_message(&format!("on <{contract_id}> ..."));
    tracing::info!(target: "near_teach_me", "Dry-running the external call on <{contract_id}> ...");

    let request = near_jsonrpc_client::methods::query::RpcQueryRequest {
        block_reference: near_primitives::types::Finality::None.into(),
        request: near_primitives::views::QueryRequest::CallFunction {
            account_id: contract_id.clone(),
            method_name: near_primitives::transaction::ECC_METHOD_NAME.to_string(),
            args: near_primitives::types::FunctionArgs::from(external_call.payload().to_vec()),
            state_init: external_call
                .state_init()
                .cloned()
                .map(near_primitives::views::StateInitView::Universal),
        },
    };
    tracing::info!(
        target: "near_teach_me",
        parent: &tracing::Span::none(),
        "I am making HTTP call to NEAR JSON RPC to run `{}` on <{}> as a view call, which runs the external call the way the chunk producer will before it includes the call, learn more https://github.com/near/NEPs/pull/667",
        near_primitives::transaction::ECC_METHOD_NAME,
        contract_id
    );

    match network_config.json_rpc_client().blocking_call(request) {
        Ok(response) => {
            crate::common::teach_me_call_response(&response);
            let call_result = response.call_result()?;
            if !call_result.logs.is_empty() {
                tracing::info!(
                    parent: &tracing::Span::none(),
                    "Dry run logs:{}",
                    crate::common::indent_payload(&format!(
                        "\n{}\n ",
                        call_result.logs.join("\n")
                    ))
                );
            }
            tracing::info!(
                parent: &tracing::Span::none(),
                "The contract accepts the external call in a dry run."
            );
            Ok(())
        }
        Err(err) => match err.handler_error() {
            Some(near_jsonrpc_primitives::types::query::RpcQueryError::ExternalCallRefused {
                error,
                logs,
                ..
            }) => {
                if !logs.is_empty() {
                    tracing::info!(
                        parent: &tracing::Span::none(),
                        "Dry run logs:{}",
                        crate::common::indent_payload(&format!("\n{}\n ", logs.join("\n")))
                    );
                }
                Err(color_eyre::eyre::eyre!(
                    "The contract refused the external call in a dry run (EXTERNAL_CALL_REFUSED), so it was not sent:\n{}",
                    refusal_reason(error)
                ))
            }
            _ => Err(color_eyre::eyre::eyre!(err.to_string()).wrap_err(format!(
                "Failed to dry-run the external call on <{contract_id}> (network <{}>)",
                network_config.network_name
            ))),
        },
    }
}

fn refusal_reason(error: &near_primitives::errors::TxExecutionError) -> String {
    let result = match error {
        near_primitives::errors::TxExecutionError::ActionError(action_error) => {
            if let near_primitives::errors::ActionErrorKind::FunctionCallError(
                near_primitives::errors::FunctionCallError::ExecutionError(message),
            ) = &action_error.kind
            {
                return message.clone();
            }
            crate::common::convert_action_error_to_cli_result(action_error)
        }
        near_primitives::errors::TxExecutionError::InvalidTxError(invalid_tx_error) => {
            crate::common::convert_invalid_tx_error_to_cli_result(invalid_tx_error)
        }
    };
    match result {
        Err(report) => report.to_string(),
        Ok(()) => format!("{error:?}"),
    }
}

#[tracing::instrument(name = "Sending the external call via RPC", skip_all)]
fn send_external_call(
    network_config: &crate::config::NetworkConfig,
    external_call: &near_primitives::transaction::EccTransaction,
    wait_until: near_primitives::views::TxExecutionStatus,
) -> color_eyre::eyre::Result<Option<near_primitives::views::FinalExecutionOutcomeView>> {
    tracing::Span::current().pb_set_message(network_config.rpc_url.as_str());
    tracing::info!(target: "near_teach_me", "Sending the external call via RPC {}", network_config.rpc_url.as_str());

    let request = near_jsonrpc_client::methods::send_ecc::RpcSendExternalCallRequest {
        external_call: external_call.clone(),
        wait_until: wait_until.clone(),
    };
    tracing::info!(
        target: "near_teach_me",
        parent: &tracing::Span::none(),
        "I am making HTTP call to NEAR JSON RPC to send an external call, learn more https://docs.near.org/api/rpc/transactions#send-tx"
    );

    match network_config
        .json_rpc_client()
        .blocking_call(request)
        .inspect(crate::common::teach_me_call_response)
    {
        Ok(response) => {
            let transaction_info = response
                .final_execution_outcome
                .map(|outcome| outcome.into_outcome());
            if transaction_info.is_none() {
                eprintln!(
                    "\nExternal call sent (wait level: {wait_until:?}). Its transaction ID depends on the block that includes it, so it is not known yet."
                );
            }
            Ok(transaction_info)
        }
        Err(ref err) if let Some(status) = crate::common::pending_transaction_status(err) => {
            eprintln!(
                "\nExternal call included, but it is not final yet (reached: {:?}).",
                status.final_execution_status
            );
            if let Some(outcome) = &status.final_execution_outcome {
                print_transaction_id(
                    network_config,
                    outcome.clone().into_outcome().transaction_outcome.id,
                );
            }
            Ok(None)
        }
        Err(err) if is_timeout(&err) => Err(color_eyre::eyre::eyre!(
            "The node timed out waiting for the external call. The call was probably refused or dropped before inclusion: the dry run accepted it, but the chunk producer runs it again on newer state (for example, after another call used the same nonce). Dry-run it again to see why.\n{}",
            "Do not resend the same call blindly: if it was included after all, a resend can land as a second copy.".yellow()
        )),
        Err(err) => match err.handler_error() {
            Some(
                near_jsonrpc_client::methods::send_tx::RpcTransactionError::InvalidTransaction {
                    context,
                },
            ) => crate::common::convert_invalid_tx_error_to_cli_result(context).map(|()| None),
            _ => Err(color_eyre::eyre::eyre!(err.to_string())
                .wrap_err("Failed to send the external call")),
        },
    }
}

fn is_timeout(
    err: &near_jsonrpc_client::errors::JsonRpcError<
        near_jsonrpc_client::methods::send_tx::RpcTransactionError,
    >,
) -> bool {
    matches!(
        err,
        near_jsonrpc_client::errors::JsonRpcError::ServerError(
            near_jsonrpc_client::errors::JsonRpcServerError::ResponseStatusError(
                near_jsonrpc_client::errors::JsonRpcServerResponseStatusError::TimeoutError,
            ),
        )
    ) || matches!(
        err.handler_error(),
        Some(near_jsonrpc_client::methods::send_tx::RpcTransactionError::TimeoutError(_))
    )
}

fn print_transaction_id(
    network_config: &crate::config::NetworkConfig,
    transaction_id: near_primitives::hash::CryptoHash,
) {
    eprintln!("Transaction ID: {transaction_id}");
    eprintln!(
        "To see the transaction in the transaction explorer, please open this url in your browser:\n{}{}\n",
        network_config.explorer_transaction_url, transaction_id,
    );
}
