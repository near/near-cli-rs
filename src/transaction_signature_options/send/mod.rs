use color_eyre::owo_colors::OwoColorize;
use tracing_indicatif::span_ext::IndicatifSpanExt;

use crate::common::JsonRpcClientExt;

#[derive(Debug, Clone, interactive_clap_derive::InteractiveClap)]
#[interactive_clap(input_context = super::SubmitContext)]
#[interactive_clap(output_context = SendContext)]
pub struct Send {
    /// Wait until the transaction reaches a specific execution status before returning (default: final)
    #[interactive_clap(long)]
    #[interactive_clap(skip_interactive_input)]
    wait_until: Option<crate::types::tx_execution_status::TxExecutionStatus>,
}

#[derive(Debug, Clone)]
pub struct SendContext;

impl SendContext {
    #[tracing::instrument(name = "Sending transaction ...", skip_all)]
    pub fn from_previous_context(
        previous_context: super::SubmitContext,
        scope: &<Send as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        tracing::info!(target: "near_teach_me", "Sending transaction ...");

        if previous_context.global_context.offline {
            return Err(color_eyre::eyre::eyre!(
                "Cannot send transaction in offline mode. Please use 'save-to-file' or 'display' instead."
            ));
        }

        let wait_until: near_primitives::views::TxExecutionStatus = scope
            .wait_until
            .clone()
            .or_else(|| previous_context.network_config.tx_wait_until.clone())
            .map(|s| s.into())
            .unwrap_or(near_primitives::views::TxExecutionStatus::Final);

        let signed_transaction_or_signed_delegate_action = if let Some(pending) =
            previous_context.pending_universal_bootstrap
        {
            tracing::info!(
                parent: &tracing::Span::none(),
                "Account <{}> is not initialized yet. Broadcasting self-signed UniversalStateInit bootstrap transaction first...",
                pending.account_id
            );
            let Some(bootstrap_outcome) = sending_signed_transaction(
                &previous_context.network_config,
                &pending.bootstrap_transaction,
                near_primitives::views::TxExecutionStatus::Final,
            )?
            else {
                color_eyre::eyre::bail!(
                    "UniversalStateInit bootstrap transaction for <{}> has not finalized yet; the follow-up transaction was not sent.",
                    pending.account_id
                );
            };
            if let near_primitives::views::FinalExecutionStatus::Failure(tx_err) =
                &bootstrap_outcome.status
            {
                match tx_err {
                    near_primitives::errors::TxExecutionError::ActionError(action_error) => {
                        crate::common::convert_action_error_to_cli_result(action_error)?;
                    }
                    near_primitives::errors::TxExecutionError::InvalidTxError(invalid_tx_error) => {
                        crate::common::convert_invalid_tx_error_to_cli_result(invalid_tx_error)?;
                    }
                }
                color_eyre::eyre::bail!(
                    "UniversalStateInit bootstrap transaction for <{}> failed.",
                    pending.account_id
                );
            }
            if let crate::Verbosity::Interactive | crate::Verbosity::TeachMe =
                previous_context.global_context.verbosity
            {
                tracing_indicatif::suspend_tracing_indicatif(|| {
                    eprintln!(
                        "\nUniversal account <{}> initialized (Transaction ID: {}).",
                        pending.account_id, bootstrap_outcome.transaction_outcome.id
                    );
                });
            }
            (pending.sign_after_bootstrap_callback)(&previous_context.network_config)?
        } else {
            previous_context.signed_transaction_or_signed_delegate_action
        };

        let storage_message = (previous_context.on_before_sending_transaction_callback)(
            &signed_transaction_or_signed_delegate_action,
            &previous_context.network_config,
        )
        .map_err(color_eyre::Report::msg)?;

        // Returned after the storage message below, which has the new key or says where it was saved.
        let mut send_result = Ok(());
        match signed_transaction_or_signed_delegate_action {
            super::SignedTransactionOrSignedDelegateAction::SignedTransaction(
                signed_transaction,
            ) => {
                send_result = sending_signed_transaction(
                    &previous_context.network_config,
                    &signed_transaction,
                    wait_until,
                )
                .and_then(|transaction_info| {
                    let Some(transaction_info) = transaction_info else {
                        return Ok(());
                    };
                    crate::common::print_transaction_status(
                        &transaction_info,
                        &previous_context.network_config,
                        previous_context.global_context.verbosity,
                        previous_context.suppress_function_return_value,
                    )?;

                    (previous_context.on_after_sending_transaction_callback)(
                        &transaction_info,
                        &previous_context.network_config,
                    )
                    .map_err(color_eyre::Report::msg)
                });
            }
            super::SignedTransactionOrSignedDelegateAction::SignedDelegateAction(
                signed_delegate_action,
            ) if previous_context
                .on_sending_delegate_action_callback
                .is_some() =>
            {
                let callback = previous_context
                    .on_sending_delegate_action_callback
                    .unwrap();
                send_result = callback(signed_delegate_action, &previous_context.network_config);
            }
            super::SignedTransactionOrSignedDelegateAction::SignedDelegateAction(
                signed_delegate_action,
            ) if previous_context
                .network_config
                .meta_transaction_relayer_url
                .is_some() =>
            {
                send_result = sending_delegate_action(
                    signed_delegate_action,
                    previous_context.network_config
                        .meta_transaction_relayer_url
                        .expect("Internal error: Meta-transaction relayer URL must be Some() at this point"),
                )
                .map_err(|report| color_eyre::Report::msg(report))
                .and_then(print_relayer_response);
            }
            super::SignedTransactionOrSignedDelegateAction::SignedDelegateAction(..) => {
                // Fallback to `display` command when `meta_transaction_relayer_url` is not configured.
                let display_context = super::SubmitContext {
                    network_config: previous_context.network_config,
                    global_context: previous_context.global_context.clone(),
                    signed_transaction_or_signed_delegate_action,
                    pending_universal_bootstrap: None,
                    on_before_sending_transaction_callback: previous_context
                        .on_before_sending_transaction_callback,
                    on_after_sending_transaction_callback: previous_context
                        .on_after_sending_transaction_callback,
                    on_sending_delegate_action_callback: previous_context
                        .on_sending_delegate_action_callback,
                    suppress_function_return_value: previous_context.suppress_function_return_value,
                };
                super::display::DisplayContext::from_previous_context(
                    display_context,
                    &super::display::InteractiveClapContextScopeForDisplay {},
                )?;
            }
        }
        if let crate::Verbosity::Interactive | crate::Verbosity::TeachMe =
            previous_context.global_context.verbosity
        {
            tracing_indicatif::suspend_tracing_indicatif(|| eprintln!("{storage_message}"));
        }

        send_result.map(|()| Self)
    }
}

fn print_relayer_response(
    relayer_response: reqwest::blocking::Response,
) -> color_eyre::eyre::Result<()> {
    let status = relayer_response.status();
    if status.is_success() {
        let response_text = relayer_response.text().map_err(color_eyre::Report::msg)?;
        eprintln!("\nRelayer Response text: {response_text}");
        return Ok(());
    }
    let response_text = relayer_response
        .text()
        .unwrap_or_else(|err| format!("<failed to read the response: {err}>"));
    Err(color_eyre::eyre::eyre!(
        "The relayer request failed with status code: {status}\nRelayer Response text: {response_text}"
    ))
}

#[tracing::instrument(name = "Broadcasting transaction via RPC", skip_all)]
pub fn sending_signed_transaction(
    network_config: &crate::config::NetworkConfig,
    signed_transaction: &near_primitives::transaction::SignedTransaction,
    wait_until: near_primitives::views::TxExecutionStatus,
) -> color_eyre::Result<Option<near_primitives::views::FinalExecutionOutcomeView>> {
    tracing::Span::current().pb_set_message(network_config.rpc_url.as_str());
    tracing::info!(target: "near_teach_me", "Broadcasting transaction via RPC {}", network_config.rpc_url.as_str());

    let retries_number = 5;
    let mut retries = (1..=retries_number).rev();
    let transaction_info = loop {
        let request = near_jsonrpc_client::methods::send_tx::RpcSendTransactionRequest {
            signed_transaction: signed_transaction.clone(),
            wait_until: wait_until.clone(),
        };

        tracing::info!(
            target: "near_teach_me",
            parent: &tracing::Span::none(),
            "I am making HTTP call to NEAR JSON RPC to send a transaction, learn more https://docs.near.org/api/rpc/transactions#send-tx"
        );

        let transaction_info_result = network_config
            .json_rpc_client()
            .blocking_call(request)
            .inspect(crate::common::teach_me_call_response);
        match transaction_info_result {
            Ok(response) => {
                let transaction_info = response
                    .final_execution_outcome
                    .map(|outcome| outcome.into_outcome());
                if transaction_info.is_none() {
                    eprintln!("\nTransaction sent successfully (wait level: {wait_until:?}).");
                    print_transaction_id(network_config, signed_transaction.get_hash());
                }
                break transaction_info;
            }
            Err(ref err) if let Some(status) = crate::common::pending_transaction_status(err) => {
                eprintln!(
                    "\nTransaction sent, but it is not final yet (reached: {:?}).",
                    status.final_execution_status
                );
                print_transaction_id(network_config, signed_transaction.get_hash());
                break None;
            }
            Err(ref err) => match crate::common::rpc_transaction_error(err) {
                Ok(message) => {
                    if let Some(retries_left) = retries.next() {
                        sleep_before_retry(format!(
                            "{} (Previous attempt failed with error: `{}`. Will retry {} more times)",
                            network_config.rpc_url,
                            message.red(),
                            retries_left
                        ));
                    } else {
                        eprintln!("\nCould not confirm whether the transaction was included.");
                        print_transaction_id(network_config, signed_transaction.get_hash());
                        return Err(color_eyre::eyre::eyre!(err.to_string()));
                    }
                }
                Err(report) => return Err(color_eyre::Report::msg(report)),
            },
        };
    };

    Ok(transaction_info)
}

fn print_transaction_id(
    network_config: &crate::config::NetworkConfig,
    tx_hash: near_primitives::hash::CryptoHash,
) {
    eprintln!("Transaction ID: {tx_hash}");
    eprintln!(
        "To see the transaction in the transaction explorer, please open this url in your browser:\n{}{}\n",
        network_config.explorer_transaction_url, tx_hash,
    );
    eprintln!(
        "To check the transaction status, run:\n$ {} transaction view-status {tx_hash} network-config {}\n",
        crate::common::get_near_exec_path(),
        network_config.network_name,
    );
}

#[tracing::instrument(name = "Waiting 5 seconds before retrying", skip_all)]
pub fn sleep_before_retry(context_message: String) {
    tracing::Span::current().pb_set_message(&context_message);
    tracing::info!(target: "near_teach_me", "Waiting 5 seconds before retrying {context_message}");
    std::thread::sleep(std::time::Duration::from_secs(5));
}

#[tracing::instrument(name = "Broadcasting delegate action via a relayer url", skip_all)]
fn sending_delegate_action(
    signed_delegate_action: near_primitives::action::delegate::SignedDelegateAction,
    meta_transaction_relayer_url: url::Url,
) -> Result<reqwest::blocking::Response, reqwest::Error> {
    tracing::Span::current().pb_set_message(meta_transaction_relayer_url.as_str());
    tracing::info!(target: "near_teach_me", "Broadcasting delegate action via a relayer url {}", meta_transaction_relayer_url.as_str());

    let client = reqwest::blocking::Client::new();
    let request_payload = serde_json::json!({
        "signed_delegate_action": crate::types::signed_delegate_action::SignedDelegateActionAsBase64::from(
            signed_delegate_action
        ).to_string()
    });
    tracing::info!(
        target: "near_teach_me",
        parent: &tracing::Span::none(),
        "I am making HTTP call to NEAR JSON RPC to broadcast a transaction, learn more https://docs.near.org/concepts/abstraction/relayers"
    );
    tracing::info!(
        target: "near_teach_me",
        parent: &tracing::Span::none(),
        "HTTP POST {}",
        meta_transaction_relayer_url.as_str()
    );
    tracing::info!(
        target: "near_teach_me",
        parent: &tracing::Span::none(),
        "JSON Body:\n{}",
        crate::common::indent_payload(&format!("{request_payload:#}"))
    );

    let response = client
        .post(meta_transaction_relayer_url.clone())
        .json(&request_payload)
        .send()?;

    tracing::info!(
        target: "near_teach_me",
        parent: &tracing::Span::none(),
        "JSON RPC Response:\n{}",
        crate::common::indent_payload(&format!("{response:#?}"))
    );

    Ok(response)
}
