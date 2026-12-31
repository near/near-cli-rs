mod get_validator_list;
pub mod universal_state_init;

pub use get_validator_list::{
    RewardFeeFraction, StakingPoolInfo, ValidatorInfo, ValidatorStatus, get_validator_list,
    get_validators_info,
};
pub use universal_state_init::{
    build_key_only_universal_state_init, build_universal_state_init, derive_universal_account_id,
    parse_borsh_universal_state_init, parse_json_deterministic_state_init,
    parse_json_universal_state_init, warn_deprecated_deterministic_state_init,
};

use std::collections::{HashSet, VecDeque};
use std::convert::{TryFrom, TryInto};
use std::fs::OpenOptions;
use std::io::Write;
use std::str::FromStr;

use crate::types::partial_protocol_config::get_partial_protocol_config;
use color_eyre::eyre::{ContextCompat, WrapErr};
use color_eyre::owo_colors::OwoColorize;
use near_jsonrpc_client::errors::JsonRpcError;
use near_jsonrpc_primitives::types::query::RpcQueryError;
use near_primitives::action::{GlobalContractDeployMode, GlobalContractIdentifier};
use near_primitives::{hash::CryptoHash, types::BlockReference, views::AccessKeyPermissionView};
use prettytable::Table;
use rust_decimal::prelude::FromPrimitive;
use serde_with::{base64::Base64, serde_as};
use tracing_indicatif::span_ext::IndicatifSpanExt;
use tracing_indicatif::suspend_tracing_indicatif;

pub type CliResult = color_eyre::eyre::Result<()>;

/// A type alias was introduced to simplify the usage of `Result` with a boxed error type that was
/// necessary to fix `clippy::result_large_err` warning
pub type BoxedJsonRpcResult<T, E> = Result<T, Box<near_jsonrpc_client::errors::JsonRpcError<E>>>;

use inquire::{Select, Text};
use strum::IntoEnumIterator;

const FINAL_COMMAND_FILE_NAME: &str = "near-cli-rs-final-command.log";

pub fn get_near_exec_path() -> String {
    std::env::args()
        .next()
        .unwrap_or_else(|| "./near".to_owned())
}

#[derive(
    Debug,
    Clone,
    strum_macros::IntoStaticStr,
    strum_macros::EnumString,
    strum_macros::EnumVariantNames,
    smart_default::SmartDefault,
)]
#[strum(serialize_all = "snake_case")]
pub enum OutputFormat {
    #[default]
    Plaintext,
    Json,
}

impl std::fmt::Display for OutputFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OutputFormat::Plaintext => write!(f, "plaintext"),
            OutputFormat::Json => write!(f, "json"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct BlockHashAsBase58 {
    pub inner: near_primitives::hash::CryptoHash,
}

impl std::str::FromStr for BlockHashAsBase58 {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(Self {
            inner: bs58::decode(s)
                .into_vec()
                .map_err(|err| format!("base58 block hash sequence is invalid: {err}"))?
                .as_slice()
                .try_into()
                .map_err(|err| format!("block hash could not be collected: {err}"))?,
        })
    }
}

impl std::fmt::Display for BlockHashAsBase58 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "BlockHash {}", self.inner)
    }
}

pub use near_gas::NearGas;

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd)]
pub struct TransferAmount {
    amount: near_token::NearToken,
}

impl interactive_clap::ToCli for TransferAmount {
    type CliVariant = near_token::NearToken;
}

impl std::fmt::Display for TransferAmount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.amount)
    }
}

impl TransferAmount {
    pub fn from(
        amount: near_token::NearToken,
        account_transfer_allowance: &AccountTransferAllowance,
    ) -> color_eyre::eyre::Result<Self> {
        if amount <= account_transfer_allowance.transfer_allowance() {
            Ok(Self { amount })
        } else {
            Err(color_eyre::Report::msg(
                "the amount exceeds the transfer allowance",
            ))
        }
    }

    pub fn from_unchecked(amount: near_token::NearToken) -> Self {
        Self { amount }
    }

    pub fn as_yoctonear(&self) -> u128 {
        self.amount.as_yoctonear()
    }
}

impl From<TransferAmount> for near_token::NearToken {
    fn from(item: TransferAmount) -> Self {
        item.amount
    }
}

#[derive(Debug)]
pub struct AccountTransferAllowance {
    account_id: near_primitives::types::AccountId,
    account_liquid_balance: near_token::NearToken,
    account_locked_balance: near_token::NearToken,
    storage_stake: near_token::NearToken,
    pessimistic_transaction_fee: near_token::NearToken,
}

impl std::fmt::Display for AccountTransferAllowance {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            fmt,
            "{} account has {} available for transfer (the total balance is {}, but {} is locked for storage)",
            self.account_id,
            self.transfer_allowance(),
            self.account_liquid_balance,
            self.liquid_storage_stake(),
        )
    }
}

impl AccountTransferAllowance {
    pub fn liquid_storage_stake(&self) -> near_token::NearToken {
        self.storage_stake
            .saturating_sub(self.account_locked_balance)
    }

    pub fn transfer_allowance(&self) -> near_token::NearToken {
        self.account_liquid_balance
            .saturating_sub(self.liquid_storage_stake())
            .saturating_sub(self.pessimistic_transaction_fee)
    }
}

#[derive(Debug)]
pub enum AccountStateError<E> {
    JsonRpcError(near_jsonrpc_client::errors::JsonRpcError<E>),
    Cancel,
    Skip,
}

impl<E> std::fmt::Display for AccountStateError<E>
where
    E: std::fmt::Debug,
{
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::JsonRpcError(err) => write!(f, "{err:?}"),
            Self::Cancel => write!(f, "Operation was canceled by the user"),
            Self::Skip => write!(f, "Operation was skipped by the user"),
        }
    }
}

#[tracing::instrument(name = "Waiting 3 seconds before sending a request via RPC", skip_all)]
pub async fn sleep_after_error(additional_message_for_name: String) {
    tracing::Span::current().pb_set_message(&additional_message_for_name);
    tracing::info!(target: "near_teach_me", "Waiting 3 seconds before sending a request via RPC {additional_message_for_name}");
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
}

#[tracing::instrument(name = "Getting the transfer allowance for the account ...", skip_all)]
pub async fn get_account_transfer_allowance(
    network_config: &crate::config::NetworkConfig,
    account_id: near_primitives::types::AccountId,
    block_reference: BlockReference,
) -> color_eyre::eyre::Result<AccountTransferAllowance> {
    tracing::info!(target: "near_teach_me", "Getting the transfer allowance for the account ...");
    let account_state =
        get_account_state(network_config, &account_id, block_reference.clone()).await;
    let account_view = match account_state {
        Ok(account_view) => account_view,
        Err(near_jsonrpc_client::errors::JsonRpcError::ServerError(
            near_jsonrpc_client::errors::JsonRpcServerError::HandlerError(
                near_jsonrpc_primitives::types::query::RpcQueryError::UnknownAccount { .. },
            ),
        )) if account_id.get_account_type().is_implicit() => {
            return Ok(AccountTransferAllowance {
                account_id,
                account_liquid_balance: near_token::NearToken::ZERO,
                account_locked_balance: near_token::NearToken::ZERO,
                storage_stake: near_token::NearToken::ZERO,
                pessimistic_transaction_fee: near_token::NearToken::ZERO,
            });
        }
        Err(near_jsonrpc_client::errors::JsonRpcError::TransportError(err)) => {
            return color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
                "\nAccount information ({account_id}) cannot be fetched on <{}> network due to connectivity issue.\n{err}",
                network_config.network_name
            ));
        }
        Err(near_jsonrpc_client::errors::JsonRpcError::ServerError(err)) => {
            return color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
                "\nAccount information ({account_id}) cannot be fetched on <{}> network due to server error.\n{err}",
                network_config.network_name
            ));
        }
    };
    let storage_amount_per_byte =
        get_partial_protocol_config(&network_config.json_rpc_client(), &block_reference)
            .await?
            .runtime_config
            .storage_amount_per_byte;

    Ok(AccountTransferAllowance {
        account_id,
        account_liquid_balance: account_view.amount,
        account_locked_balance: account_view.locked,
        storage_stake: storage_amount_per_byte.saturating_mul(account_view.storage_usage.into()),
        // pessimistic_transaction_fee = 10^21 - this value is set temporarily
        // In the future, its value will be calculated by the function: fn tx_cost(...)
        // https://github.com/near/nearcore/blob/8a377fda0b4ce319385c463f1ae46e4b0b29dcd9/runtime/runtime/src/config.rs#L178-L232
        pessimistic_transaction_fee: near_token::NearToken::from_millinear(1),
    })
}

#[allow(clippy::result_large_err)]
#[tracing::instrument(name = "Account access key verification ...", skip_all)]
pub fn verify_account_access_key(
    account_id: near_primitives::types::AccountId,
    public_key: near_crypto::PublicKey,
    network_config: crate::config::NetworkConfig,
) -> color_eyre::eyre::Result<
    near_primitives::views::AccessKeyView,
    AccountStateError<near_jsonrpc_primitives::types::query::RpcQueryError>,
> {
    tracing::info!(target: "near_teach_me", "Account access key verification ...");
    loop {
        match network_config
            .json_rpc_client()
            .blocking_call_view_access_key(
                &account_id,
                &public_key,
                near_primitives::types::BlockReference::latest(),
            )
            .map_err(|err| *err)
        {
            Ok(rpc_query_response) => {
                if let near_jsonrpc_primitives::types::query::QueryResponseKind::AccessKey(result) =
                    rpc_query_response.kind
                {
                    return Ok(result);
                } else {
                    return Err(AccountStateError::JsonRpcError(near_jsonrpc_client::errors::JsonRpcError::TransportError(near_jsonrpc_client::errors::RpcTransportError::RecvError(
                        near_jsonrpc_client::errors::JsonRpcTransportRecvError::UnexpectedServerResponse(
                            Box::new(near_jsonrpc_primitives::message::Message::error(near_jsonrpc_primitives::errors::RpcError::parse_error("Transport error: unexpected server response".to_string())))
                        ),
                    ))));
                }
            }
            Err(
                err @ near_jsonrpc_client::errors::JsonRpcError::ServerError(
                    near_jsonrpc_client::errors::JsonRpcServerError::HandlerError(
                        near_jsonrpc_primitives::types::query::RpcQueryError::UnknownAccessKey {
                            ..
                        }
                        // A funded `0u` account has no keys until its state init runs;
                        // asking again won't change that.
                        | near_jsonrpc_primitives::types::query::RpcQueryError::UninitializedAccount {
                            ..
                        },
                    ),
                ),
            ) => {
                return Err(AccountStateError::JsonRpcError(err));
            }
            Err(near_jsonrpc_client::errors::JsonRpcError::TransportError(err)) => {
                let need_check_account = suspend_tracing_indicatif::<
                    _,
                    color_eyre::eyre::Result<bool>,
                >(|| {
                    need_check_account(format!(
                        "Account information ({account_id}) cannot be fetched on <{}> network due to connectivity issue.",
                        network_config.network_name
                    ))
                });
                if need_check_account.is_err() {
                    return Err(AccountStateError::Cancel);
                }
                if let Ok(false) = need_check_account {
                    return Err(AccountStateError::JsonRpcError(
                        near_jsonrpc_client::errors::JsonRpcError::TransportError(err),
                    ));
                }
            }
            Err(near_jsonrpc_client::errors::JsonRpcError::ServerError(err)) => {
                let need_check_account = suspend_tracing_indicatif::<
                    _,
                    color_eyre::eyre::Result<bool>,
                >(|| {
                    need_check_account(format!(
                        "Account information ({account_id}) cannot be fetched on <{}> network due to server error.",
                        network_config.network_name
                    ))
                });
                if need_check_account.is_err() {
                    return Err(AccountStateError::Cancel);
                }
                if let Ok(false) = need_check_account {
                    return Err(AccountStateError::JsonRpcError(
                        near_jsonrpc_client::errors::JsonRpcError::ServerError(err),
                    ));
                }
            }
        }
    }
}

#[tracing::instrument(name = "Checking the existence of the account ...", skip_all)]
pub fn is_account_exist(
    context: &crate::GlobalContext,
    account_id: near_primitives::types::AccountId,
) -> color_eyre::eyre::Result<bool> {
    tracing::info!(target: "near_teach_me", "Checking the existence of the account ...");
    loop {
        match find_network_where_account_exist(context, account_id.clone()) {
            Ok(network) => {
                if network.is_some() {
                    return Ok(true);
                } else {
                    return Ok(false);
                }
            }
            Err(err) => {
                tracing::warn!("{}", format!("{err}").red());
                let need_check_account =
                    suspend_tracing_indicatif::<_, color_eyre::eyre::Result<bool>>(|| {
                        need_check_account(format!(
                            "Failed to check account existence for {account_id}."
                        ))
                    });
                if !need_check_account.wrap_err_with(|| format!("{err}"))? {
                    return Ok(true);
                }
            }
        }
    }
}

#[tracing::instrument(name = "Searching for a network where an account exists for", skip_all)]
pub fn find_network_where_account_exist(
    context: &crate::GlobalContext,
    new_account_id: near_primitives::types::AccountId,
) -> color_eyre::eyre::Result<Option<crate::config::NetworkConfig>> {
    tracing::Span::current().pb_set_message(new_account_id.as_str());
    tracing::info!(target: "near_teach_me", "Searching for a network where an account exists for {new_account_id} ...");
    let networks: HashSet<String> = context
        .config
        .network_connection
        .iter()
        .map(|(_, network_config)| network_config.network_name.clone())
        .collect();
    if networks.is_empty() {
        return Err(color_eyre::eyre::eyre!(
            "No network connections are configured, so it's impossible to check the existence of the account."
        ));
    }
    let mut checked_networks: HashSet<String> = HashSet::new();
    let mut unknown_account_result: HashSet<String> = HashSet::new();
    for (_, network_config) in context.config.network_connection.iter() {
        if checked_networks.contains(&network_config.network_name) {
            continue;
        } else {
            checked_networks.insert(network_config.network_name.clone());
        }

        let result = tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(get_account_state(
                network_config,
                &new_account_id,
                near_primitives::types::BlockReference::latest(),
            ));

        match result {
            Ok(_) => return Ok(Some(network_config.clone())),
            Err(near_jsonrpc_client::errors::JsonRpcError::ServerError(
                near_jsonrpc_client::errors::JsonRpcServerError::HandlerError(
                    near_jsonrpc_primitives::types::query::RpcQueryError::UnknownAccount { .. },
                ),
            )) => {
                unknown_account_result.insert(network_config.network_name.clone());
            }
            Err(_err) => {
                checked_networks.remove(&network_config.network_name);
            }
        }
    }
    if networks == unknown_account_result {
        Ok(None)
    } else if unknown_account_result.is_empty() {
        let mut error_networks: Vec<String> = networks
            .difference(&unknown_account_result)
            .cloned()
            .collect();
        error_networks.sort();

        Err(color_eyre::eyre::eyre!(
            "Account information ({new_account_id}) cannot be fetched on the following networks due to errors: {}.",
            error_networks.join(", "),
        ))
    } else {
        let mut error_networks: Vec<String> = networks
            .difference(&unknown_account_result)
            .cloned()
            .collect();
        error_networks.sort();
        let mut unknown_vec: Vec<String> = unknown_account_result.iter().cloned().collect();
        unknown_vec.sort();

        Err(color_eyre::eyre::eyre!(
            "Account information ({new_account_id}) cannot be fetched on the following networks due to errors: {}.\nIt was checked that the account does not exist on the following networks: {}.",
            error_networks.join(", "),
            unknown_vec.join(", ")
        ))
    }
}

pub fn is_receiver_on_wrong_network(
    linkdrop_account_id: Option<&near_primitives::types::AccountId>,
    receiver_account_id: &near_primitives::types::AccountId,
) -> bool {
    // Don't check for implicit accounts on the network,
    // as they can be created on any network and we cannot be sure about the network based on the account ID.
    if receiver_account_id.get_account_type().is_implicit() {
        return false;
    }

    let Some(linkdrop) = linkdrop_account_id else {
        return false;
    };
    let receiver_str = receiver_account_id.as_str();
    match linkdrop.as_str() {
        "near" => receiver_str.ends_with(".testnet"),
        "testnet" => !receiver_str.ends_with(".testnet"),
        _ => false,
    }
}

/// Returns `Ok(true)` if the transaction should proceed, `Ok(false)` if the user cancelled.
#[tracing::instrument(name = "Validating the recipient account", skip_all)]
pub fn validate_receiver_account_id(
    network_config: &crate::config::NetworkConfig,
    receiver_account_id: &near_primitives::types::AccountId,
    verbosity: crate::Verbosity,
    offline_mode: bool,
) -> color_eyre::eyre::Result<bool> {
    tracing::Span::current().pb_set_message(&format!(
        "<{receiver_account_id}> on network <{}> ...",
        network_config.network_name
    ));
    tracing::info!(target: "near_teach_me", "Validating the recipient account <{receiver_account_id}> on network <{}> ...", network_config.network_name);

    if let crate::Verbosity::Quiet = verbosity {
        return Ok(true);
    }

    if is_receiver_on_wrong_network(
        network_config.linkdrop_account_id.as_ref(),
        receiver_account_id,
    ) {
        return handle_validation_warning(format!(
            "<{}> looks like it belongs to a different network than <{}>.",
            receiver_account_id, network_config.network_name
        ));
    }

    if offline_mode {
        return handle_validation_warning(format!(
            "Skipping account validation for <{}> on <{}> in offline mode.",
            receiver_account_id, network_config.network_name
        ));
    }

    match tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(get_account_state(
            network_config,
            receiver_account_id,
            near_primitives::types::BlockReference::latest(),
        )) {
        Ok(_) => Ok(true),
        Err(near_jsonrpc_client::errors::JsonRpcError::ServerError(
            near_jsonrpc_client::errors::JsonRpcServerError::HandlerError(
                near_jsonrpc_primitives::types::query::RpcQueryError::UnknownAccount { .. },
            ),
        )) => handle_validation_warning(format!(
            "<{}> does not exist on <{}>.",
            receiver_account_id, network_config.network_name
        )),
        Err(err) => Err(err.into()),
    }
}

fn handle_validation_warning(message: String) -> color_eyre::eyre::Result<bool> {
    use std::io::IsTerminal;

    tracing::warn!("{}", message.red());
    if !std::io::stdin().is_terminal() {
        color_eyre::eyre::bail!(
            "{message}\nCannot confirm recipient validation warning because stdin is not a terminal. Re-run in an interactive terminal to confirm or cancel the transfer."
        );
    }
    suspend_tracing_indicatif::<_, color_eyre::eyre::Result<bool>>(ask_if_should_proceed)
}

fn ask_if_should_proceed() -> color_eyre::eyre::Result<bool> {
    #[derive(strum_macros::Display, PartialEq)]
    enum ConfirmOptions {
        #[strum(to_string = "Yes, I want to proceed with this receiver account ID.")]
        Yes,
        #[strum(to_string = "No, I want to cancel the transaction.")]
        No,
    }
    match Select::new(
        "Do you want to proceed?",
        vec![ConfirmOptions::Yes, ConfirmOptions::No],
    )
    .prompt()
    {
        Ok(value) => Ok(value == ConfirmOptions::Yes),
        Err(
            inquire::error::InquireError::OperationCanceled
            | inquire::error::InquireError::OperationInterrupted,
        ) => Ok(false),
        Err(err) => Err(err.into()),
    }
}

pub fn ask_if_different_account_id_wanted() -> color_eyre::eyre::Result<bool> {
    #[derive(strum_macros::Display, PartialEq)]
    enum ConfirmOptions {
        #[strum(to_string = "Yes, I want to enter a new name for account ID.")]
        Yes,
        #[strum(to_string = "No, I want to keep using this name for account ID.")]
        No,
    }
    let select_choose_input = Select::new(
        "Do you want to enter a different name for the new account ID?",
        vec![ConfirmOptions::Yes, ConfirmOptions::No],
    )
    .prompt()?;
    Ok(select_choose_input == ConfirmOptions::Yes)
}

const ACCOUNT_LOOKUP_RETRY_BUDGET: std::time::Duration = std::time::Duration::from_secs(5);
const ACCOUNT_LOOKUP_INITIAL_RETRY_DELAY: std::time::Duration =
    std::time::Duration::from_millis(250);
const ACCOUNT_LOOKUP_MAX_RETRY_DELAY: std::time::Duration = std::time::Duration::from_secs(2);

enum RetryClass {
    Permanent,
    Throttled,
    Transient,
}

fn classify_query_error(
    err: &near_jsonrpc_client::errors::JsonRpcError<
        near_jsonrpc_primitives::types::query::RpcQueryError,
    >,
) -> RetryClass {
    use near_jsonrpc_client::errors::{
        JsonRpcError, JsonRpcServerError, JsonRpcServerResponseStatusError,
    };

    match err {
        JsonRpcError::ServerError(JsonRpcServerError::HandlerError(
            near_jsonrpc_primitives::types::query::RpcQueryError::NoSyncedBlocks,
        )) => RetryClass::Transient,
        JsonRpcError::ServerError(
            JsonRpcServerError::HandlerError(_) | JsonRpcServerError::RequestValidationError(_),
        ) => RetryClass::Permanent,
        JsonRpcError::ServerError(JsonRpcServerError::ResponseStatusError(
            JsonRpcServerResponseStatusError::TooManyRequests,
        )) => RetryClass::Throttled,
        JsonRpcError::ServerError(JsonRpcServerError::ResponseStatusError(
            JsonRpcServerResponseStatusError::Unauthorized
            | JsonRpcServerResponseStatusError::BadRequest,
        )) => RetryClass::Permanent,
        JsonRpcError::ServerError(JsonRpcServerError::ResponseStatusError(
            JsonRpcServerResponseStatusError::Unexpected { status },
        )) if status.is_client_error()
            && *status != reqwest::StatusCode::REQUEST_TIMEOUT
            && *status != reqwest::StatusCode::TOO_MANY_REQUESTS =>
        {
            RetryClass::Permanent
        }
        _ => RetryClass::Transient,
    }
}

#[tracing::instrument(name = "Getting account status information for", skip_all)]
pub async fn get_account_state(
    network_config: &crate::config::NetworkConfig,
    account_id: &near_primitives::types::AccountId,
    block_reference: BlockReference,
) -> color_eyre::eyre::Result<
    near_primitives::views::AccountView,
    near_jsonrpc_client::errors::JsonRpcError<near_jsonrpc_primitives::types::query::RpcQueryError>,
> {
    tracing::Span::current().pb_set_message(&format!(
        "<{account_id}> on network <{}> ...",
        network_config.network_name
    ));
    tracing::info!(target: "near_teach_me", "Getting account status information for <{account_id}> on network <{}> ...", network_config.network_name);

    let rpc_url = format!("{}", network_config.rpc_url);
    let started_at = std::time::Instant::now();
    let mut attempts = 0;
    let mut next_delay = ACCOUNT_LOOKUP_INITIAL_RETRY_DELAY;
    let mut last_error: Option<JsonRpcError<RpcQueryError>> = None;
    loop {
        attempts += 1;
        let json_rpc_client = network_config.json_rpc_client();
        let request = view_account(
            rpc_url.clone(),
            &json_rpc_client,
            account_id,
            block_reference.clone(),
        );
        let remaining_budget = ACCOUNT_LOOKUP_RETRY_BUDGET.saturating_sub(started_at.elapsed());
        let query_view_method_response = match tokio::time::timeout(remaining_budget, request).await
        {
            Ok(response) => response,
            Err(_) => {
                let elapsed = started_at.elapsed().as_secs_f64();
                match last_error.take() {
                    Some(previous_error) => {
                        tracing::warn!(
                            "Giving up on {rpc_url} after {attempts} attempts in {elapsed:.1} s: attempt {attempts} did not finish within the {:.0} s retry budget. Last error: {previous_error}",
                            ACCOUNT_LOOKUP_RETRY_BUDGET.as_secs_f64()
                        );
                        return Err(previous_error);
                    }
                    None => {
                        tracing::warn!(
                            "Giving up on {rpc_url} after {attempts} attempt in {elapsed:.1} s: attempt {attempts} did not finish within the {:.0} s retry budget.",
                            ACCOUNT_LOOKUP_RETRY_BUDGET.as_secs_f64()
                        );
                        return Err(near_jsonrpc_client::errors::JsonRpcError::ServerError(
                                near_jsonrpc_client::errors::JsonRpcServerError::ResponseStatusError(
                                    near_jsonrpc_client::errors::JsonRpcServerResponseStatusError::TimeoutError,
                                ),
                            ));
                    }
                }
            }
        };

        match query_view_method_response {
            Ok(rpc_query_response) => {
                if let near_jsonrpc_primitives::types::query::QueryResponseKind::ViewAccount(
                    account_view,
                ) = rpc_query_response.kind
                {
                    return Ok(account_view);
                } else {
                    return Err(near_jsonrpc_client::errors::JsonRpcError::TransportError(near_jsonrpc_client::errors::RpcTransportError::RecvError(
                        near_jsonrpc_client::errors::JsonRpcTransportRecvError::UnexpectedServerResponse(
                            Box::new(near_jsonrpc_primitives::message::Message::error(near_jsonrpc_primitives::errors::RpcError::parse_error("Transport error: unexpected server response".to_string())))
                        ),
                    )));
                }
            }
            Err(err) => {
                let retry_reason = match classify_query_error(&err) {
                    RetryClass::Permanent => return Err(err),
                    RetryClass::Throttled => {
                        format!("RPC {rpc_url} rate-limited the account lookup for <{account_id}>")
                    }
                    RetryClass::Transient => format!(
                        "RPC {rpc_url} returned a transient error while looking up <{account_id}>: `{err}`"
                    ),
                };
                let elapsed = started_at.elapsed();
                if elapsed + next_delay > ACCOUNT_LOOKUP_RETRY_BUDGET {
                    tracing::warn!(
                        "Giving up on {} after {} attempts in {:.1} s: {}",
                        rpc_url,
                        attempts,
                        elapsed.as_secs_f64(),
                        err
                    );
                    return Err(err);
                }

                let remaining = ACCOUNT_LOOKUP_RETRY_BUDGET.saturating_sub(elapsed + next_delay);
                let message = format!(
                    "{retry_reason} (attempt {}). Retrying in {} ms, {:.1} s of the {:.0} s retry budget left.",
                    attempts,
                    next_delay.as_millis(),
                    remaining.as_secs_f64(),
                    ACCOUNT_LOOKUP_RETRY_BUDGET.as_secs_f64()
                );
                tracing::warn!("{message}");
                tracing::Span::current().pb_set_message(&message);

                tokio::time::sleep(next_delay).await;
                last_error = Some(err);
                next_delay = (next_delay * 2).min(ACCOUNT_LOOKUP_MAX_RETRY_DELAY);
            }
        }
    }
}

#[tracing::instrument(name = "Receiving request via RPC", skip_all)]
async fn view_account(
    instrument_message: String,
    json_rpc_client: &near_jsonrpc_client::JsonRpcClient,
    account_id: &near_primitives::types::AccountId,
    block_reference: BlockReference,
) -> Result<
    near_jsonrpc_primitives::types::query::RpcQueryResponse,
    near_jsonrpc_client::errors::JsonRpcError<near_jsonrpc_primitives::types::query::RpcQueryError>,
> {
    tracing::Span::current().pb_set_message(&instrument_message);
    tracing::info!(target: "near_teach_me", "Receiving request via RPC {instrument_message}");

    let query_view_method_request = near_jsonrpc_client::methods::query::RpcQueryRequest {
        block_reference,
        request: near_primitives::views::QueryRequest::ViewAccount {
            account_id: account_id.clone(),
        },
    };

    tracing::info!(
        target: "near_teach_me",
        parent: &tracing::Span::none(),
        "I am making HTTP call to NEAR JSON RPC to query information about `{}` account, learn more https://docs.near.org/api/rpc/contracts#view-account",
        account_id
    );

    if let Ok(request_payload) = near_jsonrpc_client::methods::to_json(&query_view_method_request) {
        tracing::info!(
            target: "near_teach_me",
            parent: &tracing::Span::none(),
            "HTTP POST {}",
            json_rpc_client.server_addr()
        );
        tracing::info!(
            target: "near_teach_me",
            parent: &tracing::Span::none(),
            "JSON Request Body:\n{}",
            indent_payload(&format!("{request_payload:#}"))
        );
    }

    json_rpc_client
        .call(query_view_method_request)
        .await
        .inspect_err(|err| match err {
            near_jsonrpc_client::errors::JsonRpcError::TransportError(transport_error) => {
                tracing::info!(
                    target: "near_teach_me",
                    parent: &tracing::Span::none(),
                    "JSON RPC Request failed due to connectivity issue:\n{}",
                    indent_payload(&format!("{transport_error:#?}"))
                );
            }
            near_jsonrpc_client::errors::JsonRpcError::ServerError(
                near_jsonrpc_client::errors::JsonRpcServerError::HandlerError(handler_error),
            ) => {
                tracing::info!(
                    target: "near_teach_me",
                    parent: &tracing::Span::none(),
                    "JSON RPC Request returned a handling error:\n{}",
                    indent_payload(&serde_json::to_string_pretty(handler_error).unwrap_or_else(|_| handler_error.to_string()))
                );
            }
            near_jsonrpc_client::errors::JsonRpcError::ServerError(server_error) => {
                tracing::info!(
                    target: "near_teach_me",
                    parent: &tracing::Span::none(),
                    "JSON RPC Request returned a generic server error:\n{}",
                    indent_payload(&format!("{server_error:#?}"))
                );
            }
        })
        .inspect(teach_me_call_response)
}

fn need_check_account(message: String) -> color_eyre::eyre::Result<bool> {
    #[derive(strum_macros::Display, PartialEq)]
    enum ConfirmOptions {
        #[strum(to_string = "Yes, I want to check the account again.")]
        Yes,
        #[strum(to_string = "No, I want to skip the check and use the specified account ID.")]
        No,
    }
    let select_choose_input = Select::new(
        &format!("{message} Do you want to try again?"),
        vec![ConfirmOptions::Yes, ConfirmOptions::No],
    )
    .prompt()?;

    Ok(select_choose_input == ConfirmOptions::Yes)
}

#[derive(Debug, Clone)]
pub struct AccessKeyInfo {
    pub public_key: near_crypto::PublicKey,
    pub permission: near_primitives::views::AccessKeyPermissionView,
    pub network_name: String,
}

impl std::fmt::Display for AccessKeyInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let public_key = near_crypto::PublicKeyHandle::from(&self.public_key);
        match &self.permission {
            near_primitives::views::AccessKeyPermissionView::FullAccess => {
                write!(
                    f,
                    "{} {}\t{}",
                    self.network_name.blue(),
                    public_key.yellow(),
                    "full access".yellow()
                )
            }
            near_primitives::views::AccessKeyPermissionView::FunctionCall {
                allowance,
                receiver_id,
                method_names,
            } => {
                let allowance_message = match allowance {
                    Some(amount) => format!("with a remaining fee allowance of {amount}"),
                    None => "with no limit".to_string(),
                };
                if method_names.is_empty() {
                    write!(
                        f,
                        "{} {}\t{} {} {}",
                        self.network_name.blue(),
                        public_key.green(),
                        "call any function on".green(),
                        receiver_id.green(),
                        allowance_message.green()
                    )
                } else {
                    write!(
                        f,
                        "{} {}\t{} {:?} {} {} {}",
                        self.network_name.blue(),
                        public_key.green(),
                        "call".green(),
                        method_names.green(),
                        "function(s) on".green(),
                        receiver_id.green(),
                        allowance_message.green()
                    )
                }
            }
            near_primitives::views::AccessKeyPermissionView::GasKeyFunctionCall {
                balance,
                receiver_id,
                method_names,
                ..
            } => {
                let methods = if method_names.is_empty() {
                    "any methods".to_string()
                } else {
                    format!("{method_names:?}")
                };
                write!(
                    f,
                    "{} {}\t{} ({}, {})",
                    self.network_name.blue(),
                    public_key.cyan(),
                    "gas key for function calls".cyan(),
                    format!("on {receiver_id} {methods}").cyan(),
                    format!("balance: {}", balance.exact_amount_display()).cyan()
                )
            }
            near_primitives::views::AccessKeyPermissionView::GasKeyFullAccess {
                balance,
                num_nonces,
            } => {
                write!(
                    f,
                    "{} {}\t{} ({}, {})",
                    self.network_name.blue(),
                    public_key.cyan(),
                    "gas key with full access".cyan(),
                    format!("balance: {}", balance.exact_amount_display()).cyan(),
                    format!("nonces: {num_nonces}").cyan()
                )
            }
        }
    }
}

pub fn get_public_keys_from_network_config(
    global_context: &crate::GlobalContext,
    owner_account_id: &near_primitives::types::AccountId,
) -> color_eyre::eyre::Result<(Vec<AccessKeyInfo>, Vec<String>)> {
    if global_context.offline {
        return Ok((
            vec![],
            vec!["Cannot fetch public keys in offline mode".to_string()],
        ));
    }

    if global_context.config.network_connection.is_empty() {
        return Ok((
            vec![],
            vec!["Network connection config is empty".to_string()],
        ));
    }

    let mut access_key_list: Vec<AccessKeyInfo> = vec![];
    let mut processed_networks: Vec<String> = vec![];
    let mut errors: Vec<String> = vec![];

    for (_, network_config) in global_context.config.network_connection.iter() {
        if processed_networks.contains(&network_config.network_name) {
            continue;
        }

        match network_config
            .json_rpc_client()
            .blocking_call_view_access_key_list(
                owner_account_id,
                near_primitives::types::Finality::Final.into(),
            ) {
            Ok(rpc_query_response) => {
                let access_key_list_for_network = rpc_query_response.access_key_list_view()?;
                access_key_list.extend(access_key_list_for_network.keys.iter().filter_map(
                    |access_key_info_view| {
                        // ML-DSA-65 keys are stored on-chain as a hash only, so the full key is read locally.
                        let public_key = access_key_info_view
                            .public_key
                            .to_string()
                            .parse::<near_crypto::PublicKey>()
                            .ok()
                            .or_else(|| {
                                resolve_ml_dsa_public_key(&access_key_info_view.public_key, || {
                                    read_local_access_key_json(
                                        &global_context.config.credentials_home_dir,
                                        &network_config.network_name,
                                        owner_account_id.as_str(),
                                        &access_key_info_view.public_key,
                                    )
                                })
                            });
                        match public_key {
                            Some(public_key) => Some(AccessKeyInfo {
                                public_key,
                                permission: access_key_info_view.access_key.permission.clone(),
                                network_name: network_config.network_name.clone(),
                            }),
                            None => {
                                eprintln!(
                                    "NOTE: ML-DSA-65 access key {} on [{}] has no local copy, so it is not listed.",
                                    access_key_info_view.public_key, network_config.network_name
                                );
                                None
                            }
                        }
                    },
                ));
                processed_networks.push(network_config.network_name.to_string());
            }
            Err(err) => {
                errors.push(err.to_string());
            }
        }
    }

    Ok((access_key_list, errors))
}

fn read_local_access_key_json(
    credentials_home_dir: &std::path::Path,
    network_name: &str,
    account_id: &str,
    handle: &near_crypto::PublicKeyHandle,
) -> Option<String> {
    keyring::Entry::new(
        &format!("near-{network_name}-{account_id}"),
        &format!("{account_id}:{handle}"),
    )
    .ok()
    .and_then(|entry| entry.get_password().ok())
    .or_else(|| {
        let file_name = format!("{}.json", handle.to_string().replace(':', "_"));
        std::fs::read_to_string(
            credentials_home_dir
                .join(network_name)
                .join(account_id)
                .join(file_name),
        )
        .ok()
    })
}

/// Returns the local full key only if it hashes to `handle`; the secret key is never parsed.
fn resolve_ml_dsa_public_key(
    handle: &near_crypto::PublicKeyHandle,
    read_local_key_json: impl FnOnce() -> Option<String>,
) -> Option<near_crypto::PublicKey> {
    #[derive(serde::Deserialize)]
    struct LocalPublicKey {
        public_key: near_crypto::PublicKey,
    }

    let local: LocalPublicKey = serde_json::from_str(&read_local_key_json()?).ok()?;
    (near_crypto::PublicKeyHandle::from(&local.public_key) == *handle).then_some(local.public_key)
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct KeyPairProperties {
    pub seed_phrase_hd_path: crate::types::slip10::BIP32Path,
    pub master_seed_phrase: String,
    pub implicit_account_id: near_primitives::types::AccountId,
    #[serde(rename = "public_key")]
    pub public_key_str: String,
    #[serde(rename = "private_key")]
    pub secret_keypair_str: String,
}

pub fn get_key_pair_properties_from_seed_phrase(
    seed_phrase_hd_path: crate::types::slip10::BIP32Path,
    master_seed_phrase: String,
) -> color_eyre::eyre::Result<KeyPairProperties> {
    let master_seed = bip39::Mnemonic::parse(&master_seed_phrase)?.to_seed("");
    let derived_private_key = near_slip10::derive_key_from_path(
        &master_seed,
        near_slip10::Curve::Ed25519,
        &seed_phrase_hd_path.clone().into(),
    )
    .map_err(|err| {
        color_eyre::Report::msg(format!("Failed to derive a key from the master key: {err}"))
    })?;

    let signing_key = ed25519_dalek::SigningKey::from_bytes(&derived_private_key.key);

    let public_key = signing_key.verifying_key();
    let implicit_account_id = near_primitives::types::AccountId::try_from(hex::encode(public_key))?;
    let public_key_str = format!("ed25519:{}", bs58::encode(&public_key).into_string());
    let secret_keypair_str = format!(
        "ed25519:{}",
        bs58::encode(signing_key.to_keypair_bytes()).into_string()
    );
    let key_pair_properties: KeyPairProperties = KeyPairProperties {
        seed_phrase_hd_path,
        master_seed_phrase,
        implicit_account_id,
        public_key_str,
        secret_keypair_str,
    };
    Ok(key_pair_properties)
}

pub fn get_public_key_from_seed_phrase(
    seed_phrase_hd_path: near_slip10::BIP32Path,
    master_seed_phrase: &str,
) -> color_eyre::eyre::Result<near_crypto::PublicKey> {
    let master_seed = bip39::Mnemonic::parse(master_seed_phrase)?.to_seed("");
    let derived_private_key = near_slip10::derive_key_from_path(
        &master_seed,
        near_slip10::Curve::Ed25519,
        &seed_phrase_hd_path,
    )
    .map_err(|err| {
        color_eyre::Report::msg(format!("Failed to derive a key from the master key: {err}"))
    })?;
    let signing_key = ed25519_dalek::SigningKey::from_bytes(&derived_private_key.key);
    let public_key_str = format!(
        "ed25519:{}",
        bs58::encode(&signing_key.verifying_key()).into_string()
    );
    Ok(near_crypto::PublicKey::from_str(&public_key_str)?)
}

pub fn generate_keypair() -> color_eyre::eyre::Result<KeyPairProperties> {
    let generate_keypair: crate::utils_command::generate_keypair_subcommand::CliGenerateKeypair =
        crate::utils_command::generate_keypair_subcommand::CliGenerateKeypair::default();
    let (master_seed_phrase, master_seed) =
        if let Some(master_seed_phrase) = generate_keypair.master_seed_phrase.as_deref() {
            (
                master_seed_phrase.to_owned(),
                bip39::Mnemonic::parse(master_seed_phrase)?.to_seed(""),
            )
        } else {
            let mnemonic =
                bip39::Mnemonic::generate(generate_keypair.new_master_seed_phrase_words_count)?;
            let master_seed_phrase = mnemonic.words().collect::<Vec<&str>>().join(" ");
            (master_seed_phrase, mnemonic.to_seed(""))
        };

    let derived_private_key = near_slip10::derive_key_from_path(
        &master_seed,
        near_slip10::Curve::Ed25519,
        &generate_keypair.seed_phrase_hd_path.clone().into(),
    )
    .map_err(|err| {
        color_eyre::Report::msg(format!("Failed to derive a key from the master key: {err}"))
    })?;

    let signing_key = ed25519_dalek::SigningKey::from_bytes(&derived_private_key.key);

    let public = signing_key.verifying_key();
    let implicit_account_id = near_primitives::types::AccountId::try_from(hex::encode(public))?;
    let public_key_str = format!("ed25519:{}", bs58::encode(&public).into_string());
    let secret_keypair_str = format!(
        "ed25519:{}",
        bs58::encode(signing_key.to_keypair_bytes()).into_string()
    );
    let key_pair_properties: KeyPairProperties = KeyPairProperties {
        seed_phrase_hd_path: generate_keypair.seed_phrase_hd_path,
        master_seed_phrase,
        implicit_account_id,
        public_key_str,
        secret_keypair_str,
    };
    Ok(key_pair_properties)
}

pub const ML_DSA_65_MNEMONIC_WORDS_COUNT: usize = 24;

pub fn key_only_universal_state_init(
    public_key: &near_crypto::PublicKey,
) -> near_primitives::universal_state_init::RawStateInit {
    near_primitives::universal_state_init::UniversalStateInit::V1(
        near_primitives::universal_state_init::UniversalStateInitV1 {
            code: None,
            data: std::collections::BTreeMap::new(),
            access_keys: std::collections::BTreeSet::from([near_crypto::PublicKeyHandle::from(
                public_key,
            )]),
        },
    )
    .to_raw()
}

pub fn derive_key_only_universal_account_id(
    public_key: &near_crypto::PublicKey,
) -> near_primitives::types::AccountId {
    let state_init = key_only_universal_state_init(public_key);
    near_primitives::utils::derive_universal_account_id(&state_init)
}

pub fn is_universal_account(account_id: &near_primitives::types::AccountId) -> bool {
    account_id.get_account_type() == near_primitives::account::id::AccountType::UniversalAccount
}

fn hmac_sha512(key: &[u8], data: &[u8]) -> color_eyre::eyre::Result<[u8; 64]> {
    let pkey = openssl::pkey::PKey::hmac(key)?;
    let mut signer = openssl::sign::Signer::new(openssl::hash::MessageDigest::sha512(), &pkey)?;
    signer.update(data)?;
    let digest = signer.sign_to_vec()?;
    digest
        .try_into()
        .map_err(|_| color_eyre::Report::msg("HMAC-SHA512 produced unexpected digest length"))
}

pub fn derive_ml_dsa_65_seed_from_bip39_seed(
    master_seed: &[u8],
    seed_phrase_hd_path: &near_slip10::BIP32Path,
) -> color_eyre::eyre::Result<[u8; 32]> {
    const ML_DSA_65_SEED_KEY: &[u8] = b"ML-DSA-65 seed";
    const HARDENED: u32 = 1 << 31;

    let mut node = hmac_sha512(ML_DSA_65_SEED_KEY, master_seed)?;
    for depth in 0..seed_phrase_hd_path.depth() {
        let index = *seed_phrase_hd_path
            .index(depth)
            .expect("depth within BIP32Path bounds");
        if index < HARDENED {
            color_eyre::eyre::bail!(
                "Non-hardened derivation index {index} in path `{seed_phrase_hd_path}` is not supported for ML-DSA-65 (NEP-649 requires every path level to be hardened, e.g. m/44'/397'/0')."
            );
        }
        let mut data = [0u8; 37];
        data[0] = 0;
        data[1..33].copy_from_slice(&node[..32]);
        data[33..37].copy_from_slice(&index.to_be_bytes());
        node = hmac_sha512(&node[32..], &data)?;
    }

    let mut seed = [0u8; 32];
    seed.copy_from_slice(&node[..32]);
    Ok(seed)
}

pub fn get_key_pair_properties_from_seed_phrase_for_scheme(
    seed_phrase_hd_path: crate::types::slip10::BIP32Path,
    master_seed_phrase: String,
    signature_scheme: &SignatureScheme,
) -> color_eyre::eyre::Result<KeyPairProperties> {
    match signature_scheme {
        SignatureScheme::Ed25519 => {
            get_key_pair_properties_from_seed_phrase(seed_phrase_hd_path, master_seed_phrase)
        }
        SignatureScheme::MlDsa65 => {
            let master_seed = bip39::Mnemonic::parse(&master_seed_phrase)?.to_seed("");
            let hd_path_raw: near_slip10::BIP32Path = seed_phrase_hd_path.clone().into();
            let seed = derive_ml_dsa_65_seed_from_bip39_seed(&master_seed, &hd_path_raw)?;
            let secret_key = near_crypto::ml_dsa_65_from_seed(&seed)?;
            let public_key = secret_key.public_key();
            let implicit_account_id = derive_key_only_universal_account_id(&public_key);
            Ok(KeyPairProperties {
                seed_phrase_hd_path,
                master_seed_phrase,
                implicit_account_id,
                public_key_str: public_key.to_string(),
                secret_keypair_str: secret_key.to_string(),
            })
        }
    }
}

pub fn generate_keypair_for_scheme(
    signature_scheme: &SignatureScheme,
) -> color_eyre::eyre::Result<KeyPairProperties> {
    match signature_scheme {
        SignatureScheme::Ed25519 => generate_keypair(),
        SignatureScheme::MlDsa65 => {
            // NEP-649 requires at least 18 words (24 gives full 256-bit entropy) for generated ML-DSA-65 mnemonics.
            let mnemonic = bip39::Mnemonic::generate(ML_DSA_65_MNEMONIC_WORDS_COUNT)?;
            let master_seed_phrase = mnemonic.words().collect::<Vec<&str>>().join(" ");
            let seed_phrase_hd_path = crate::types::slip10::BIP32Path::from_str("m/44'/397'/0'")
                .expect("default HD path is valid");
            get_key_pair_properties_from_seed_phrase_for_scheme(
                seed_phrase_hd_path,
                master_seed_phrase,
                signature_scheme,
            )
        }
    }
}

/// Signature scheme to use when autogenerating a new key pair: the classic
/// Ed25519, or the post-quantum ML-DSA-65 (FIPS 204) scheme that protocol 2.13
/// adds as a third access-key type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, strum::EnumDiscriminants, clap::ValueEnum)]
#[strum_discriminants(derive(strum::EnumMessage, strum::EnumIter))]
pub enum SignatureScheme {
    /// Ed25519 (classic, default NEAR key type)
    #[value(name = "ed25519")]
    Ed25519,
    /// ML-DSA-65 post-quantum signature scheme (FIPS 204)
    #[value(name = "ml-dsa-65")]
    MlDsa65,
}

impl interactive_clap::ToCli for SignatureScheme {
    type CliVariant = SignatureScheme;
}

impl std::fmt::Display for SignatureScheme {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Ed25519 => write!(f, "ed25519"),
            Self::MlDsa65 => write!(f, "ml-dsa-65"),
        }
    }
}

impl std::str::FromStr for SignatureScheme {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "ed25519" => Ok(Self::Ed25519),
            "ml-dsa-65" => Ok(Self::MlDsa65),
            _ => Err(format!("SignatureScheme: invalid value `{s}`")),
        }
    }
}

impl std::fmt::Display for SignatureSchemeDiscriminants {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Ed25519 => write!(f, "ed25519    - Ed25519 (classic, default NEAR key type)"),
            Self::MlDsa65 => write!(
                f,
                "ml-dsa-65  - ML-DSA-65 post-quantum signature scheme (FIPS 204)"
            ),
        }
    }
}

/// Shared resolver for the `--signature-scheme` argument of every command that
/// autogenerates a key pair. When the flag is omitted we default to Ed25519
/// (so existing non-interactive invocations keep their behaviour) but, in an
/// interactive terminal, prompt the user to pick instead.
pub fn input_signature_scheme() -> color_eyre::eyre::Result<Option<SignatureScheme>> {
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() {
        return Ok(Some(SignatureScheme::Ed25519));
    }
    let variants = SignatureSchemeDiscriminants::iter().collect::<Vec<_>>();
    let selected = Select::new(
        "Which signature scheme should the new key pair use?",
        variants,
    )
    .prompt()?;
    Ok(Some(match selected {
        SignatureSchemeDiscriminants::Ed25519 => SignatureScheme::Ed25519,
        SignatureSchemeDiscriminants::MlDsa65 => SignatureScheme::MlDsa65,
    }))
}

/// A freshly generated key pair for either supported signature scheme. The
/// Ed25519 variant keeps the full [`KeyPairProperties`] (seed phrase, HD path,
/// implicit account id); ML-DSA-65 keys are random and carry only the key
/// strings (there is no seed phrase or implicit-account form for them yet).
#[derive(Debug, Clone)]
pub enum GeneratedKeyPair {
    Ed25519(KeyPairProperties),
    MlDsa65 {
        public_key: String,
        private_key: String,
    },
}

impl GeneratedKeyPair {
    pub fn generate(signature_scheme: &SignatureScheme) -> color_eyre::eyre::Result<Self> {
        match signature_scheme {
            SignatureScheme::Ed25519 => Ok(Self::Ed25519(generate_keypair()?)),
            SignatureScheme::MlDsa65 => {
                let private_key =
                    near_crypto::SecretKey::from_random(near_crypto::KeyType::MLDSA65);
                Ok(Self::MlDsa65 {
                    public_key: private_key.public_key().to_string(),
                    private_key: private_key.to_string(),
                })
            }
        }
    }

    pub fn public_key_str(&self) -> &str {
        match self {
            Self::Ed25519(properties) => &properties.public_key_str,
            Self::MlDsa65 { public_key, .. } => public_key,
        }
    }

    pub fn public_key(&self) -> color_eyre::eyre::Result<near_crypto::PublicKey> {
        Ok(near_crypto::PublicKey::from_str(self.public_key_str())?)
    }

    /// Identifier under which this key's credentials are stored: the keychain
    /// entry name and the legacy-keychain file name. It must equal the
    /// public-key string the RPC access-key list returns, because that is what
    /// `sign_with_keychain` / the legacy-keychain signer look the saved key up
    /// by — otherwise a key saved here can never be found again.
    ///
    /// For ed25519 this is the full public-key string, unchanged. For ML-DSA-65
    /// the on-chain identifier is the short `ml-dsa-65-hash:...` SHA3-256 handle
    /// (`near_crypto::PublicKeyHandle`), not the ~1952-byte full key: the full
    /// key would blow past filesystem name limits and would never match the
    /// handle the chain reports for the key.
    pub fn keychain_key_id(&self) -> color_eyre::eyre::Result<String> {
        Ok(near_crypto::PublicKeyHandle::from(&self.public_key()?).to_string())
    }

    /// JSON written to the keychain / legacy keychain credentials file. Ed25519
    /// preserves the historical full `KeyPairProperties` layout; ML-DSA-65 uses
    /// the minimal `{ public_key, private_key }` credentials format (which the
    /// keychain reader already understands).
    pub fn keychain_json(&self) -> color_eyre::eyre::Result<String> {
        Ok(match self {
            Self::Ed25519(properties) => serde_json::to_string(properties)?,
            Self::MlDsa65 {
                public_key,
                private_key,
            } => serde_json::to_string(&serde_json::json!({
                "public_key": public_key,
                "private_key": private_key,
            }))?,
        })
    }

    /// Human-readable "access key info" block printed to the terminal.
    pub fn terminal_info(&self) -> String {
        match self {
            Self::Ed25519(properties) => format!(
                "\n--------------------  Access key info ------------------\
                 \nMaster Seed Phrase: {}\nSeed Phrase HD Path: {}\nImplicit Account ID: {}\nPublic Key: {}\nSECRET KEYPAIR: {}\
                 \n--------------------------------------------------------",
                properties.master_seed_phrase,
                properties.seed_phrase_hd_path,
                properties.implicit_account_id,
                properties.public_key_str,
                properties.secret_keypair_str,
            ),
            Self::MlDsa65 {
                public_key,
                private_key,
            } => format!(
                "\n--------------------  Access key info ------------------\
                 \nSignature scheme: ML-DSA-65 (post-quantum, FIPS 204)\nPublic Key: {public_key}\nSECRET KEYPAIR: {private_key}\
                 \n--------------------------------------------------------",
            ),
        }
    }
}

pub fn format_ml_dsa_65_pubkey_handle(
    ml_dsa_65_public_key: &near_crypto::MlDsa65PublicKey,
) -> String {
    format!(
        "ml-dsa-65-hash:{}",
        bs58::encode(ml_dsa_65_public_key.to_public_key_handle().0).into_string()
    )
}

pub fn print_full_signed_transaction(
    transaction: near_primitives::transaction::SignedTransaction,
) -> String {
    let mut info_str = format!("\n{:<13} {}", "signature:", transaction.signature);
    info_str.push_str(&crate::common::print_full_unsigned_transaction(
        transaction.transaction,
    ));
    info_str
}

pub fn print_full_unsigned_transaction(
    transaction: near_primitives::transaction::Transaction,
) -> String {
    let mut info_str = format!(
        "\nunsigned transaction hash (Base58-encoded SHA-256 hash): {}",
        transaction.get_hash_and_size().0
    );

    info_str.push_str(&format!(
        "\n{:<13} {}",
        "public_key:",
        transaction.public_key()
    ));
    if let near_crypto::PublicKey::MLDSA65(pub_key) = transaction.public_key() {
        info_str.push_str(&format!(
            "\n{:<13} {}",
            "pub key hash:",
            format_ml_dsa_65_pubkey_handle(pub_key)
        ));
    }
    let nonce = transaction.nonce();
    info_str.push_str(&format!("\n{:<13} {}", "nonce:", nonce.nonce()));
    if let Some(nonce_index) = nonce.nonce_index() {
        info_str.push_str(&format!("\n{:<13} {}", "nonce_index:", nonce_index));
    }
    if matches!(
        &transaction,
        near_primitives::transaction::Transaction::V1(_)
    ) {
        let nonce_mode = match transaction.nonce_mode() {
            near_primitives::transaction::NonceMode::Monotonic => "monotonic",
            near_primitives::transaction::NonceMode::Strict => "strict",
        };
        info_str.push_str(&format!("\n{:<13} {}", "nonce_mode:", nonce_mode));
    }
    info_str.push_str(&format!(
        "\n{:<13} {}",
        "block_hash:",
        transaction.block_hash()
    ));

    let prepopulated = crate::commands::PrepopulatedTransaction::from(transaction);

    info_str.push_str(&print_unsigned_transaction(&prepopulated));

    info_str
}

/// Indents valid JSON like `serde_json::to_string_pretty`, but copies every key
/// and value as written, so that a preview shows exactly what gets signed.
fn indent_json(json: &str) -> String {
    let new_line = |depth: usize| format!("\n{}", "  ".repeat(depth));
    let mut indented = String::new();
    let mut depth = 0;
    let mut in_string = false;
    let mut chars = json.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' if in_string => {
                indented.push(c);
                indented.extend(chars.next());
            }
            '"' => {
                in_string = !in_string;
                indented.push(c);
            }
            _ if in_string => indented.push(c),
            '{' | '[' => {
                depth += 1;
                indented.push(c);
                indented.push_str(&new_line(depth));
            }
            '}' | ']' => {
                depth -= 1;
                indented.truncate(indented.trim_end().len());
                if !indented.ends_with(['{', '[']) {
                    indented.push_str(&new_line(depth));
                }
                indented.push(c);
            }
            ',' => {
                indented.push(c);
                indented.push_str(&new_line(depth));
            }
            ':' => indented.push_str(": "),
            _ if c.is_ascii_whitespace() => {}
            _ => indented.push(c),
        }
    }
    indented
}

pub fn print_unsigned_transaction(
    transaction: &crate::commands::PrepopulatedTransaction,
) -> String {
    let mut info_str = String::new();
    info_str.push_str(&format!("\n{:<13} {}", "signer_id:", transaction.signer_id));
    info_str.push_str(&format!(
        "\n{:<13} {}",
        "receiver_id:", transaction.receiver_id
    ));

    if transaction
        .actions
        .iter()
        .any(|action| matches!(action, near_primitives::transaction::Action::Delegate(_)))
    {
        info_str.push_str("\nsigned delegate action:");
    } else {
        info_str.push_str("\nactions:");
    };

    for action in &transaction.actions {
        match action {
            near_primitives::transaction::Action::CreateAccount(_) => {
                info_str.push_str(&format!(
                    "\n{:>5} {:<20} {}",
                    "--", "create account:", transaction.receiver_id
                ));
            }
            near_primitives::transaction::Action::DeployContract(code) => {
                let code_hash = CryptoHash::hash_bytes(&code.code);
                info_str.push_str(&format!(
                    "\n{:>5} {:<70}",
                    "--",
                    format!(
                        "deploy code <{:?}> to a account <{}>",
                        code_hash, transaction.receiver_id
                    )
                ))
            }
            near_primitives::transaction::Action::FunctionCall(function_call_action) => {
                info_str.push_str(&format!("\n{:>5} {:<20}", "--", "function call:"));
                info_str.push_str(&format!(
                    "\n{:>18} {:<13} {}",
                    "", "method name:", function_call_action.method_name
                ));
                info_str.push_str(&format!(
                    "\n{:>18} {:<13} {}",
                    "",
                    "args:",
                    match std::str::from_utf8(&function_call_action.args) {
                        Ok(args) if serde_json::from_str::<serde_json::Value>(args).is_ok() => {
                            indent_json(args).replace('\n', "\n                                 ")
                        }
                        Ok(args) => args.to_string(),
                        Err(_) => {
                            format!(
                                "<non-printable data ({})>",
                                bytesize::ByteSize(function_call_action.args.len() as u64)
                            )
                        }
                    }
                ));
                info_str.push_str(&format!(
                    "\n{:>18} {:<13} {}",
                    "", "gas:", function_call_action.gas
                ));
                info_str.push_str(&format!(
                    "\n{:>18} {:<13} {}",
                    "",
                    "deposit:",
                    function_call_action.deposit.exact_amount_display()
                ));
            }
            near_primitives::transaction::Action::Transfer(transfer_action) => {
                info_str.push_str(&format!(
                    "\n{:>5} {:<20} {}",
                    "--",
                    "transfer deposit:",
                    transfer_action.deposit.exact_amount_display()
                ));
            }
            near_primitives::transaction::Action::Stake(stake_action) => {
                info_str.push_str(&format!("\n{:>5} {:<20}", "--", "stake:"));
                info_str.push_str(&format!(
                    "\n{:>18} {:<13} {}",
                    "", "public key:", stake_action.public_key
                ));
                if let near_crypto::PublicKey::MLDSA65(pub_key) = &stake_action.public_key {
                    info_str.push_str(&format!(
                        "\n{:>18} {:<13} {}",
                        "",
                        "pub key hash:",
                        format_ml_dsa_65_pubkey_handle(pub_key)
                    ));
                }
                info_str.push_str(&format!(
                    "\n{:>18} {:<13} {}",
                    "",
                    "stake:",
                    stake_action.stake.exact_amount_display()
                ));
            }
            near_primitives::transaction::Action::AddKey(add_key_action) => {
                info_str.push_str(&format!("\n{:>5} {:<20}", "--", "add access key:"));
                info_str.push_str(&format!(
                    "\n{:>18} {:<13} {}",
                    "", "public key:", add_key_action.public_key
                ));
                if let near_crypto::PublicKey::MLDSA65(pub_key) = &add_key_action.public_key {
                    info_str.push_str(&format!(
                        "\n{:>18} {:<13} {}",
                        "",
                        "pub key hash:",
                        format_ml_dsa_65_pubkey_handle(pub_key)
                    ));
                }
                info_str.push_str(&format!(
                    "\n{:>18} {:<13} {}",
                    "", "nonce:", add_key_action.access_key.nonce
                ));
                info_str.push_str(&format!(
                    "\n{:>18} {:<13} {:?}",
                    "", "permission:", add_key_action.access_key.permission
                ));
            }
            near_primitives::transaction::Action::DeleteKey(delete_key_action) => {
                info_str.push_str(&format!("\n{:>5} {:<20}", "--", "delete access key:"));
                info_str.push_str(&format!(
                    "\n{:>18} {:<13} {}",
                    "", "public key:", delete_key_action.public_key
                ));
                if let near_crypto::PublicKey::MLDSA65(pub_key) = &delete_key_action.public_key {
                    info_str.push_str(&format!(
                        "\n{:>18} {:<13} {}",
                        "",
                        "pub key hash:",
                        format_ml_dsa_65_pubkey_handle(pub_key)
                    ));
                }
            }
            near_primitives::transaction::Action::DeleteAccount(delete_account_action) => {
                info_str.push_str(&format!(
                    "\n{:>5} {:<20} {}",
                    "--", "delete account:", transaction.receiver_id
                ));
                info_str.push_str(&format!(
                    "\n{:>8} {:<17} {}",
                    "", "beneficiary id:", delete_account_action.beneficiary_id
                ));
            }
            near_primitives::transaction::Action::Delegate(signed_delegate_action) => {
                let prepopulated_transaction = crate::commands::PrepopulatedTransaction {
                    signer_id: signed_delegate_action.delegate_action.sender_id.clone(),
                    receiver_id: signed_delegate_action.delegate_action.receiver_id.clone(),
                    actions: signed_delegate_action.delegate_action.get_actions(),
                };
                info_str.push_str(&print_unsigned_transaction(&prepopulated_transaction));
            }
            near_primitives::transaction::Action::DelegateV2(versioned_signed_delegate_action) => {
                let actions = versioned_signed_delegate_action
                    .delegate_action
                    .get_actions();
                let (signer_id, receiver_id) =
                    match &versioned_signed_delegate_action.delegate_action {
                        near_primitives::action::delegate::VersionedDelegateActionPayload::V2(
                            delegate_action,
                        ) => (
                            delegate_action.sender_id.clone(),
                            delegate_action.receiver_id.clone(),
                        ),
                    };
                let prepopulated_transaction = crate::commands::PrepopulatedTransaction {
                    signer_id,
                    receiver_id,
                    actions,
                };
                info_str.push_str(&print_unsigned_transaction(&prepopulated_transaction));
            }
            near_primitives::transaction::Action::DeployGlobalContract(deploy) => {
                let code_hash = CryptoHash::hash_bytes(&deploy.code);
                let identifier = match deploy.deploy_mode {
                    GlobalContractDeployMode::CodeHash => {
                        format!("deploy code <{code_hash:?}> as a global hash")
                    }
                    GlobalContractDeployMode::AccountId => {
                        format!(
                            "deploy code <{:?}> to a global account <{}>",
                            code_hash, transaction.receiver_id
                        )
                    }
                };
                info_str.push_str(&format!("{:>5} {:<70}", "--", identifier));
            }
            near_primitives::transaction::Action::UseGlobalContract(contract_identifier) => {
                let identifier = match contract_identifier.contract_identifier {
                    GlobalContractIdentifier::CodeHash(hash) => {
                        format!("use global <{hash}> code to deploy from")
                    }
                    GlobalContractIdentifier::AccountId(ref account_id) => {
                        format!("use global <{account_id}> code to deploy from")
                    }
                };
                info_str.push_str(&format!("{:>5} {:<70}", "--", identifier));
            }
            near_primitives::transaction::Action::DeterministicStateInit(
                deterministic_init_action,
            ) => push_state_init_info(
                &mut info_str,
                "deterministic",
                near_primitives::utils::derive_near_deterministic_account_id(
                    &deterministic_init_action.state_init,
                ),
                deterministic_init_action.deposit,
                Ok(
                    serde_json::to_string_pretty(&deterministic_init_action.state_init)
                        .expect("DeterministicAccountStateInit is always serializable"),
                ),
            ),
            near_primitives::transaction::Action::TransferToGasKey(transfer_to_gas_key) => {
                info_str.push_str(&format!("\n{:>5} {:<20}", "--", "transfer to gas key:"));
                info_str.push_str(&format!(
                    "\n{:>18} {:<13} {}",
                    "", "public key:", transfer_to_gas_key.public_key
                ));
                if let near_crypto::PublicKey::MLDSA65(pub_key) = &transfer_to_gas_key.public_key {
                    info_str.push_str(&format!(
                        "\n{:>18} {:<13} {}",
                        "",
                        "pub key hash:",
                        format_ml_dsa_65_pubkey_handle(pub_key)
                    ));
                }
                info_str.push_str(&format!(
                    "\n{:>18} {:<13} {}",
                    "",
                    "deposit:",
                    transfer_to_gas_key.deposit.exact_amount_display()
                ));
            }
            near_primitives::transaction::Action::WithdrawFromGasKey(withdraw_from_gas_key) => {
                info_str.push_str(&format!("\n{:>5} {:<20}", "--", "withdraw from gas key:"));
                info_str.push_str(&format!(
                    "\n{:>18} {:<13} {}",
                    "", "public key:", withdraw_from_gas_key.public_key
                ));
                if let near_crypto::PublicKey::MLDSA65(pub_key) = &withdraw_from_gas_key.public_key
                {
                    info_str.push_str(&format!(
                        "\n{:>18} {:<13} {}",
                        "",
                        "pub key hash:",
                        format_ml_dsa_65_pubkey_handle(pub_key)
                    ));
                }
                info_str.push_str(&format!(
                    "\n{:>18} {:<13} {}",
                    "",
                    "amount:",
                    withdraw_from_gas_key.amount.exact_amount_display()
                ));
            }
            near_primitives::transaction::Action::UniversalStateInit(universal_init_action) => {
                // Malformed bytes still derive an ID, so show it with the decode error
                // rather than failing the whole preview.
                push_state_init_info(
                    &mut info_str,
                    "universal",
                    near_primitives::utils::derive_universal_account_id(
                        &universal_init_action.state_init,
                    ),
                    universal_init_action.deposit,
                    near_primitives::universal_state_init::UniversalStateInit::from_raw(
                        &universal_init_action.state_init,
                        near_primitives::universal_state_init::DecodeMode::Strict,
                    )
                    .map(|state_init| {
                        serde_json::to_string_pretty(&state_init)
                            .expect("UniversalStateInit is always serializable")
                    })
                    .map_err(|err| err.to_string()),
                );
            }
        }
    }
    info_str.push_str("\n ");
    info_str
}

fn push_state_init_info(
    info_str: &mut String,
    kind: &str,
    account_id: near_primitives::types::AccountId,
    deposit: near_token::NearToken,
    state_init_json: Result<String, String>,
) {
    let (malformed_note, state_init_str) = match state_init_json {
        Ok(json) => ("", json),
        Err(err) => (
            " (malformed state init)",
            format!("malformed state init: {err}"),
        ),
    };
    info_str.push_str(&format!(
        "\n{:>5} {:<20}",
        "--",
        format!("create {kind} account <{account_id}>{malformed_note}:")
    ));
    info_str.push_str(&format!("\n{:>18} {:<12}: {}", "", "deposit", deposit));
    info_str.push_str(&format!(
        "\n{:>18} {:<12}: {}",
        "",
        "state-init",
        state_init_str.replace('\n', &format!("\n{:33}", ""))
    ));
}

// These methods have command-specific result messages, so avoid a misleading generic success message.
const METHODS_WITHOUT_GENERIC_SUCCESS_MESSAGE: &[&str] = &[
    "ft_transfer",
    "ft_transfer_call",
    "mt_transfer",
    "mt_transfer_call",
];

fn print_value_successful_transaction(
    transaction_info: near_primitives::views::FinalExecutionOutcomeView,
) -> String {
    match transaction_info.transaction {
        near_primitives::views::TransactionEnvelopeView::Signed(signed_tx_view) => {
            print_value_successful_signed_transaction(signed_tx_view)
        }
        near_primitives::views::TransactionEnvelopeView::Unsigned(ecc_tx_view) => {
            print_value_successful_ecc_transaction(ecc_tx_view)
        }
    }
}

fn print_value_successful_ecc_transaction(
    ecc_transaction_info: near_primitives::views::EccTransactionView,
) -> String {
    let mut info_str: String = String::from('\n');
    if ecc_transaction_info.state_init.is_some() {
        info_str.push_str(&format!(
            "\nThe external call carried a state init for universal account <{}>.",
            ecc_transaction_info.contract_id,
        ));
    }
    info_str.push_str(&format!(
        "\nThe external call to <{}> was accepted ({} byte payload).",
        ecc_transaction_info.contract_id,
        ecc_transaction_info.payload.len(),
    ));
    info_str.push('\n');
    info_str
}

fn print_value_successful_signed_transaction(
    signed_transaction_info: near_primitives::views::SignedTransactionView,
) -> String {
    let mut info_str: String = String::from('\n');
    for action in signed_transaction_info.actions {
        match action {
            near_primitives::views::ActionView::CreateAccount => {
                info_str.push_str(&format!(
                    "\nNew account <{}> has been successfully created.",
                    signed_transaction_info.receiver_id,
                ));
            }
            near_primitives::views::ActionView::DeployContract { code: _ } => {
                info_str.push_str("Contract code has been successfully deployed.");
            }
            near_primitives::views::ActionView::FunctionCall {
                method_name,
                args: _,
                gas: _,
                deposit: _,
            } => {
                if !METHODS_WITHOUT_GENERIC_SUCCESS_MESSAGE.contains(&method_name.as_str()) {
                    info_str.push_str(&format!(
                        "\nThe \"{}\" call to <{}> on behalf of <{}> succeeded.",
                        method_name,
                        signed_transaction_info.receiver_id,
                        signed_transaction_info.signer_id,
                    ));
                }
            }
            near_primitives::views::ActionView::Transfer { deposit } => {
                info_str.push_str(&format!(
                    "\n<{}> has transferred {} to <{}> successfully.",
                    signed_transaction_info.signer_id,
                    deposit.exact_amount_display(),
                    signed_transaction_info.receiver_id,
                ));
            }
            near_primitives::views::ActionView::Stake {
                stake,
                public_key: _,
            } => {
                if stake == near_token::NearToken::ZERO {
                    info_str.push_str(&format!(
                        "\nValidator <{}> successfully unstaked.",
                        signed_transaction_info.signer_id,
                    ));
                } else {
                    info_str.push_str(&format!(
                        "\nValidator <{}> has successfully staked {}.",
                        signed_transaction_info.signer_id,
                        stake.exact_amount_display(),
                    ));
                }
            }
            near_primitives::views::ActionView::AddKey {
                public_key,
                access_key: _,
            } => {
                info_str.push_str(&format!(
                    "\nAdded access key = {} to {}.",
                    public_key, signed_transaction_info.receiver_id,
                ));
            }
            near_primitives::views::ActionView::DeleteKey { public_key } => {
                info_str.push_str(&format!(
                    "\nAccess key <{}> for account <{}> has been successfully deleted.",
                    public_key, signed_transaction_info.signer_id,
                ));
            }
            near_primitives::views::ActionView::DeleteAccount { beneficiary_id: _ } => {
                info_str.push_str(&format!(
                    "\nAccount <{}> has been successfully deleted.",
                    signed_transaction_info.signer_id,
                ));
            }
            near_primitives::views::ActionView::Delegate {
                delegate_action,
                signature: _,
            } => {
                info_str.push_str(&format!(
                    "Actions delegated for <{}> completed successfully.",
                    delegate_action.sender_id,
                ));
            }
            near_primitives::views::ActionView::DelegateV2 {
                delegate_action,
                signature: _,
            } => {
                let sender_id = match delegate_action {
                    near_primitives::action::delegate::VersionedDelegateActionPayload::V2(
                        delegate_action,
                    ) => delegate_action.sender_id,
                };
                info_str.push_str(&format!(
                    "Actions delegated for <{sender_id}> completed successfully.",
                ));
            }
            near_primitives::views::ActionView::DeployGlobalContract { code: _ }
            | near_primitives::views::ActionView::DeployGlobalContractByAccountId { code: _ } => {
                info_str.push_str("Global contract has been successfully deployed.");
            }
            near_primitives::views::ActionView::UseGlobalContractByAccountId { account_id } => {
                info_str.push_str(&format!("Contract has been successfully deployed with the code from the global account <{account_id}>."));
            }
            near_primitives::views::ActionView::UseGlobalContract { code_hash } => {
                info_str.push_str(&format!("Contract has been successfully deployed with the code from the global hash <{code_hash}>."));
            }
            near_primitives::views::ActionView::DeterministicStateInit {
                code: _,
                data: _,
                deposit: _,
            } => {
                info_str.push_str(&format!(
                    "\nNew deterministic account <{}> has been successfully created.",
                    signed_transaction_info.receiver_id,
                ));
            }
            near_primitives::views::ActionView::TransferToGasKey {
                public_key,
                deposit,
            } => {
                info_str.push_str(&format!(
                    "\n<{}> has transferred {} to gas key <{}> successfully.",
                    signed_transaction_info.signer_id,
                    deposit.exact_amount_display(),
                    public_key,
                ));
            }
            near_primitives::views::ActionView::WithdrawFromGasKey { public_key, amount } => {
                info_str.push_str(&format!(
                    "\n<{}> has withdrawn {} from gas key <{}> successfully.",
                    signed_transaction_info.signer_id,
                    amount.exact_amount_display(),
                    public_key,
                ));
            }
            near_primitives::views::ActionView::UniversalStateInit {
                state_init: _,
                deposit: _,
            } => {
                info_str.push_str(&format!(
                    "\nNew universal account <{}> has been successfully created.",
                    signed_transaction_info.receiver_id,
                ));
            }
        }
    }
    info_str.push('\n');
    info_str
}

/// Returns the last known transaction status when the RPC timed out after the transaction was
/// accepted but before it reached the requested wait level. Other timeouts return `None`.
pub fn pending_transaction_status(
    err: &near_jsonrpc_client::errors::JsonRpcError<
        near_jsonrpc_client::methods::send_tx::RpcTransactionError,
    >,
) -> Option<&near_jsonrpc_client::methods::send_tx::RpcTransactionResponse> {
    match err.handler_error()? {
        near_jsonrpc_client::methods::send_tx::RpcTransactionError::TimeoutError(Some(
            near_jsonrpc_primitives::types::transactions::TimeoutErrorCause::Pending { status },
        )) => Some(status),
        _ => None,
    }
}

pub fn rpc_transaction_error(
    err: &near_jsonrpc_client::errors::JsonRpcError<
        near_jsonrpc_client::methods::send_tx::RpcTransactionError,
    >,
) -> color_eyre::Result<String> {
    match &err {
        near_jsonrpc_client::errors::JsonRpcError::TransportError(_rpc_transport_error) => {
            Ok("Transport error transaction".to_string())
        }
        near_jsonrpc_client::errors::JsonRpcError::ServerError(rpc_server_error) => match rpc_server_error {
            near_jsonrpc_client::errors::JsonRpcServerError::HandlerError(rpc_transaction_error) => match rpc_transaction_error {
                near_jsonrpc_client::methods::send_tx::RpcTransactionError::TimeoutError(_) => {
                    Ok("Timeout error transaction".to_string())
                }
                near_jsonrpc_client::methods::send_tx::RpcTransactionError::InvalidTransaction { context } => {
                    match convert_invalid_tx_error_to_cli_result(context) {
                        Ok(_) => Ok("".to_string()),
                        Err(err) => Err(err)
                    }
                }
                near_jsonrpc_client::methods::send_tx::RpcTransactionError::DoesNotTrackShard => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("RPC Server Error: {}", err))
                }
                near_jsonrpc_client::methods::send_tx::RpcTransactionError::RequestRouted{transaction_hash} => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("RPC Server Error for transaction with hash {}\n{}", transaction_hash, err))
                }
                near_jsonrpc_client::methods::send_tx::RpcTransactionError::UnknownTransaction{requested_transaction_hash} => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("RPC Server Error for transaction with hash {}\n{}", requested_transaction_hash, err))
                }
                near_jsonrpc_client::methods::send_tx::RpcTransactionError::InternalError{debug_info} => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("RPC Server Error: {}", debug_info))
                }
            }
            near_jsonrpc_client::errors::JsonRpcServerError::RequestValidationError(rpc_request_validation_error) => {
                color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Incompatible request with the server: {:#?}",  rpc_request_validation_error))
            }
            near_jsonrpc_client::errors::JsonRpcServerError::InternalError{ info } => {
                Ok(format!("Internal server error: {}", info.clone().unwrap_or_default()))
            }
            near_jsonrpc_client::errors::JsonRpcServerError::NonContextualError(rpc_error) => {
                color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Unexpected response: {}", rpc_error))
            }
            near_jsonrpc_client::errors::JsonRpcServerError::ResponseStatusError(json_rpc_server_response_status_error) => match json_rpc_server_response_status_error {
                near_jsonrpc_client::errors::JsonRpcServerResponseStatusError::Unauthorized => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("JSON RPC server requires authentication. Please, authenticate near CLI with the JSON RPC server you use."))
                }
                near_jsonrpc_client::errors::JsonRpcServerResponseStatusError::TooManyRequests => {
                    Ok("JSON RPC server is currently busy".to_string())
                }
                near_jsonrpc_client::errors::JsonRpcServerResponseStatusError::Unexpected{status} => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("JSON RPC server responded with an unexpected status code: {}", status))
                }
                near_jsonrpc_client::errors::JsonRpcServerResponseStatusError::BadRequest => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("JSON RPC server responded with a bad request. Please, check your request parameters."))
                }
                near_jsonrpc_client::errors::JsonRpcServerResponseStatusError::TimeoutError => {
                    Ok("Timeout error while sending a request to the JSON RPC server".to_string())
                }
                near_jsonrpc_client::errors::JsonRpcServerResponseStatusError::ServiceUnavailable => {
                    Ok("JSON RPC server is currently unavailable".to_string())
                }
            }
        }
    }
}

pub fn convert_action_error_to_cli_result(
    action_error: &near_primitives::errors::ActionError,
) -> crate::CliResult {
    match &action_error.kind {
        near_primitives::errors::ActionErrorKind::AccountAlreadyExists { account_id } => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
                "Error: Create Account action tries to create an account with account ID <{}> which already exists in the storage.",
                account_id
            ))
        }
        near_primitives::errors::ActionErrorKind::AccountDoesNotExist { account_id } => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
                "Error: TX receiver ID <{}> doesn't exist (but action is not \"Create Account\").",
                account_id
            ))
        }
        near_primitives::errors::ActionErrorKind::CreateAccountOnlyByRegistrar {
            account_id: _,
            registrar_account_id: _,
            predecessor_id: _,
        } => color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
            "Error: A top-level account ID can only be created by registrar."
        )),
        near_primitives::errors::ActionErrorKind::CreateAccountNotAllowed {
            account_id,
            predecessor_id,
        } => color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
            "Error: A newly created account <{}> must be under a namespace of the creator account <{}>.",
            account_id,
            predecessor_id
        )),
        near_primitives::errors::ActionErrorKind::ActorNoPermission {
            account_id: _,
            actor_id: _,
        } => color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
            "Error: Administrative actions can be proceed only if sender=receiver or the first TX action is a \"Create Account\" action."
        )),
        near_primitives::errors::ActionErrorKind::DeleteKeyDoesNotExist {
            account_id,
            public_key,
        } => color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
            "Error: Account <{}>  tries to remove an access key <{}> that doesn't exist.",
            account_id,
            public_key
        )),
        near_primitives::errors::ActionErrorKind::AddKeyAlreadyExists {
            account_id,
            public_key,
        } => color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
            "Error: Public key <{}> is already used for an existing account ID <{}>.",
            public_key,
            account_id
        )),
        near_primitives::errors::ActionErrorKind::DeleteAccountStaking { account_id } => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
                "Error: Account <{}> is staking and can not be deleted",
                account_id
            ))
        }
        near_primitives::errors::ActionErrorKind::LackBalanceForState { account_id, amount } => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
                "Error: Receipt action can't be completed, because the remaining balance will not be enough to cover storage.\nAn account which needs balance: <{}>\nBalance required to complete the action: <{}>",
                account_id,
                amount.exact_amount_display()
            ))
        }
        near_primitives::errors::ActionErrorKind::TriesToUnstake { account_id } => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
                "Error: Account <{}> is not yet staked, but tries to unstake.",
                account_id
            ))
        }
        near_primitives::errors::ActionErrorKind::TriesToStake {
            account_id,
            stake,
            locked: _,
            balance,
        } => color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
            "Error: Account <{}> doesn't have enough balance ({}) to increase the stake ({}).",
            account_id,
            balance.exact_amount_display(),
            stake.exact_amount_display()
        )),
        near_primitives::errors::ActionErrorKind::InsufficientStake {
            account_id: _,
            stake,
            minimum_stake,
        } => color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
            "Error: Insufficient stake {}.\nThe minimum rate must be {}.",
            stake.exact_amount_display(),
            minimum_stake.exact_amount_display()
        )),
        near_primitives::errors::ActionErrorKind::FunctionCallError(function_call_error_ser) => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
                "Error: An error occurred during a `FunctionCall` action.\n{:?}",
                function_call_error_ser
            ))
        }
        near_primitives::errors::ActionErrorKind::NewReceiptValidationError(
            receipt_validation_error,
        ) => color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
            "Error: Error occurs when a new `ActionReceipt` created by the `FunctionCall` action fails.\n{:?}",
            receipt_validation_error
        )),
        near_primitives::errors::ActionErrorKind::OnlyImplicitAccountCreationAllowed {
            account_id: _,
        } => color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
            "Error: `CreateAccount` action is called on hex-characters account of length 64.\nSee implicit account creation NEP: https://github.com/nearprotocol/NEPs/pull/71"
        )),
        near_primitives::errors::ActionErrorKind::DeleteAccountWithLargeState { account_id } => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
                "Error: Delete account <{}> whose state is large is temporarily banned.",
                account_id
            ))
        }
        near_primitives::errors::ActionErrorKind::DelegateActionInvalidSignature => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
                "Error: Invalid Signature on DelegateAction"
            ))
        }
        near_primitives::errors::ActionErrorKind::DelegateActionSenderDoesNotMatchTxReceiver {
            sender_id,
            receiver_id,
        } => color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
            "Error: Delegate Action sender {sender_id} does not match transaction receiver {receiver_id}"
        )),
        near_primitives::errors::ActionErrorKind::DelegateActionExpired => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: DelegateAction Expired"))
        }
        near_primitives::errors::ActionErrorKind::DelegateActionAccessKeyError(_) => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
                "Error: The given public key doesn't exist for the sender"
            ))
        }
        near_primitives::errors::ActionErrorKind::DelegateActionInvalidNonce {
            delegate_nonce,
            ak_nonce,
        } => color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
            "Error: DelegateAction Invalid Delegate Nonce: {delegate_nonce} ak_nonce: {ak_nonce}"
        )),
        near_primitives::errors::ActionErrorKind::DelegateActionNonceTooLarge {
            delegate_nonce,
            upper_bound,
        } => color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
            "Error: DelegateAction Invalid Delegate Nonce: {delegate_nonce} upper bound: {upper_bound}"
        )),
        near_primitives::errors::ActionErrorKind::GlobalContractDoesNotExist { identifier } => {
            let identifier = match identifier {
                near_primitives::action::GlobalContractIdentifier::CodeHash(hash) => {
                    format!("hash<{hash}>")
                }
                near_primitives::action::GlobalContractIdentifier::AccountId(account_id) => {
                    format!("account id<{account_id}>")
                }
            };
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
                "Error: Global contract with identifier {} does not exist.",
                identifier
            ))
        }
        near_primitives::errors::ActionErrorKind::GasKeyDoesNotExist {
            account_id,
            public_key,
        } => color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
            "Error: Gas key <{}> does not exist for account <{}>.",
            public_key,
            account_id
        )),
        near_primitives::errors::ActionErrorKind::InsufficientGasKeyBalance {
            account_id,
            public_key,
            balance,
            ..
        } => color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
            "Error: Gas key <{}> for account <{}> has insufficient balance ({}).",
            public_key,
            account_id,
            balance.exact_amount_display()
        )),
        near_primitives::errors::ActionErrorKind::GasKeyBalanceTooHigh {
            account_id,
            public_key,
            balance,
        } => {
            let key_info = match public_key {
                Some(pk) => format!("gas key <{pk}>"),
                None => "gas keys".to_string(),
            };
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
                "Error: Balance ({}) of {} for account <{}> is too high to perform this action.",
                balance.exact_amount_display(),
                key_info,
                account_id
            ))
        }
        near_primitives::errors::ActionErrorKind::DelegateActionInvalidNonceIndex {
            nonce_index,
            num_nonces,
        } => color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
            "Error: Delegate action used gas-key nonce index {} but the key only has {} nonce(s).",
            nonce_index,
            num_nonces
        )),
        near_primitives::errors::ActionErrorKind::TotalNumberOfGasKeyNoncesRemovedExceeded {
            number_of_nonces,
            limit,
        } => color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
            "Error: Number of Gas Key nonces removed <{}> exceeded the per-receipt limit <{}>",
            number_of_nonces,
            limit
        )),
        near_primitives::errors::ActionErrorKind::TotalPromiseInputSizeExceeded { size, limit } => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
                "Error: The total size ({}) of the promise inputs exceeded the limit ({}).",
                size,
                limit
            ))
        }
        near_primitives::errors::ActionErrorKind::ReceiptStorageProofSizeExceeded { limit } => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
                "Error: The storage proof size of the receipt exceeded the limit ({}).",
                limit
            ))
        }
        near_primitives::errors::ActionErrorKind::MalformedUniversalStateInit => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
                "Error: Malformed UniversalStateInit."
            ))
        }
        near_primitives::errors::ActionErrorKind::AccountNotInitialized { account_id } => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
                "Error: Account <{}> is not initialized.",
                account_id
            ))
        }
        near_primitives::errors::ActionErrorKind::ReservedMethodName { method_name } => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
                "Error: Call to a protocol-reserved method name <{}>.",
                method_name
            ))
        }
    }
}

pub fn convert_invalid_tx_error_to_cli_result(
    invalid_tx_error: &near_primitives::errors::InvalidTxError,
) -> crate::CliResult {
    match invalid_tx_error {
        near_primitives::errors::InvalidTxError::InvalidAccessKeyError(invalid_access_key_error) => {
            match invalid_access_key_error {
                near_primitives::errors::InvalidAccessKeyError::AccessKeyNotFound{account_id, public_key} => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Public key {} doesn't exist for the account <{}>.", public_key, account_id))
                },
                near_primitives::errors::InvalidAccessKeyError::ReceiverMismatch{tx_receiver, ak_receiver} => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Transaction for <{}> doesn't match the access key for <{}>.", tx_receiver, ak_receiver))
                },
                near_primitives::errors::InvalidAccessKeyError::MethodNameMismatch{method_name} => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Transaction method name <{}> isn't allowed by the access key.", method_name))
                },
                near_primitives::errors::InvalidAccessKeyError::RequiresFullAccess => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Transaction requires a full permission access key."))
                },
                near_primitives::errors::InvalidAccessKeyError::NotEnoughAllowance{account_id, public_key, allowance, cost} => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Access Key <{}> for account <{}> does not have enough allowance ({}) to cover transaction cost ({}).",
                        public_key,
                        account_id,
                        allowance.exact_amount_display(),
                        cost.exact_amount_display(),
                    ))
                },
                near_primitives::errors::InvalidAccessKeyError::DepositWithFunctionCall => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Having a deposit with a function call action is not allowed with a function call access key."))
                }
                near_primitives::errors::InvalidAccessKeyError::DelegateActionRequiresNonGasKey => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: A delegate action signed with a plain access-key nonce must not be signed by a gas key."))
                }
                near_primitives::errors::InvalidAccessKeyError::DelegateActionRequiresGasKey => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: A delegate action signed with a gas-key nonce must be signed by a gas key."))
                }
            }
        },
        near_primitives::errors::InvalidTxError::InvalidSignerId { signer_id } => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: TX signer ID <{}> is not in a valid format or does not satisfy requirements\nSee \"near_runtime_utils::utils::is_valid_account_id\".", signer_id))
        },
        near_primitives::errors::InvalidTxError::SignerDoesNotExist { signer_id } => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: TX signer ID <{}> is not found in the storage.", signer_id))
        },
        near_primitives::errors::InvalidTxError::InvalidNonce { tx_nonce, ak_nonce } => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Transaction nonce ({}) must be account[access_key].nonce ({}) + 1.", tx_nonce, ak_nonce))
        },
        near_primitives::errors::InvalidTxError::NonceTooLarge { tx_nonce, upper_bound } => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Transaction nonce ({}) is larger than the upper bound ({}) given by the block height.", tx_nonce, upper_bound))
        },
        near_primitives::errors::InvalidTxError::InvalidReceiverId { receiver_id } => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: TX receiver ID ({}) is not in a valid format or does not satisfy requirements\nSee \"near_runtime_utils::is_valid_account_id\".", receiver_id))
        },
        near_primitives::errors::InvalidTxError::InvalidSignature => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: TX signature is not valid"))
        },
        near_primitives::errors::InvalidTxError::NotEnoughBalance {signer_id, balance, cost} => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Account <{}> does not have enough balance ({}) to cover TX cost ({}).",
                signer_id,
                balance.exact_amount_display(),
                cost.exact_amount_display()
            ))
        },
        near_primitives::errors::InvalidTxError::LackBalanceForState {signer_id, amount} => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Signer account <{}> doesn't have enough balance ({}) after transaction.",
                signer_id,
                amount.exact_amount_display()
            ))
        },
        near_primitives::errors::InvalidTxError::CostOverflow => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: An integer overflow occurred during transaction cost estimation."))
        },
        near_primitives::errors::InvalidTxError::InvalidChain => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Transaction parent block hash doesn't belong to the current chain."))
        },
        near_primitives::errors::InvalidTxError::Expired => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Transaction has expired."))
        },
        near_primitives::errors::InvalidTxError::ActionsValidation(actions_validation_error) => {
            match actions_validation_error {
                near_primitives::errors::ActionsValidationError::DeleteActionMustBeFinal => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: The delete action must be the final action in transaction."))
                },
                near_primitives::errors::ActionsValidationError::TotalPrepaidGasExceeded {total_prepaid_gas, limit} => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: The total prepaid gas ({}) for all given actions exceeded the limit ({}).",
                    total_prepaid_gas,
                    limit
                    ))
                },
                near_primitives::errors::ActionsValidationError::TotalNumberOfActionsExceeded {total_number_of_actions, limit} => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: The number of actions ({}) exceeded the given limit ({}).", total_number_of_actions, limit))
                },
                near_primitives::errors::ActionsValidationError::AddKeyMethodNamesNumberOfBytesExceeded {total_number_of_bytes, limit} => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: The total number of bytes ({}) of the method names exceeded the limit ({}) in a Add Key action.", total_number_of_bytes, limit))
                },
                near_primitives::errors::ActionsValidationError::AddKeyMethodNameLengthExceeded {length, limit} => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: The length ({}) of some method name exceeded the limit ({}) in a Add Key action.", length, limit))
                },
                near_primitives::errors::ActionsValidationError::IntegerOverflow => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Integer overflow."))
                },
                near_primitives::errors::ActionsValidationError::InvalidAccountId {account_id} => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Invalid account ID <{}>.", account_id))
                },
                near_primitives::errors::ActionsValidationError::ContractSizeExceeded {size, limit} => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: The size ({}) of the contract code exceeded the limit ({}) in a DeployContract action.", size, limit))
                },
                near_primitives::errors::ActionsValidationError::FunctionCallMethodNameLengthExceeded {length, limit} => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: The length ({}) of the method name exceeded the limit ({}) in a Function Call action.", length, limit))
                },
                near_primitives::errors::ActionsValidationError::FunctionCallArgumentsLengthExceeded {length, limit} => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: The length ({}) of the arguments exceeded the limit ({}) in a Function Call action.", length, limit))
                },
                near_primitives::errors::ActionsValidationError::UnsuitableStakingKey {public_key} => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: An attempt to stake with a public key <{}> that is not convertible to ristretto.", public_key))
                },
                near_primitives::errors::ActionsValidationError::FunctionCallZeroAttachedGas => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: The attached amount of gas in a FunctionCall action has to be a positive number."))
                }
                near_primitives::errors::ActionsValidationError::DelegateActionMustBeOnlyOne => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: The transaction contains more than one delegation action"))
                }
                near_primitives::errors::ActionsValidationError::UnsupportedProtocolFeature { protocol_feature, version } => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Protocol Feature {} is unsupported in version {}", protocol_feature, version))
                }
                near_primitives::errors::ActionsValidationError::InvalidDeterministicStateInitReceiver { receiver_id, derived_id } => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Invalid reciever account id <{}> for deterministic account id <{}>.", receiver_id, derived_id))
                },
                near_primitives::errors::ActionsValidationError::DeterministicStateInitKeyLengthExceeded { length, limit } => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: DeterministicStateInit key length is {} but the limit is {}.", length, limit))
                },
                near_primitives::errors::ActionsValidationError::DeterministicStateInitValueLengthExceeded { length, limit } => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: DeterministicStateInit contains value of length {} but at most {} is allowed.", length, limit))
                },
                near_primitives::errors::ActionsValidationError::GasKeyInvalidNumNonces { requested_nonces, limit } => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Gas key requested invalid number of nonces: {} (must be between 1 and {}).", requested_nonces, limit))
                },
                near_primitives::errors::ActionsValidationError::AddGasKeyWithNonZeroBalance { balance } => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Adding a gas key with non-zero balance is not allowed: balance = {}.", balance.exact_amount_display()))
                },
                near_primitives::errors::ActionsValidationError::GasKeyFunctionCallAllowanceNotAllowed => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Gas keys with FunctionCall permission cannot have an allowance set."))
                },
                near_primitives::errors::ActionsValidationError::TotalNumberOfDeployActionsExceeded { number_of_deploy_actions, limit } => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: The combined number of DeployContract and DeployGlobalContract actions ({}) in one receipt exceeded the limit ({}).", number_of_deploy_actions, limit))
                },
                near_primitives::errors::ActionsValidationError::FunctionCallEmptyMethodName => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: The method name is empty in a Function Call action."))
                },
                near_primitives::errors::ActionsValidationError::InvalidUniversalStateInitReceiver { receiver_id, derived_id } => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Invalid receiver account id <{}> for universal account id <{}>.", receiver_id, derived_id))
                },
                near_primitives::errors::ActionsValidationError::UniversalStateInitKeyLengthExceeded { length, limit } => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: UniversalStateInit key length is {} but the limit is {}.", length, limit))
                },
                near_primitives::errors::ActionsValidationError::UniversalStateInitValueLengthExceeded { length, limit } => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: UniversalStateInit contains value of length {} but at most {} is allowed.", length, limit))
                },
                near_primitives::errors::ActionsValidationError::MalformedUniversalStateInit => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Malformed UniversalStateInit."))
                },
                near_primitives::errors::ActionsValidationError::TransferToUniversalAccountNotAllowed { account_id } => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Transfer to universal account id ({}) is not allowed in this protocol version", account_id))
                },
                near_primitives::errors::ActionsValidationError::RemovedProtocolFeature { protocol_feature, version } => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Protocol Feature {} is no longer supported in version {}", protocol_feature, version))
                },
                near_primitives::errors::ActionsValidationError::WithdrawFromGasKeyNotAllowedInDelegate => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: A WithdrawFromGasKey action is not allowed in a delegate action."))
                },
                near_primitives::errors::ActionsValidationError::TotalNumberOfGasKeyNoncesAddedExceeded { number_of_nonces, limit } => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: The combined number of gas key nonces ({}) in one receipt exceeded the limit ({}).", number_of_nonces, limit))

                },
                near_primitives::errors::ActionsValidationError::TotalNumberOfStateInitKeysExceeded { number_of_keys, limit } => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: The combined number of state init access keys ({}) in one receipt exceeded the limit ({}).", number_of_keys, limit))
                },
                near_primitives::errors::ActionsValidationError::TotalNumberOfStateInitEntriesExceeded { number_of_entries, limit } => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: The combined number of state init entries ({}) in one receipt exceeded the limit ({}).", number_of_entries, limit))
                },
            }
        },
        near_primitives::errors::InvalidTxError::TransactionSizeExceeded { size, limit } => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: The size ({}) of serialized transaction exceeded the limit ({}).", size, limit))
        }
        near_primitives::errors::InvalidTxError::InvalidTransactionVersion => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Invalid transaction version"))
        },
        near_primitives::errors::InvalidTxError::StorageError(error) => match error {
            near_primitives::errors::StorageError::StorageInternalError => color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Internal storage error")),
            near_primitives::errors::StorageError::MissingTrieValue(missing_trie_value) => color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Requested trie value by its hash ({}) which is missing in the storage", missing_trie_value.hash)),
            near_primitives::errors::StorageError::UnexpectedTrieValue => color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Unexpected trie value")),
            near_primitives::errors::StorageError::StorageInconsistentState(message) => color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: The storage is in the inconsistent state: {}", message)),
            near_primitives::errors::StorageError::FlatStorageBlockNotSupported(message) => color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: The block is not supported by flat storage: {}", message)),
            near_primitives::errors::StorageError::MemTrieLoadingError(message) =>  color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: The trie is not loaded in memory: {}", message)),
            near_primitives::errors::StorageError::RecordingBudgetExceeded { limit } => color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: The trie read would exceed the storage proof recording budget <{}>", limit)),
        },
        near_primitives::errors::InvalidTxError::ShardCongested { shard_id, congestion_level } => color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: The shard ({shard_id}) is too congested ({congestion_level:.2}/1.00) and can't accept new transaction")),
        near_primitives::errors::InvalidTxError::ShardStuck { shard_id, missed_chunks } => color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: The shard ({shard_id}) is {missed_chunks} blocks behind and can't accept new transaction until it will be in the sync")),
        near_primitives::errors::InvalidTxError::InvalidNonceIndex { tx_nonce_index, num_nonces } => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Invalid nonce_index {:?} for key with {} nonces.", tx_nonce_index, num_nonces))
        }
        near_primitives::errors::InvalidTxError::NotEnoughGasKeyBalance { signer_id, balance, cost } => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Gas key for <{}> does not have enough balance ({}) for gas cost ({}).",
                signer_id,
                balance.exact_amount_display(),
                cost.exact_amount_display()
            ))
        }
        near_primitives::errors::InvalidTxError::NotEnoughBalanceForDeposit { signer_id, balance, cost, .. } => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Sender <{}> does not have enough balance ({}) to cover deposit cost ({}).",
                signer_id,
                balance.exact_amount_display(),
                cost.exact_amount_display()
            ))
        }
        near_primitives::errors::InvalidTxError::ContractNotFound { contract_id } => {
            color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!("Error: Target account <{}> of ECC call doesn't exist or doesn't have a contract.", contract_id))
        }
        near_primitives::errors::InvalidTxError::ExternalCallChunkShareReached { share } => {
            match share {
                near_primitives::errors::ExternalCallChunkLimit::Compute { used, limit } => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
                        "Error: Other external calls already in the chunk used <{}>, reaching their share <{}> of the chunk's compute limit.",
                        used,
                        limit
                    ))
                },
                near_primitives::errors::ExternalCallChunkLimit::StorageProof { used, limit } => {
                    color_eyre::eyre::Result::Err(color_eyre::eyre::eyre!(
                        "Error: Other external calls already in the chunk used <{}>, reaching their share <{}> of the chunk's storage proof limit.",
                        used,
                        limit
                    ))
                }
           }


        }
    }
}

fn get_near_usd_exchange_rate(coingecko_url: &url::Url) -> color_eyre::Result<f64> {
    #[derive(serde::Deserialize)]
    struct CoinGeckoResponse {
        near: CoinGeckoNearData,
    }

    #[derive(serde::Deserialize)]
    struct CoinGeckoNearData {
        usd: f64,
    }

    let coingecko_exchange_rate_api_url =
        coingecko_url.join("api/v3/simple/price?ids=near&vs_currencies=usd")?;
    let mut last_error_message = String::new();

    for _ in 0..10 {
        match reqwest::blocking::get(coingecko_exchange_rate_api_url.clone()) {
            Ok(response) => match response.json::<CoinGeckoResponse>() {
                Ok(parsed_body) => return Ok(parsed_body.near.usd),
                Err(err) => {
                    last_error_message =
                        format!("Failed to parse the response from Coingecko API as JSON: {err}");
                }
            },
            Err(err) => {
                last_error_message =
                    format!("Failed to get the response from Coingecko API: {err}");
            }
        }

        std::thread::sleep(std::time::Duration::from_millis(100));
    }

    Err(color_eyre::eyre::eyre!(last_error_message))
}

fn calculate_usd_amount(tokens: u128, price: f64) -> Option<rust_decimal::Decimal> {
    let tokens_decimal = rust_decimal::Decimal::from_u128(tokens)?;
    let price_decimal = rust_decimal::Decimal::from_f64(price)?;

    let divisor = rust_decimal::Decimal::from_u128(10u128.pow(24))?;
    let tokens_decimal = tokens_decimal / divisor;

    Some(tokens_decimal * price_decimal)
}

fn should_print_quiet_return_value(
    bytes_result: &[u8],
    suppress_function_return_value: bool,
) -> bool {
    let is_full_refund = serde_json::from_slice::<String>(bytes_result)
        .ok()
        .and_then(|amount| amount.parse::<u128>().ok())
        .is_some_and(|amount| amount == 0);

    !suppress_function_return_value || !is_full_refund
}

pub fn print_transaction_status(
    transaction_info: &near_primitives::views::FinalExecutionOutcomeView,
    network_config: &crate::config::NetworkConfig,
    verbosity: crate::Verbosity,
    // Set when the command prints a replacement recap instead of the function return value.
    suppress_function_return_value: bool,
) -> crate::CliResult {
    let near_usd_exchange_rate: Option<Result<f64, color_eyre::eyre::Error>> = network_config
        .coingecko_url
        .as_ref()
        .map(get_near_usd_exchange_rate);

    let mut transaction_info = std::borrow::Cow::Borrowed(transaction_info);
    let mut success_data = String::new();
    #[allow(unused_assignments)]
    let mut return_value = String::new();
    let mut returned_value_bytes: Vec<u8> = Vec::new();

    let retries_number = 5;
    let mut retries = (1..=retries_number).rev();
    let mut status = transaction_info.status.clone();
    let result = loop {
        match &status {
            near_primitives::views::FinalExecutionStatus::NotStarted
            | near_primitives::views::FinalExecutionStatus::Started => {
                let message =
                    if let near_primitives::views::FinalExecutionStatus::NotStarted = &status {
                        "The execution has not yet started."
                    } else {
                        "The execution has started and still going."
                    };

                if let Some(retries_left) = retries.next() {
                    crate::transaction_signature_options::send::sleep_before_retry(format!(
                        "{} ({} Will retry {} more times)",
                        network_config.rpc_url,
                        message.red(),
                        retries_left
                    ));
                } else if let crate::Verbosity::Quiet = verbosity {
                    return Ok(());
                } else {
                    tracing::warn!(
                        parent: &tracing::Span::none(),
                        "{}{}",
                        message.red(),
                        indent_payload(&format!(
                            "\nPlease, check the transaction status later using the transaction ID: {}",
                            transaction_info.transaction_outcome.id
                        )).yellow()
                    );
                    return Ok(());
                }

                let rpc_transaction_response =
                    crate::commands::transaction::view_status::get_transaction_info(
                        network_config,
                        transaction_info.transaction_outcome.id,
                    )?;

                if let Some(final_execution_outcome) =
                    &rpc_transaction_response.final_execution_outcome
                {
                    transaction_info =
                        std::borrow::Cow::Owned(final_execution_outcome.clone().into_outcome());
                    status = transaction_info.status.clone();
                }
            }
            near_primitives::views::FinalExecutionStatus::Failure(tx_execution_error) => {
                break match tx_execution_error {
                    near_primitives::errors::TxExecutionError::ActionError(action_error) => {
                        convert_action_error_to_cli_result(action_error)
                    }
                    near_primitives::errors::TxExecutionError::InvalidTxError(invalid_tx_error) => {
                        convert_invalid_tx_error_to_cli_result(invalid_tx_error)
                    }
                };
            }
            near_primitives::views::FinalExecutionStatus::SuccessValue(bytes_result) => {
                if let crate::Verbosity::Quiet = verbosity {
                    if should_print_quiet_return_value(bytes_result, suppress_function_return_value)
                    {
                        std::io::stdout().write_all(bytes_result)?;
                    }
                    return Ok(());
                };
                returned_value_bytes.append(&mut bytes_result.clone());
                return_value = if bytes_result.is_empty() {
                    "Empty return value".to_string()
                } else if let Ok(json_result) =
                    serde_json::from_slice::<serde_json::Value>(bytes_result)
                {
                    serde_json::to_string_pretty(&json_result)?
                } else if let Ok(string_result) = String::from_utf8(bytes_result.clone()) {
                    string_result
                } else {
                    "The returned value is not printable (binary data)".to_string()
                };
                success_data.push_str(&return_value);
                break Ok(());
            }
        };
    };

    let mut transaction_execution_info = String::new();
    let mut total_gas_burnt = transaction_info.transaction_outcome.outcome.gas_burnt;
    let mut total_tokens_burnt = transaction_info.transaction_outcome.outcome.tokens_burnt;

    let mut logs_info = String::new();

    for receipt in &transaction_info.receipts_outcome {
        total_gas_burnt = total_gas_burnt
            .checked_add(receipt.outcome.gas_burnt)
            .context("overflow while adding transaction status total gas")?;
        total_tokens_burnt = total_tokens_burnt
            .checked_add(receipt.outcome.tokens_burnt)
            .context("overflow while adding transaction status total tokens burnt")?;

        let header = if let near_primitives::views::ExecutionStatusView::Failure(_) =
            receipt.outcome.status
        {
            format!("Logs [{}] (failed):", receipt.outcome.executor_id)
                .red()
                .to_string()
        } else {
            format!("Logs [{}]:", receipt.outcome.executor_id)
                .cyan()
                .to_string()
        };
        if receipt.outcome.logs.is_empty() {
            logs_info.push_str(&format!("\n{header}   {}", "No logs".dimmed()));
        } else {
            logs_info.push_str(&format!("\n{header}"));
            logs_info.push_str(&format!("\n  {}", receipt.outcome.logs.join("\n  ")));
        };
    }

    transaction_execution_info.push_str(&format!("\nGas used: {total_gas_burnt}"));

    transaction_execution_info.push_str(&format!(
        "\nTransaction fee: {}{}",
        total_tokens_burnt.exact_amount_display(),
        match near_usd_exchange_rate {
            Some(Ok(exchange_rate)) => calculate_usd_amount(total_tokens_burnt.as_yoctonear(), exchange_rate).map_or_else(
                || format!(" (USD equivalent is too big to be displayed, using ${exchange_rate:.2} USD/NEAR exchange rate)"),
                |amount| format!(" (approximately ${amount:.8} USD, using ${exchange_rate:.2} USD/NEAR exchange rate)")
            ),
            Some(Err(err)) => format!(" (USD equivalent is unavailable due to an error: {err})"),
            None => String::new(),
        }
    ));

    transaction_execution_info.push_str(&format!(
        "\nTransaction ID: {id}\nTo see the transaction in the transaction explorer, please open this url in your browser:\n{path}{id}\n ",
        id=transaction_info.transaction_outcome.id,
        path=network_config.explorer_transaction_url
    ));

    if success_data.is_empty() {
        tracing::error!(
            parent: &tracing::Span::none(),
            "Transaction failed{}",
            crate::common::indent_payload(&transaction_execution_info)
        );
    } else {
        tracing::info!(
            parent: &tracing::Span::none(),
            "Transaction Execution Info:{}",
            crate::common::indent_payload(&transaction_execution_info)
        );
    }

    if let near_primitives::views::TransactionEnvelopeView::Signed(ref signed_tx_view) =
        transaction_info.transaction
        && signed_tx_view.actions.iter().any(|action| {
            matches!(
                action,
                near_primitives::views::ActionView::FunctionCall { .. }
            )
        })
    {
        tracing::info!(
            parent: &tracing::Span::none(),
            "Function execution logs:{}",
            crate::common::indent_payload(&format!("{logs_info}\n "))
        );
        if result.is_ok() && !suppress_function_return_value {
            if returned_value_bytes.is_empty() {
                tracing::info!(
                    parent: &tracing::Span::none(),
                    "Function execution return value:\n{}",
                    crate::common::indent_payload("Empty return value\n ")
                );
            } else {
                suspend_tracing_indicatif(|| {
                    eprintln!("\nFunction execution return value (printed to stdout):")
                });
                suspend_tracing_indicatif(|| println!("{return_value}"));
            }
        }
    }

    if !success_data.is_empty() {
        suspend_tracing_indicatif(|| {
            eprintln!(
                "{}",
                print_value_successful_transaction(transaction_info.clone().into_owned())
            )
        });
    }

    result
}

pub fn save_access_key_to_keychain_or_save_to_legacy_keychain(
    network_config: crate::config::NetworkConfig,
    credentials_home_dir: std::path::PathBuf,
    key_pair_properties_buf: &str,
    public_key: &near_crypto::PublicKey,
    account_id: &str,
) -> color_eyre::eyre::Result<String> {
    match save_access_key_to_keychain(
        network_config.clone(),
        key_pair_properties_buf,
        public_key,
        account_id,
    ) {
        Ok(message) => Ok(message),
        Err(err) => {
            let info_str = format!(
                "{}\n{}\n",
                format!("Failed to save the access key <{public_key}> to the keychain.\n{err}")
                    .red(),
                "The data for the access key will be stored in the legacy keychain.".red()
            );
            tracing::warn!(
                parent: &tracing::Span::none(),
                "\n{}",
                indent_payload(&info_str)
            );
            save_access_key_to_legacy_keychain(
                network_config.clone(),
                credentials_home_dir,
                key_pair_properties_buf,
                public_key,
                account_id,
            )
        }
    }
}

pub fn save_access_key_to_keychain(
    network_config: crate::config::NetworkConfig,
    key_pair_properties_buf: &str,
    public_key: &near_crypto::PublicKey,
    account_id: &str,
) -> color_eyre::eyre::Result<String> {
    let keychain_key_id = near_crypto::PublicKeyHandle::from(public_key).to_string();
    let service_name = std::borrow::Cow::Owned(format!(
        "near-{}-{}",
        network_config.network_name, account_id
    ));

    keyring::Entry::new(&service_name, &format!("{account_id}:{keychain_key_id}"))
        .wrap_err("Failed to open keychain")?
        .set_password(key_pair_properties_buf)
        .wrap_err("Failed to save password to keychain. You may need to install the secure keychain package by following this instruction: https://github.com/jaraco/keyring#using-keyring-on-headless-linux-systems")?;

    Ok("The data for the access key is saved in the keychain".to_string())
}

pub fn save_access_key_to_legacy_keychain(
    network_config: crate::config::NetworkConfig,
    credentials_home_dir: std::path::PathBuf,
    key_pair_properties_buf: &str,
    public_key: &near_crypto::PublicKey,
    account_id: &str,
) -> color_eyre::eyre::Result<String> {
    let dir_name = network_config.network_name.as_str();
    let keychain_key_id = near_crypto::PublicKeyHandle::from(public_key).to_string();
    let file_with_key_name: std::path::PathBuf =
        format!("{}.json", keychain_key_id.replace(':', "_")).into();
    let mut path_with_key_name = std::path::PathBuf::from(&credentials_home_dir);
    path_with_key_name.push(dir_name);
    path_with_key_name.push(account_id);
    std::fs::create_dir_all(&path_with_key_name)?;
    path_with_key_name.push(file_with_key_name);
    let message_1 = if path_with_key_name.exists() {
        format!(
            "The file: {} already exists! Therefore it was not overwritten.",
            path_with_key_name.display()
        )
    } else {
        std::fs::File::create(&path_with_key_name)
            .wrap_err_with(|| format!("Failed to create file: {path_with_key_name:?}"))?
            .write(key_pair_properties_buf.as_bytes())
            .wrap_err_with(|| format!("Failed to write to file: {path_with_key_name:?}"))?;
        format!(
            "The data for the access key is saved in a file {}",
            path_with_key_name.display()
        )
    };

    let file_with_account_name: std::path::PathBuf = format!("{account_id}.json").into();
    let mut path_with_account_name = std::path::PathBuf::from(&credentials_home_dir);
    path_with_account_name.push(dir_name);
    path_with_account_name.push(file_with_account_name);
    if path_with_account_name.exists() {
        Ok(format!(
            "{}\nThe file: {} already exists! Therefore it was not overwritten.",
            message_1,
            path_with_account_name.display()
        ))
    } else {
        std::fs::File::create(&path_with_account_name)
            .wrap_err_with(|| format!("Failed to create file: {path_with_account_name:?}"))?
            .write(key_pair_properties_buf.as_bytes())
            .wrap_err_with(|| format!("Failed to write to file: {path_with_account_name:?}"))?;
        Ok(format!(
            "{}\nThe data for the access key is saved in a file {}",
            message_1,
            path_with_account_name.display()
        ))
    }
}

pub fn is_cli_mode_flag(arg: &str) -> bool {
    matches!(arg, "--offline" | "--quiet" | "--teach-me")
}

pub fn try_external_subcommand_execution(error: clap::Error) -> CliResult {
    let (subcommand, args) = {
        let mut args = std::env::args()
            .skip(1)
            .skip_while(|arg| is_cli_mode_flag(arg));
        let subcommand = args
            .next()
            .ok_or_else(|| color_eyre::eyre::eyre!("subcommand is not provided"))?;
        (subcommand, args.collect::<Vec<String>>())
    };
    let is_top_level_command_known = crate::commands::TopLevelCommandDiscriminants::iter()
        .map(|x| format!("{:?}", x).to_lowercase())
        .any(|x| x == subcommand);
    if is_top_level_command_known {
        error.exit()
    }
    let subcommand_exe = format!("near-{}{}", subcommand, std::env::consts::EXE_SUFFIX);

    let path = path_directories()
        .iter()
        .map(|dir| dir.join(&subcommand_exe))
        .find(|file| is_executable(file));

    let command = path.ok_or_else(|| {
        color_eyre::eyre::eyre!(
            "{} command or {} extension does not exist",
            subcommand,
            subcommand_exe
        )
    })?;

    let err = match cargo_util::ProcessBuilder::new(command)
        .args(&args)
        .exec_replace()
    {
        Ok(()) => return Ok(()),
        Err(e) => e,
    };

    if let Some(perr) = err.downcast_ref::<cargo_util::ProcessError>()
        && let Some(code) = perr.code
    {
        return Err(color_eyre::eyre::eyre!("perror occurred, code: {}", code));
    }
    Err(color_eyre::eyre::eyre!(err))
}

fn is_executable<P: AsRef<std::path::Path>>(path: P) -> bool {
    #[cfg(target_family = "unix")]
    {
        use std::os::unix::prelude::*;
        std::fs::metadata(path)
            .map(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(target_family = "windows")]
    path.as_ref().is_file()
}

fn path_directories() -> Vec<std::path::PathBuf> {
    if let Some(val) = std::env::var_os("PATH") {
        std::env::split_paths(&val).collect()
    } else {
        Vec::new()
    }
}

pub fn get_delegated_validator_list_from_mainnet(
    network_connection: &linked_hash_map::LinkedHashMap<String, crate::config::NetworkConfig>,
) -> color_eyre::eyre::Result<std::collections::BTreeSet<near_primitives::types::AccountId>> {
    let network_config = network_connection
        .get("mainnet")
        .wrap_err("There is no 'mainnet' network in your configuration.")?;

    let epoch_validator_info = network_config
        .json_rpc_client()
        .blocking_call(
            &near_jsonrpc_client::methods::validators::RpcValidatorRequest {
                epoch_reference: near_primitives::types::EpochReference::Latest,
            },
        )
        .wrap_err("Failed to get epoch validators information request.")?;

    Ok(epoch_validator_info
        .current_proposals
        .into_iter()
        .map(|current_proposal| current_proposal.take_account_id())
        .chain(
            epoch_validator_info
                .current_validators
                .into_iter()
                .map(|current_validator| current_validator.account_id),
        )
        .chain(
            epoch_validator_info
                .next_validators
                .into_iter()
                .map(|next_validator| next_validator.account_id),
        )
        .collect())
}

#[tracing::instrument(
    name = "Retrieving a list of delegated validators from \"mainnet\" ...",
    skip_all
)]
pub fn get_used_delegated_validator_list(
    config: &crate::config::Config,
) -> color_eyre::eyre::Result<VecDeque<near_primitives::types::AccountId>> {
    tracing::info!(target: "near_teach_me", "Retrieving a list of delegated validators from \"mainnet\" ...");
    let used_account_list: VecDeque<UsedAccount> =
        get_used_account_list(&config.credentials_home_dir);
    let mut delegated_validator_list =
        get_delegated_validator_list_from_mainnet(&config.network_connection)?;
    let mut used_delegated_validator_list: VecDeque<near_primitives::types::AccountId> =
        VecDeque::new();

    for used_account in used_account_list {
        if delegated_validator_list.remove(&used_account.account_id) {
            used_delegated_validator_list.push_back(used_account.account_id);
        }
    }

    used_delegated_validator_list.extend(delegated_validator_list);
    Ok(used_delegated_validator_list)
}

pub fn input_staking_pool_validator_account_id(
    context: &crate::GlobalContext,
) -> color_eyre::eyre::Result<Option<crate::types::account_id::AccountId>> {
    let used_delegated_validator_list = if !context.offline {
        get_used_delegated_validator_list(&context.config)?
            .into_iter()
            .map(String::from)
            .collect::<Vec<_>>()
    } else {
        vec![]
    };
    let validator_account_id_str = match Text::new("What is delegated validator account ID?")
        .with_autocomplete(move |val: &str| {
            Ok(used_delegated_validator_list
                .iter()
                .filter(|s| s.contains(val))
                .cloned()
                .collect())
        })
        .with_validator(|account_id_str: &str| {
            match near_primitives::types::AccountId::validate(account_id_str) {
                Ok(_) => Ok(inquire::validator::Validation::Valid),
                Err(err) => Ok(inquire::validator::Validation::Invalid(
                    inquire::validator::ErrorMessage::Custom(format!("Invalid account ID: {err}")),
                )),
            }
        })
        .prompt()
    {
        Ok(value) => value,
        Err(
            inquire::error::InquireError::OperationCanceled
            | inquire::error::InquireError::OperationInterrupted,
        ) => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    let validator_account_id =
        crate::types::account_id::AccountId::from_str(&validator_account_id_str)?;
    update_used_account_list_as_non_signer(
        &context.config.credentials_home_dir,
        validator_account_id.as_ref(),
    );
    Ok(Some(validator_account_id))
}

#[derive(Debug, serde::Deserialize)]
struct StakingPool {
    pool_id: near_primitives::types::AccountId,
}

#[derive(Debug, serde::Deserialize)]
struct StakingResponse {
    pools: Vec<StakingPool>,
}

#[tracing::instrument(name = "Getting historically delegated staking pools ...", skip_all)]
pub fn fetch_historically_delegated_staking_pools(
    fastnear_url: &url::Url,
    account_id: &near_primitives::types::AccountId,
) -> color_eyre::Result<std::collections::BTreeSet<near_primitives::types::AccountId>> {
    tracing::info!(target: "near_teach_me", "Getting historically delegated staking pools ...");
    let request =
        reqwest::blocking::get(fastnear_url.join(&format!("v1/account/{account_id}/staking"))?)?;
    let response: StakingResponse = request.json()?;

    Ok(response
        .pools
        .into_iter()
        .map(|pool| pool.pool_id)
        .collect())
}

#[tracing::instrument(name = "Getting currently active staking pools ...", skip_all)]
pub fn fetch_currently_active_staking_pools(
    json_rpc_client: &near_jsonrpc_client::JsonRpcClient,
    staking_pools_factory_account_id: &near_primitives::types::AccountId,
) -> color_eyre::Result<std::collections::BTreeSet<near_primitives::types::AccountId>> {
    tracing::info!(target: "near_teach_me", "Getting currently active staking pools ...");
    let query_view_method_response = json_rpc_client
        .blocking_call(near_jsonrpc_client::methods::query::RpcQueryRequest {
            block_reference: near_primitives::types::Finality::Final.into(),
            request: near_primitives::views::QueryRequest::ViewState {
                account_id: staking_pools_factory_account_id.clone(),
                prefix: near_primitives::types::StoreKey::from(b"se".to_vec()),
                include_proof: false,
                after_key: None,
                limit: None,
            },
        })
        .map_err(color_eyre::Report::msg)?;
    if let near_jsonrpc_primitives::types::query::QueryResponseKind::ViewState(result) =
        query_view_method_response.kind
    {
        Ok(result
            .values
            .into_iter()
            .filter_map(|item| near_primitives::borsh::from_slice(&item.value).ok())
            .collect())
    } else {
        Err(color_eyre::Report::msg("Error call result".to_string()))
    }
}

pub fn display_account_info(
    viewed_at_block_hash: &CryptoHash,
    viewed_at_block_height: &near_primitives::types::BlockHeight,
    account_id: &near_primitives::types::AccountId,
    delegated_stake: color_eyre::Result<
        std::collections::BTreeMap<near_primitives::types::AccountId, near_token::NearToken>,
    >,
    account_view: &near_primitives::views::AccountView,
    access_key_list: Option<&near_primitives::views::AccessKeyList>,
    optional_account_profile: Option<&near_socialdb_client::types::socialdb_types::AccountProfile>,
) {
    eprintln!();
    let mut table: Table = Table::new();
    table.set_format(*prettytable::format::consts::FORMAT_NO_COLSEP);

    profile_table(
        viewed_at_block_hash,
        viewed_at_block_height,
        account_id,
        optional_account_profile,
        &mut table,
    );

    table.add_row(prettytable::row![
        Fg->"Native account balance",
        Fy->account_view.amount.exact_amount_display()
    ]);
    table.add_row(prettytable::row![
        Fg->"Validator stake",
        Fy->account_view.locked.exact_amount_display()
    ]);

    match delegated_stake {
        Ok(delegated_stake) => {
            for (validator_id, stake) in delegated_stake {
                table.add_row(prettytable::row![
                    Fg->format!("Delegated stake with <{validator_id}>"),
                    Fy->stake.exact_amount_display()
                ]);
            }
        }
        Err(err) => {
            table.add_row(prettytable::row![
                Fg->"Delegated stake",
                Fr->err
            ]);
        }
    }

    table.add_row(prettytable::row![
        Fg->"Storage used by the account",
        Fy->bytesize::ByteSize(account_view.storage_usage),
    ]);

    let (table_code_message, contract_status) = match (
        &account_view.code_hash,
        &account_view.global_contract_account_id,
        &account_view.global_contract_hash,
    ) {
        (_, Some(global_contract_account_id), None) => (
            "Global Contract (by Account Id)",
            global_contract_account_id.to_string(),
        ),
        (_, None, Some(global_contract_hash)) => (
            "Global Contract (by Hash: SHA-256 checksum hex)",
            hex::encode(global_contract_hash.as_ref()),
        ),
        (hash, None, None) if *hash == CryptoHash::default() => {
            ("Contract", "No contract code".to_string())
        }
        (code_hash, None, None) => (
            "Local Contract (SHA-256 checksum hex)",
            hex::encode(code_hash.as_ref()),
        ),
        (code_hash, global_account_id, global_hash) => (
            "Contract",
            format!(
                "Invalid account contract state. Please contact the developers. code_hash: <{}>, global_account_id: <{:?}>, global_hash: <{:?}>",
                hex::encode(code_hash.as_ref()),
                global_account_id,
                global_hash.as_ref()
            )
            .red().to_string()
        ),
    };

    table.add_row(prettytable::row![
        Fg->table_code_message,
        Fy->contract_status
    ]);

    let access_keys_summary = if let Some(info) = access_key_list {
        let keys = &info.keys;
        if keys.is_empty() {
            "Account is locked (no access keys)".to_string()
        } else {
            let full_access_keys_count = keys
                .iter()
                .filter(|access_key| {
                    matches!(
                        access_key.access_key.permission,
                        near_primitives::views::AccessKeyPermissionView::FullAccess
                    )
                })
                .count();
            format!(
                "{} full access keys and {} function-call-only access keys",
                full_access_keys_count,
                keys.len() - full_access_keys_count
            )
        }
    } else {
        "Warning: Failed to retrieve access keys. Retry later."
            .red()
            .to_string()
    };

    table.add_row(prettytable::row![
        Fg->"Access keys",
        Fy->access_keys_summary
    ]);
    table.printstd();
}

pub fn display_account_profile(
    viewed_at_block_hash: &CryptoHash,
    viewed_at_block_height: &near_primitives::types::BlockHeight,
    account_id: &near_primitives::types::AccountId,
    optional_account_profile: Option<&near_socialdb_client::types::socialdb_types::AccountProfile>,
) {
    let mut table = Table::new();
    table.set_format(*prettytable::format::consts::FORMAT_NO_COLSEP);
    profile_table(
        viewed_at_block_hash,
        viewed_at_block_height,
        account_id,
        optional_account_profile,
        &mut table,
    );
    table.printstd();
}

fn profile_table(
    viewed_at_block_hash: &CryptoHash,
    viewed_at_block_height: &near_primitives::types::BlockHeight,
    account_id: &near_primitives::types::AccountId,
    optional_account_profile: Option<&near_socialdb_client::types::socialdb_types::AccountProfile>,
    table: &mut Table,
) {
    if let Some(account_profile) = optional_account_profile {
        if let Some(name) = &account_profile.profile.name {
            table.add_row(prettytable::row![
                Fy->format!("{account_id} ({name})"),
                format!("At block #{}\n({})", viewed_at_block_height, viewed_at_block_hash)
            ]);
        } else {
            table.add_row(prettytable::row![
                Fy->account_id,
                format!("At block #{}\n({})", viewed_at_block_height, viewed_at_block_hash)
            ]);
        }
        if let Some(image) = &account_profile.profile.image {
            if let Some(url) = &image.url {
                table.add_row(prettytable::row![
                    Fg->"Image (url)",
                    Fy->url
                ]);
            }
            if let Some(ipfs_cid) = &image.ipfs_cid {
                table.add_row(prettytable::row![
                    Fg->"Image (ipfs_cid)",
                    Fy->ipfs_cid
                ]);
            }
        }
        if let Some(background_image) = &account_profile.profile.background_image {
            if let Some(url) = &background_image.url {
                table.add_row(prettytable::row![
                    Fg->"Background image (url)",
                    Fy->url
                ]);
            }
            if let Some(ipfs_cid) = &background_image.ipfs_cid {
                table.add_row(prettytable::row![
                    Fg->"Background image (ipfs_cid)",
                    Fy->ipfs_cid
                ]);
            }
        }
        if let Some(description) = &account_profile.profile.description {
            table.add_row(prettytable::row![
                Fg->"Description",
                Fy->description
            ]);
        }
        if let Some(linktree) = &account_profile.profile.linktree {
            table.add_row(prettytable::row![
                Fg->"Linktree",
                Fy->""
            ]);
            for (key, optional_value) in linktree.iter() {
                if let Some(value) = &optional_value {
                    if key == "github" {
                        table.add_row(prettytable::row![
                            Fg->"",
                            Fy->format!("https://github.com/{value}")
                        ]);
                    } else if key == "twitter" {
                        table.add_row(prettytable::row![
                            Fg->"",
                            Fy->format!("https://twitter.com/{value}")
                        ]);
                    } else if key == "telegram" {
                        table.add_row(prettytable::row![
                            Fg->"",
                            Fy->format!("https://t.me/{value}")
                        ]);
                    }
                }
            }
        }
        if let Some(tags) = &account_profile.profile.tags {
            let keys = tags.keys().cloned().collect::<Vec<String>>().join(", ");
            table.add_row(prettytable::row![
                Fg->"Tags",
                Fy->keys
            ]);
        }
    } else {
        table.add_row(prettytable::row![
            Fy->account_id,
            format!("At block #{}\n({})", viewed_at_block_height, viewed_at_block_hash)
        ]);
        table.add_row(prettytable::row![
            Fd->"NEAR Social profile unavailable",
            Fd->format!("The profile can be edited at {}\nor using the cli command: {}\n(https://github.com/bos-cli-rs/bos-cli-rs)",
                "https://near.social".blue(),
                "bos social-db manage-profile".blue()
            )
        ]);
    }
}

pub fn display_access_key_list(access_keys: &[near_primitives::views::AccessKeyInfoView]) {
    let mut table = Table::new();
    table.set_titles(prettytable::row![Fg=>"#", "Public Key", "Nonce", "Permissions"]);

    for (index, access_key) in access_keys.iter().enumerate() {
        let permissions_message = match &access_key.access_key.permission {
            AccessKeyPermissionView::FullAccess => "full access".to_owned(),
            AccessKeyPermissionView::FunctionCall {
                allowance,
                receiver_id,
                method_names,
            } => {
                let allowance_message = match allowance {
                    Some(allowance) => {
                        format!("with an allowance of {}", allowance.exact_amount_display())
                    }
                    None => "with no limit".to_string(),
                };
                if method_names.is_empty() {
                    format!("do any function calls on {receiver_id} {allowance_message}")
                } else {
                    format!(
                        "only do {method_names:?} function calls on {receiver_id} {allowance_message}"
                    )
                }
            }
            AccessKeyPermissionView::GasKeyFunctionCall {
                balance,
                num_nonces,
                allowance: _,
                receiver_id,
                method_names,
            } => {
                let methods = if method_names.is_empty() {
                    "any methods".to_string()
                } else {
                    format!("{method_names:?}")
                };
                format!(
                    "gas key for function calls on {receiver_id} ({methods}), balance: {}, nonces: {num_nonces}",
                    balance.exact_amount_display()
                )
            }
            AccessKeyPermissionView::GasKeyFullAccess {
                balance,
                num_nonces,
            } => {
                format!(
                    "gas key with full access, balance: {}, nonces: {num_nonces}",
                    balance.exact_amount_display()
                )
            }
        };

        table.add_row(prettytable::row![
            Fg->index + 1,
            access_key.public_key,
            access_key.access_key.nonce,
            permissions_message
        ]);
    }

    table.set_format(*prettytable::format::consts::FORMAT_NO_LINESEP_WITH_TITLE);
    table.printstd();
}

pub fn display_gas_key_nonces(
    public_key: &near_crypto::PublicKey,
    nonces: &[near_primitives::types::Nonce],
) {
    eprintln!("Gas key nonces for public key {public_key}:");
    let mut table = Table::new();
    table.set_titles(prettytable::row![Fg=>"Nonce index", "Nonce"]);

    for (nonce_index, nonce) in nonces.iter().enumerate() {
        table.add_row(prettytable::row![Fg->nonce_index, nonce]);
    }

    table.set_format(*prettytable::format::consts::FORMAT_NO_LINESEP_WITH_TITLE);
    table.printstd();
}

/// Interactive prompt for network name.
///
/// If account_ids is provided, show the network connections that are more
/// relevant at the top of the list.
pub fn input_network_name(
    config: &crate::config::Config,
    account_ids: &[near_primitives::types::AccountId],
) -> color_eyre::eyre::Result<Option<String>> {
    if config.network_connection.len() == 1 {
        return Ok(config.network_names().pop());
    }
    let variants = if !account_ids.is_empty() {
        let (mut matches, non_matches): (Vec<_>, Vec<_>) = config
            .network_connection
            .iter()
            .partition(|(_, network_config)| {
                // We use `linkdrop_account_id` as a heuristic to determine if
                // the accounts are on the same network. In the future, we
                // might consider to have a better way to do this.
                network_config
                    .linkdrop_account_id
                    .as_ref()
                    .is_some_and(|linkdrop_account_id| {
                        account_ids.iter().any(|account_id| {
                            account_id.as_str().ends_with(linkdrop_account_id.as_str())
                        })
                    })
            });
        let variants = if matches.is_empty() {
            non_matches
        } else {
            matches.extend(non_matches);
            matches
        };
        variants.into_iter().map(|(k, _)| k).collect()
    } else {
        config.network_connection.keys().collect()
    };

    let select_submit = Select::new("What is the name of the network?", variants).prompt();
    match select_submit {
        Ok(value) => Ok(Some(value.clone())),
        Err(
            inquire::error::InquireError::OperationCanceled
            | inquire::error::InquireError::OperationInterrupted,
        ) => Ok(None),
        Err(err) => Err(err.into()),
    }
}

pub trait JsonRpcClientExt {
    fn blocking_call<M>(&self, method: M) -> BoxedJsonRpcResult<M::Response, M::Error>
    where
        M: near_jsonrpc_client::methods::RpcMethod,
        M::Error: serde::Serialize + std::fmt::Debug + std::fmt::Display;

    /// A helper function to make a view-funcation call using JSON encoding for the function
    /// arguments and function return value.
    fn blocking_call_view_function(
        &self,
        account_id: &near_primitives::types::AccountId,
        method_name: &str,
        args: Vec<u8>,
        block_reference: near_primitives::types::BlockReference,
    ) -> Result<near_primitives::views::CallResult, color_eyre::eyre::Error>;

    fn blocking_call_view_access_key(
        &self,
        account_id: &near_primitives::types::AccountId,
        public_key: &near_crypto::PublicKey,
        block_reference: near_primitives::types::BlockReference,
    ) -> BoxedJsonRpcResult<
        near_jsonrpc_primitives::types::query::RpcQueryResponse,
        near_jsonrpc_primitives::types::query::RpcQueryError,
    >;

    fn blocking_call_view_access_key_list(
        &self,
        account_id: &near_primitives::types::AccountId,
        block_reference: near_primitives::types::BlockReference,
    ) -> BoxedJsonRpcResult<
        near_jsonrpc_primitives::types::query::RpcQueryResponse,
        near_jsonrpc_primitives::types::query::RpcQueryError,
    >;

    fn blocking_call_view_gas_key_nonces(
        &self,
        account_id: &near_primitives::types::AccountId,
        public_key: &near_crypto::PublicKey,
        block_reference: near_primitives::types::BlockReference,
    ) -> BoxedJsonRpcResult<
        near_jsonrpc_primitives::types::query::RpcQueryResponse,
        near_jsonrpc_primitives::types::query::RpcQueryError,
    >;

    fn blocking_call_view_account(
        &self,
        account_id: &near_primitives::types::AccountId,
        block_reference: near_primitives::types::BlockReference,
    ) -> BoxedJsonRpcResult<
        near_jsonrpc_primitives::types::query::RpcQueryResponse,
        near_jsonrpc_primitives::types::query::RpcQueryError,
    >;
}

impl JsonRpcClientExt for near_jsonrpc_client::JsonRpcClient {
    fn blocking_call<M>(&self, method: M) -> BoxedJsonRpcResult<M::Response, M::Error>
    where
        M: near_jsonrpc_client::methods::RpcMethod,
        M::Error: serde::Serialize + std::fmt::Debug + std::fmt::Display,
    {
        if let Ok(request_payload) = near_jsonrpc_client::methods::to_json(&method)
            && tracing::enabled!(target: "near_teach_me", tracing::Level::INFO)
        {
            tracing::info!(
                target: "near_teach_me",
                parent: &tracing::Span::none(),
                "HTTP POST {}",
                self.server_addr()
            );

            let (request_payload, message_about_saving_payload) =
                check_request_payload_for_send_transaction(request_payload);

            tracing::info!(
                target: "near_teach_me",
                parent: &tracing::Span::none(),
                "JSON Request Body:\n{}",
                indent_payload(&format!("{request_payload:#}"))
            );
            match message_about_saving_payload {
                Ok(Some(message)) => {
                    tracing::event!(
                        target: "near_teach_me",
                        parent: &tracing::Span::none(),
                        tracing::Level::INFO,
                        "{}", message
                    );
                }
                Err(message) => {
                    tracing::event!(
                        target: "near_teach_me",
                        parent: &tracing::Span::none(),
                        tracing::Level::WARN,
                        "{}", message
                    );
                }
                _ => {}
            }
        }

        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(self.call(method))
            .inspect_err(|err| match err {
                near_jsonrpc_client::errors::JsonRpcError::TransportError(transport_error) => {
                    tracing::info!(
                        target: "near_teach_me",
                        parent: &tracing::Span::none(),
                        "JSON RPC Request failed due to connectivity issue:\n{}",
                        indent_payload(&format!("{transport_error:#?}"))
                    );
                }
                near_jsonrpc_client::errors::JsonRpcError::ServerError(
                    near_jsonrpc_client::errors::JsonRpcServerError::HandlerError(handler_error),
                ) => {
                    tracing::info!(
                        target: "near_teach_me",
                        parent: &tracing::Span::none(),
                        "JSON RPC Request returned a handling error:\n{}",
                        indent_payload(&serde_json::to_string_pretty(handler_error).unwrap_or_else(|_| handler_error.to_string()))
                    );
                }
                near_jsonrpc_client::errors::JsonRpcError::ServerError(server_error) => {
                    tracing::info!(
                        target: "near_teach_me",
                        parent: &tracing::Span::none(),
                        "JSON RPC Request returned a generic server error:\n{}",
                        indent_payload(&format!("{server_error:#?}"))
                    );
                }
            })
            .map_err(Box::new)
    }

    /// A helper function to make a view-funcation call using JSON encoding for the function
    /// arguments and function return value.
    #[tracing::instrument(name = "Getting the result of executing", skip_all)]
    fn blocking_call_view_function(
        &self,
        account_id: &near_primitives::types::AccountId,
        function_name: &str,
        args: Vec<u8>,
        block_reference: near_primitives::types::BlockReference,
    ) -> Result<near_primitives::views::CallResult, color_eyre::eyre::Error> {
        tracing::Span::current().pb_set_message(&format!(
            "a read-only function '{function_name}' of the <{account_id}> contract ..."
        ));
        tracing::info!(target: "near_teach_me", "Getting the result of executing a read-only function '{function_name}' of the <{account_id}> contract ...");

        let query_view_method_request = near_jsonrpc_client::methods::query::RpcQueryRequest {
            block_reference,
            request: near_primitives::views::QueryRequest::CallFunction {
                account_id: account_id.clone(),
                method_name: function_name.to_owned(),
                args: near_primitives::types::FunctionArgs::from(args),
                // TODO(vsavchyn-dev): change a bit for `ECC` functionality
                state_init: None,
            },
        };

        tracing::info!(
            target: "near_teach_me",
            parent: &tracing::Span::none(),
            "I am making HTTP call to NEAR JSON RPC to call a read-only function `{}` on `{}` account, learn more https://docs.near.org/api/rpc/contracts#call-a-contract-function",
            function_name,
            account_id
        );

        let query_view_method_response = self
            .blocking_call(query_view_method_request)
            .wrap_err("Read-only function execution failed")?;

        query_view_method_response.call_result()
            .inspect(|call_result| {
                tracing::info!(
                    target: "near_teach_me",
                    parent: &tracing::Span::none(),
                    "JSON RPC Response:\n{}",
                    indent_payload(&format!(
                        "{{\n  \"block_hash\": {}\n  \"block_height\": {}\n  \"logs\": {:?}\n  \"result\": {:?}\n}}",
                        query_view_method_response.block_hash,
                        query_view_method_response.block_height,
                        call_result.logs,
                        call_result.result
                    ))
                );
                tracing::info!(
                    target: "near_teach_me",
                    parent: &tracing::Span::none(),
                    "Decoding the \"result\" array of bytes as UTF-8 string (tip: you can use this Python snippet to do it: `\"\".join([chr(c) for c in result])`):\n{}",
                    indent_payload(&format!("{}\n ",
                        String::from_utf8(call_result.result.clone())
                            .unwrap_or_else(|_| "<decoding failed - the result is not a UTF-8 string>".to_owned())
                    ))
                );
            })
            .inspect_err(|_| {
                tracing::info!(
                    target: "near_teach_me",
                    parent: &tracing::Span::none(),
                    "JSON RPC Response:\n{}",
                    indent_payload("Internal error: Received unexpected query kind in response to a view-function query call")
                );
            })
    }

    #[tracing::instrument(name = "Getting access key information:", skip_all)]
    fn blocking_call_view_access_key(
        &self,
        account_id: &near_primitives::types::AccountId,
        public_key: &near_crypto::PublicKey,
        block_reference: near_primitives::types::BlockReference,
    ) -> BoxedJsonRpcResult<
        near_jsonrpc_primitives::types::query::RpcQueryResponse,
        near_jsonrpc_primitives::types::query::RpcQueryError,
    > {
        tracing::Span::current().pb_set_message(&format!(
            "public key {public_key} on account <{account_id}>..."
        ));
        tracing::info!(target: "near_teach_me", "Getting access key information for public key {public_key} on account <{account_id}>...");

        let query_view_method_request = near_jsonrpc_client::methods::query::RpcQueryRequest {
            block_reference,
            request: near_primitives::views::QueryRequest::ViewAccessKey {
                account_id: account_id.clone(),
                public_key: public_key.clone(),
            },
        };

        tracing::info!(
            target: "near_teach_me",
            parent: &tracing::Span::none(),
            "I am making HTTP call to NEAR JSON RPC to get an access key details for public key {} on account <{}>, learn more https://docs.near.org/api/rpc/access-keys#view-access-key",
            public_key,
            account_id
        );

        self.blocking_call(query_view_method_request)
            .inspect(teach_me_call_response)
    }

    #[tracing::instrument(name = "Getting a list of", skip_all)]
    fn blocking_call_view_access_key_list(
        &self,
        account_id: &near_primitives::types::AccountId,
        block_reference: near_primitives::types::BlockReference,
    ) -> BoxedJsonRpcResult<
        near_jsonrpc_primitives::types::query::RpcQueryResponse,
        near_jsonrpc_primitives::types::query::RpcQueryError,
    > {
        tracing::Span::current()
            .pb_set_message(&format!("access keys on account <{account_id}>..."));
        tracing::info!(target: "near_teach_me", "Getting a list of access keys on account <{account_id}>...");

        futures::executor::block_on(fetch_access_key_list(
            account_id,
            block_reference,
            async |query_view_method_request| {
                tracing::info!(
                    target: "near_teach_me",
                    parent: &tracing::Span::none(),
                    "I am making HTTP call to NEAR JSON RPC to get a list of keys for account <{}>, learn more https://docs.near.org/api/rpc/access-keys#view-access-key-list",
                    account_id
                );

                self.blocking_call(query_view_method_request)
                    .inspect(teach_me_call_response)
            },
        ))
    }

    #[tracing::instrument(name = "Getting gas key nonces for", skip_all)]
    fn blocking_call_view_gas_key_nonces(
        &self,
        account_id: &near_primitives::types::AccountId,
        public_key: &near_crypto::PublicKey,
        block_reference: near_primitives::types::BlockReference,
    ) -> BoxedJsonRpcResult<
        near_jsonrpc_primitives::types::query::RpcQueryResponse,
        near_jsonrpc_primitives::types::query::RpcQueryError,
    > {
        tracing::Span::current().pb_set_message(&format!(
            "gas key {public_key} on account <{account_id}>..."
        ));
        tracing::info!(target: "near_teach_me", "Getting gas key nonces for public key {public_key} on account <{account_id}>...");

        let query_view_method_request = near_jsonrpc_client::methods::query::RpcQueryRequest {
            block_reference,
            request: near_primitives::views::QueryRequest::ViewGasKeyNonces {
                account_id: account_id.clone(),
                public_key: public_key.clone(),
            },
        };

        tracing::info!(
            target: "near_teach_me",
            parent: &tracing::Span::none(),
            "I am making HTTP call to NEAR JSON RPC to get the gas key nonces for public key {} on account <{}>",
            public_key,
            account_id
        );

        self.blocking_call(query_view_method_request)
            .inspect(teach_me_call_response)
    }

    #[tracing::instrument(name = "Getting information about", skip_all)]
    fn blocking_call_view_account(
        &self,
        account_id: &near_primitives::types::AccountId,
        block_reference: near_primitives::types::BlockReference,
    ) -> BoxedJsonRpcResult<
        near_jsonrpc_primitives::types::query::RpcQueryResponse,
        near_jsonrpc_primitives::types::query::RpcQueryError,
    > {
        tracing::Span::current().pb_set_message(&format!("account <{account_id}>..."));
        tracing::info!(target: "near_teach_me", "Getting information about account <{account_id}>...");

        let query_view_method_request = near_jsonrpc_client::methods::query::RpcQueryRequest {
            block_reference,
            request: near_primitives::views::QueryRequest::ViewAccount {
                account_id: account_id.clone(),
            },
        };

        tracing::info!(
            target: "near_teach_me",
            parent: &tracing::Span::none(),
            "I am making HTTP call to NEAR JSON RPC to query information about account <{}>, learn more https://docs.near.org/api/rpc/contracts#view-account",
            account_id
        );

        self.blocking_call(query_view_method_request)
            .inspect(teach_me_call_response)
    }
}

fn check_request_payload_for_send_transaction(
    mut request_payload: serde_json::Value,
) -> (serde_json::Value, Result<Option<String>, String>) {
    let mut message_about_saving_payload = Ok(None);
    let method = request_payload.get("method").cloned();
    let params_value = request_payload.get("params").cloned();
    if let Some(method) = method
        && (method.to_string().contains("broadcast_tx_commit")
            || method.to_string().contains("send_tx"))
        && let Some(params_value) = params_value
    {
        message_about_saving_payload = replace_params_with_file(&mut request_payload, params_value);
    }
    (request_payload, message_about_saving_payload)
}

fn replace_params_with_file(
    request_payload: &mut serde_json::Value,
    params_value: serde_json::Value,
) -> Result<Option<String>, String> {
    let file_path = std::path::PathBuf::from("send_tx__params_field.json");

    let total_params_length = {
        match serde_json::to_vec_pretty(&params_value) {
            Ok(serialized) => serialized.len(),
            // this branch is supposed to be unreachable
            Err(err) => {
                return Err(format!(
                    "Failed to save payload to `{}`. Serialization error:\n{}",
                    file_path.display(),
                    indent_payload(&format!("{err:#?}"))
                ));
            }
        }
    };

    if total_params_length > 1000 {
        let file_content = {
            let mut map = serde_json::Map::new();
            map.insert(
                "original `params` field of JSON Request Body".into(),
                params_value,
            );

            serde_json::Value::Object(map)
        };

        let result = match std::fs::File::create(&file_path) {
            Ok(mut file) => match serde_json::to_vec_pretty(&file_content) {
                Ok(buf) => match file.write(&buf) {
                    Ok(_) => Ok(Some(format!(
                        "The file `{}` was created successfully. It has a signed transaction (serialized as base64).",
                        file_path.display()
                    ))),
                    Err(err) => Err(format!(
                        "Failed to save payload to `{}`. Failed to write file:\n{}",
                        file_path.display(),
                        indent_payload(&format!("{err:#?}"))
                    )),
                },
                Err(err) => Err(format!(
                    "Failed to save payload to `{}`. Serialization error:\n{}",
                    file_path.display(),
                    indent_payload(&format!("{err:#?}"))
                )),
            },
            Err(err) => Err(format!(
                "Failed to save payload to `{}`. Failed to create file:\n{}",
                file_path.display(),
                indent_payload(&format!("{err:#?}"))
            )),
        };

        if result.is_ok() {
            request_payload["params"] = serde_json::json!(format!(
                "`params` field serialization contains {} characters. Current field will be stored in `{}`",
                total_params_length,
                &file_path.display()
            ));
        }
        result
    } else {
        Ok(None)
    }
}

pub(crate) fn teach_me_call_response(response: &impl serde::Serialize) {
    if let Ok(response_payload) = serde_json::to_value(response) {
        tracing::info!(
            target: "near_teach_me",
            parent: &tracing::Span::none(),
            "JSON RPC Response:\n{}",
            indent_payload(&format!("{response_payload:#}"))
        );
    }
}

#[cfg(feature = "inspect_contract")]
pub(crate) fn teach_me_request_payload(
    json_rpc_client: &near_jsonrpc_client::JsonRpcClient,
    request: &near_jsonrpc_client::methods::query::RpcQueryRequest,
) {
    if let Ok(request_payload) = near_jsonrpc_client::methods::to_json(request) {
        tracing::info!(
            target: "near_teach_me",
            parent: &tracing::Span::none(),
            "HTTP POST {}",
            json_rpc_client.server_addr()
        );
        tracing::info!(
            target: "near_teach_me",
            parent: &tracing::Span::none(),
            "JSON Request Body:\n{}",
            indent_payload(&format!("{request_payload:#}"))
        );
    }
}

pub fn indent_payload(s: &str) -> String {
    use std::fmt::Write;

    let mut indented_string = String::new();
    indenter::indented(&mut indented_string)
        .with_str("│    ")
        .write_str(s)
        .ok();
    indented_string
}

#[easy_ext::ext(RpcQueryResponseExt)]
pub impl near_jsonrpc_primitives::types::query::RpcQueryResponse {
    fn access_key_view(&self) -> color_eyre::eyre::Result<near_primitives::views::AccessKeyView> {
        if let near_jsonrpc_primitives::types::query::QueryResponseKind::AccessKey(
            access_key_view,
        ) = &self.kind
        {
            Ok(access_key_view.clone())
        } else {
            color_eyre::eyre::bail!(
                "Internal error: Received unexpected query kind in response to a View Access Key query call",
            );
        }
    }

    fn access_key_list_view(
        &self,
    ) -> color_eyre::eyre::Result<near_primitives::views::AccessKeyList> {
        if let near_jsonrpc_primitives::types::query::QueryResponseKind::AccessKeyList(
            access_key_list,
        ) = &self.kind
        {
            Ok(access_key_list.clone())
        } else {
            color_eyre::eyre::bail!(
                "Internal error: Received unexpected query kind in response to a View Access Key List query call",
            );
        }
    }

    fn gas_key_nonces_view(
        &self,
    ) -> color_eyre::eyre::Result<near_primitives::views::GasKeyNoncesView> {
        if let near_jsonrpc_primitives::types::query::QueryResponseKind::GasKeyNonces(
            gas_key_nonces,
        ) = &self.kind
        {
            Ok(gas_key_nonces.clone())
        } else {
            color_eyre::eyre::bail!(
                "Internal error: Received unexpected query kind in response to a View Gas Key Nonces query call",
            );
        }
    }

    fn account_view(&self) -> color_eyre::eyre::Result<near_primitives::views::AccountView> {
        if let near_jsonrpc_primitives::types::query::QueryResponseKind::ViewAccount(account_view) =
            &self.kind
        {
            Ok(account_view.clone())
        } else {
            color_eyre::eyre::bail!(
                "Internal error: Received unexpected query kind in response to a View Account query call",
            );
        }
    }

    fn call_result(&self) -> color_eyre::eyre::Result<near_primitives::views::CallResult> {
        if let near_jsonrpc_primitives::types::query::QueryResponseKind::CallResult(result) =
            &self.kind
        {
            Ok(result.clone())
        } else {
            color_eyre::eyre::bail!(
                "Internal error: Received unexpected query kind in response to a view-function query call",
            );
        }
    }
}

#[easy_ext::ext(CallResultExt)]
pub impl near_primitives::views::CallResult {
    fn parse_result_from_json<T>(&self) -> Result<T, color_eyre::eyre::Error>
    where
        T: for<'de> serde::Deserialize<'de>,
    {
        serde_json::from_slice(&self.result).wrap_err_with(|| {
            format!(
                "Failed to parse view-function call return value: {}",
                String::from_utf8_lossy(&self.result)
            )
        })
    }

    fn print_logs(&self) {
        let mut info_str = String::new();
        if self.logs.is_empty() {
            info_str.push_str("\nNo logs")
        } else {
            info_str.push_str(&format!("\n  {}", self.logs.join("\n  ")));
        }
        tracing::info!(
            parent: &tracing::Span::none(),
            "Logs:{}",
            indent_payload(&info_str)
        );
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct UsedAccount {
    pub account_id: near_primitives::types::AccountId,
    pub used_as_signer: bool,
}

fn get_used_account_list_path(credentials_home_dir: &std::path::Path) -> std::path::PathBuf {
    credentials_home_dir.join("accounts.json")
}

pub fn create_used_account_list_from_legacy_keychain(
    credentials_home_dir: &std::path::Path,
) -> color_eyre::eyre::Result<()> {
    let mut used_account_list: std::collections::BTreeSet<near_primitives::types::AccountId> =
        std::collections::BTreeSet::new();
    let read_dir =
        |dir: &std::path::Path| dir.read_dir().map(Iterator::flatten).into_iter().flatten();
    for network_connection_dir in read_dir(credentials_home_dir) {
        for entry in read_dir(&network_connection_dir.path()) {
            match (entry.path().file_stem(), entry.path().extension()) {
                (Some(file_stem), Some(extension)) if extension == "json" => {
                    if let Ok(account_id) = file_stem.to_string_lossy().parse() {
                        used_account_list.insert(account_id);
                    }
                }
                _ if entry.path().is_dir() => {
                    if let Ok(account_id) = entry.file_name().to_string_lossy().parse() {
                        used_account_list.insert(account_id);
                    }
                }
                _ => {}
            }
        }
    }

    let used_account_list_path = get_used_account_list_path(credentials_home_dir);
    std::fs::create_dir_all(credentials_home_dir)?;
    if !used_account_list_path.exists() {
        std::fs::File::create(&used_account_list_path)
            .wrap_err_with(|| format!("Failed to create file: {:?}", used_account_list_path))?;
    }
    if !used_account_list.is_empty() {
        let used_account_list_buf = serde_json::to_string(
            &used_account_list
                .into_iter()
                .map(|account_id| UsedAccount {
                    account_id,
                    used_as_signer: true,
                })
                .collect::<Vec<_>>(),
        )?;
        std::fs::write(&used_account_list_path, used_account_list_buf).wrap_err_with(|| {
            format!(
                "Failed to write to file: {}",
                used_account_list_path.display()
            )
        })?;
    }
    Ok(())
}

pub fn update_used_account_list_as_signer(
    credentials_home_dir: &std::path::Path,
    account_id: &near_primitives::types::AccountId,
) {
    let account_is_signer = true;
    update_used_account_list(credentials_home_dir, account_id, account_is_signer);
}

pub fn update_used_account_list_as_non_signer(
    credentials_home_dir: &std::path::Path,
    account_id: &near_primitives::types::AccountId,
) {
    let account_is_signer = false;
    update_used_account_list(credentials_home_dir, account_id, account_is_signer);
}

fn update_used_account_list(
    credentials_home_dir: &std::path::Path,
    account_id: &near_primitives::types::AccountId,
    account_is_signer: bool,
) {
    let mut used_account_list = get_used_account_list(credentials_home_dir);

    let used_account = if let Some(mut used_account) = used_account_list
        .iter()
        .position(|used_account| &used_account.account_id == account_id)
        .and_then(|position| used_account_list.remove(position))
    {
        used_account.used_as_signer |= account_is_signer;
        used_account
    } else {
        UsedAccount {
            account_id: account_id.clone(),
            used_as_signer: account_is_signer,
        }
    };
    used_account_list.push_front(used_account);

    let used_account_list_path = get_used_account_list_path(credentials_home_dir);
    if let Ok(used_account_list_buf) = serde_json::to_string(&used_account_list) {
        let _ = std::fs::write(used_account_list_path, used_account_list_buf);
    }
}

pub fn get_used_account_list(credentials_home_dir: &std::path::Path) -> VecDeque<UsedAccount> {
    let used_account_list_path = get_used_account_list_path(credentials_home_dir);
    serde_json::from_str(
        std::fs::read_to_string(used_account_list_path)
            .as_deref()
            .unwrap_or("[]"),
    )
    .unwrap_or_default()
}

pub fn is_used_account_list_exist(credentials_home_dir: &std::path::Path) -> bool {
    get_used_account_list_path(credentials_home_dir).exists()
}

pub fn input_signer_account_id_from_used_account_list(
    credentials_home_dir: &std::path::Path,
    message: &str,
) -> color_eyre::eyre::Result<Option<crate::types::account_id::AccountId>> {
    let account_is_signer = true;
    input_account_id_from_used_account_list(credentials_home_dir, message, account_is_signer)
}

pub fn input_non_signer_account_id_from_used_account_list(
    credentials_home_dir: &std::path::Path,
    message: &str,
) -> color_eyre::eyre::Result<Option<crate::types::account_id::AccountId>> {
    let account_is_signer = false;
    input_account_id_from_used_account_list(credentials_home_dir, message, account_is_signer)
}

fn input_account_id_from_used_account_list(
    credentials_home_dir: &std::path::Path,
    message: &str,
    account_is_signer: bool,
) -> color_eyre::eyre::Result<Option<crate::types::account_id::AccountId>> {
    let used_account_list = get_used_account_list(credentials_home_dir)
        .into_iter()
        .filter(|account| !account_is_signer || account.used_as_signer)
        .map(|account| account.account_id.to_string())
        .collect::<Vec<_>>();
    let account_id_str = match Text::new(message)
        .with_autocomplete(move |val: &str| {
            Ok(used_account_list
                .iter()
                .filter(|s| s.contains(val))
                .cloned()
                .collect())
        })
        .with_validator(|account_id_str: &str| {
            match near_primitives::types::AccountId::validate(account_id_str) {
                Ok(_) => Ok(inquire::validator::Validation::Valid),
                Err(err) => Ok(inquire::validator::Validation::Invalid(
                    inquire::validator::ErrorMessage::Custom(format!("Invalid account ID: {err}")),
                )),
            }
        })
        .prompt()
    {
        Ok(value) => value,
        Err(
            inquire::error::InquireError::OperationCanceled
            | inquire::error::InquireError::OperationInterrupted,
        ) => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    let account_id = crate::types::account_id::AccountId::from_str(&account_id_str)?;
    update_used_account_list(credentials_home_dir, account_id.as_ref(), account_is_signer);
    Ok(Some(account_id))
}

fn get_used_ft_contract_account_list_path(
    credentials_home_dir: &std::path::Path,
) -> std::path::PathBuf {
    credentials_home_dir.join("ft_contracts.json")
}

pub fn is_used_ft_contract_account_list_exist(credentials_home_dir: &std::path::Path) -> bool {
    !get_used_ft_contract_account_list(credentials_home_dir).is_empty()
}

fn get_top_ft_tokens_from_nearblocks()
-> color_eyre::eyre::Result<VecDeque<crate::types::ft_properties::FtContract>, String> {
    #[derive(serde::Deserialize)]
    struct ApiResponse {
        tokens: VecDeque<crate::types::ft_properties::FtContract>,
    }

    let url = url::Url::parse("https://api.nearblocks.io/v1/fts").map_err(|err| err.to_string())?;
    let mut last_error_message = String::new();

    for _ in 0..10 {
        match reqwest::blocking::get(url.clone()) {
            Ok(response) => {
                if response.status().is_success() {
                    match response.json::<ApiResponse>() {
                        Ok(data) => return Ok(data.tokens),
                        Err(err) => {
                            return Err(format!(
                                "Failed to parse JSON response from nearblocks.io API: {err}"
                            ));
                        }
                    }
                } else {
                    last_error_message = format!(
                        "HTTP error from nearblocks.io API: {} - {}",
                        response.status(),
                        response
                            .text()
                            .unwrap_or_else(|_| "Unable to read response body".to_string())
                    );
                }
            }
            Err(err) => {
                last_error_message =
                    format!("Failed to get response from nearblocks.io API: {err}");
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }

    Err(last_error_message)
}

pub fn create_used_ft_contract_account_list(credentials_home_dir: &std::path::Path) -> CliResult {
    const FT_CONTRACT_ACCOUNTS_LIST_SIZE_CAP: usize = 50;

    let ft_contract_account_list_path =
        get_used_ft_contract_account_list_path(credentials_home_dir);

    std::fs::create_dir_all(credentials_home_dir)?;

    if let Ok(ft_contract_accounts_list) = get_top_ft_tokens_from_nearblocks() {
        let ft_contract_account_list_buf = serde_json::to_string(
            &ft_contract_accounts_list
                .into_iter()
                .take(FT_CONTRACT_ACCOUNTS_LIST_SIZE_CAP)
                .collect::<VecDeque<_>>(),
        )?;
        std::fs::write(&ft_contract_account_list_path, ft_contract_account_list_buf)
            .wrap_err_with(|| {
                format!(
                    "Failed to write to file: {}",
                    ft_contract_account_list_path.display()
                )
            })?;
    }

    Ok(())
}

pub fn get_used_ft_contract_account_list(
    credentials_home_dir: &std::path::Path,
) -> VecDeque<crate::types::ft_properties::FtContract> {
    let ft_contract_account_list_path =
        get_used_ft_contract_account_list_path(credentials_home_dir);
    serde_json::from_str(
        std::fs::read_to_string(ft_contract_account_list_path)
            .as_deref()
            .unwrap_or("[]"),
    )
    .unwrap_or_default()
}

pub fn update_used_ft_contract_account_list(
    credentials_home_dir: &std::path::Path,
    new_ft_contract: &crate::types::ft_properties::FtContract,
) {
    let mut ft_contract_accounts_list = get_used_ft_contract_account_list(credentials_home_dir);

    let used_ft_contract = ft_contract_accounts_list
        .iter()
        .position(|ft_contract| {
            ft_contract.ft_contract_account_id == new_ft_contract.ft_contract_account_id
        })
        .and_then(|position| ft_contract_accounts_list.remove(position))
        .unwrap_or_else(|| new_ft_contract.clone());

    ft_contract_accounts_list.push_front(used_ft_contract);

    let ft_contract_account_list_path =
        get_used_ft_contract_account_list_path(credentials_home_dir);
    if let Ok(ft_contract_account_list_buf) = serde_json::to_string(&ft_contract_accounts_list) {
        let _ = std::fs::write(ft_contract_account_list_path, ft_contract_account_list_buf);
    }
}

fn get_used_mt_ft_token_list_path(credentials_home_dir: &std::path::Path) -> std::path::PathBuf {
    credentials_home_dir.join("mt_ft_tokens.json")
}

pub fn get_used_mt_ft_token_list(
    credentials_home_dir: &std::path::Path,
) -> VecDeque<crate::types::mt_ft_properties::MtFtTokenInfo> {
    let mt_ft_token_list_path = get_used_mt_ft_token_list_path(credentials_home_dir);
    serde_json::from_str(
        std::fs::read_to_string(mt_ft_token_list_path)
            .as_deref()
            .unwrap_or("[]"),
    )
    .unwrap_or_default()
}

pub fn update_used_mt_ft_token_list(
    credentials_home_dir: &std::path::Path,
    new_mt_ft_token: &crate::types::mt_ft_properties::MtFtTokenInfo,
) {
    let mut mt_ft_token_list = get_used_mt_ft_token_list(credentials_home_dir);

    let used_token_id = mt_ft_token_list
        .iter()
        .position(|token| token == new_mt_ft_token)
        .and_then(|position| mt_ft_token_list.remove(position))
        .unwrap_or_else(|| new_mt_ft_token.clone());

    mt_ft_token_list.push_front(used_token_id);

    let mt_ft_token_list_path = get_used_mt_ft_token_list_path(credentials_home_dir);
    if let Ok(mt_ft_token_list_buf) = serde_json::to_string(&mt_ft_token_list) {
        let _ = std::fs::write(mt_ft_token_list_path, mt_ft_token_list_buf);
    }
}

pub fn save_cli_command(cli_cmd_str: &str) {
    let tmp_file_path = std::env::temp_dir().join(FINAL_COMMAND_FILE_NAME);

    let Ok(mut tmp_file) = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(tmp_file_path)
    else {
        eprintln!("Failed to open a temporary file to store a cli command");
        return;
    };

    if let Err(err) = writeln!(tmp_file, "{cli_cmd_str}") {
        eprintln!("Failed to store a cli command in a temporary file: {err}");
    }
}

/// Parses a JSON object with base64-encoded keys and values into a `BTreeMap<Vec<u8>, Vec<u8>>`.
///
/// Example input: `{"AAEC": "AwQF"}` (standard base64, padding optional)
/// Empty state: `{}`
pub fn parse_base64_kv_map(
    input: &str,
) -> color_eyre::eyre::Result<std::collections::BTreeMap<Vec<u8>, Vec<u8>>> {
    #[serde_as]
    #[derive(serde::Deserialize)]
    struct Data(
        #[serde_as(as = "std::collections::BTreeMap<Base64, Base64>")]
        std::collections::BTreeMap<Vec<u8>, Vec<u8>>,
    );

    let data: Data = serde_json::from_str(input)
        .map_err(|e| color_eyre::eyre::eyre!("Failed to parse base64 KV map: {e}"))?;
    Ok(data.0)
}

/// Deserializes a `DeterministicAccountStateInit` from borsh-serialized bytes.
pub fn parse_borsh_base64_state_init(
    bytes: &[u8],
) -> color_eyre::eyre::Result<
    near_primitives::deterministic_account_id::DeterministicAccountStateInit,
> {
    use borsh::BorshDeserialize;
    near_primitives::deterministic_account_id::DeterministicAccountStateInit::try_from_slice(bytes)
        .map_err(|e| color_eyre::eyre::eyre!("Failed to borsh-deserialize state init: {e}"))
}

/// Fetches all pages of an account's access key list with `fetch` and merges
/// them into one response. Pages after the first are pinned to the first page's block.
pub async fn fetch_access_key_list<E>(
    account_id: &near_primitives::types::AccountId,
    mut block_reference: near_primitives::types::BlockReference,
    mut fetch: impl AsyncFnMut(
        near_jsonrpc_client::methods::query::RpcQueryRequest,
    )
        -> Result<near_jsonrpc_primitives::types::query::RpcQueryResponse, E>,
) -> Result<near_jsonrpc_primitives::types::query::RpcQueryResponse, E> {
    let mut keys = vec![];
    let mut after_key = None;
    loop {
        let mut response = fetch(near_jsonrpc_client::methods::query::RpcQueryRequest {
            block_reference,
            request: near_primitives::views::QueryRequest::ViewAccessKeyList {
                account_id: account_id.clone(),
                after_key,
                limit: std::num::NonZeroU32::new(100),
            },
        })
        .await?;
        let near_jsonrpc_primitives::types::query::QueryResponseKind::AccessKeyList(page) =
            &mut response.kind
        else {
            return Ok(response);
        };
        let is_empty_page = page.keys.is_empty();
        keys.append(&mut page.keys);
        match page.last_key.take() {
            Some(last_key) if !is_empty_page => {
                after_key = Some(last_key);
                block_reference = near_primitives::types::BlockId::Hash(response.block_hash).into();
            }
            _ => {
                page.keys = keys;
                return Ok(response);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use near_jsonrpc_client::methods::send_tx::{RpcTransactionError, RpcTransactionResponse};
    use near_jsonrpc_primitives::types::query::{QueryResponseKind, RpcQueryResponse};
    use near_jsonrpc_primitives::types::transactions::TimeoutErrorCause;
    use near_primitives::types::{BlockId, BlockReference, Finality};
    use near_primitives::views::{AccessKeyInfoView, AccessKeyList, AccessKeyView, QueryRequest};

    #[test]
    fn get_used_mt_ft_token_list_reads_saved_tokens() {
        let credentials_dir = tempfile::tempdir().unwrap();
        std::fs::write(
            credentials_dir.path().join("mt_ft_tokens.json"),
            r#"[
                {
                    "symbol": "WRAP",
                    "name": "Wrapped NEAR",
                    "decimals": 24,
                    "token_id": "nep141:wrap.near"
                },
                {
                    "symbol": "TEST",
                    "name": "Test token",
                    "decimals": 9,
                    "token_id": "nep245:v2.omni.near:1117_token"
                }
            ]"#,
        )
        .unwrap();

        assert_eq!(
            get_used_mt_ft_token_list(credentials_dir.path()),
            VecDeque::from([
                crate::types::mt_ft_properties::MtFtTokenInfo {
                    mt_ft_metadata: crate::types::mt_ft_properties::MtFtMetadata {
                        symbol: "WRAP".to_string(),
                        name: "Wrapped NEAR".to_string(),
                        decimals: 24,
                    },
                    token_id: crate::types::mt_ft_properties::IntentsTokenId::Nep141(
                        "wrap.near".parse().unwrap(),
                    ),
                },
                crate::types::mt_ft_properties::MtFtTokenInfo {
                    mt_ft_metadata: crate::types::mt_ft_properties::MtFtMetadata {
                        symbol: "TEST".to_string(),
                        name: "Test token".to_string(),
                        decimals: 9,
                    },
                    token_id: crate::types::mt_ft_properties::IntentsTokenId::Nep245(
                        "v2.omni.near".parse().unwrap(),
                        "1117_token".to_string(),
                    ),
                },
            ])
        );
    }

    #[test]
    fn indent_json_matches_serde_json_pretty_output() {
        let json = serde_json::json!({
            "a": [],
            "b": {},
            "c": [1, -2.5, true, null, [[]], { "d": "" }],
            "e": "{\"k\": [1, 2]}\\",
            "f\n:": "\\\" , } ] Ж",
        });
        let pretty = serde_json::to_string_pretty(&json).unwrap();
        assert_eq!(indent_json(&json.to_string()), pretty);
        assert_eq!(indent_json(&pretty), pretty);
        assert_eq!(indent_json(" { \t} "), "{}");
        assert_eq!(indent_json("18446744073709551616"), "18446744073709551616");
    }

    #[test]
    fn resolve_ml_dsa_public_key_recovers_key_that_hashes_to_handle() {
        let public_key = near_crypto::ml_dsa_65_from_seed(&[7u8; 32])
            .unwrap()
            .public_key();
        let other_key = near_crypto::ml_dsa_65_from_seed(&[8u8; 32])
            .unwrap()
            .public_key();
        let local_json = serde_json::json!({ "public_key": public_key.to_string() }).to_string();
        let handle = near_crypto::PublicKeyHandle::from(&public_key);

        let network_config = crate::config::Config::default().network_connection["testnet"].clone();
        let network_name = network_config.network_name.clone();
        let credentials = tempfile::tempdir().unwrap();
        let account_id = "ml-dsa-picker.testnet";
        save_access_key_to_legacy_keychain(
            network_config,
            credentials.path().to_path_buf(),
            &local_json,
            &public_key,
            account_id,
        )
        .unwrap();

        assert_eq!(
            resolve_ml_dsa_public_key(&handle, || read_local_access_key_json(
                credentials.path(),
                &network_name,
                account_id,
                &handle
            )),
            Some(public_key)
        );
        assert_eq!(
            resolve_ml_dsa_public_key(&near_crypto::PublicKeyHandle::from(&other_key), || Some(
                local_json.clone()
            )),
            None
        );
        assert_eq!(resolve_ml_dsa_public_key(&handle, || None), None);
        assert_eq!(
            resolve_ml_dsa_public_key(&handle, || Some("{}".to_string())),
            None
        );
    }

    #[test]
    fn access_key_info_shows_ml_dsa_key_as_handle() {
        let public_key = near_crypto::ml_dsa_65_from_seed(&[7u8; 32])
            .unwrap()
            .public_key();
        let row = AccessKeyInfo {
            public_key: public_key.clone(),
            permission: near_primitives::views::AccessKeyPermissionView::FullAccess,
            network_name: "testnet".to_string(),
        }
        .to_string();

        assert!(row.contains(&near_crypto::PublicKeyHandle::from(&public_key).to_string()));
        assert!(!row.contains(&public_key.to_string()));
    }

    #[test]
    fn fetch_access_key_list_follows_pages() {
        let keys: Vec<near_crypto::PublicKeyHandle> = (0..3)
            .map(|i| {
                near_crypto::SecretKey::from_seed(near_crypto::KeyType::ED25519, &i.to_string())
                    .public_key()
                    .into()
            })
            .collect();
        let block_hash = near_primitives::hash::hash(b"block");
        let fetch = |pages: Vec<(
            &[near_crypto::PublicKeyHandle],
            Option<&near_crypto::PublicKeyHandle>,
        )>| {
            let mut pages = pages.into_iter();
            let mut requests = vec![];
            let response = futures::executor::block_on(fetch_access_key_list(
                &"alice.near".parse().unwrap(),
                Finality::Final.into(),
                async |request| {
                    requests.push(request);
                    let (keys, last_key) = pages.next().unwrap();
                    Ok::<_, ()>(RpcQueryResponse {
                        kind: QueryResponseKind::AccessKeyList(
                            AccessKeyList {
                                keys: keys
                                    .iter()
                                    .map(|public_key| AccessKeyInfoView {
                                        public_key: public_key.clone(),
                                        access_key: AccessKeyView {
                                            nonce: 0,
                                            permission: near_primitives::views::AccessKeyPermissionView::FullAccess,
                                        },
                                    })
                                    .collect(),
                                last_key: last_key.cloned(),
                            },
                        ),
                        block_height: 1,
                        block_hash,
                    })
                },
            ))
            .unwrap();
            let requests: Vec<_> = requests
                .into_iter()
                .map(|request| match request.request {
                    QueryRequest::ViewAccessKeyList {
                        after_key, limit, ..
                    } => (request.block_reference, after_key, limit),
                    _ => unreachable!(),
                })
                .collect();
            let keys: Vec<_> = response
                .access_key_list_view()
                .unwrap()
                .keys
                .into_iter()
                .map(|key| key.public_key)
                .collect();
            (keys, requests)
        };
        let limit = std::num::NonZeroU32::new(100);
        let first = BlockReference::from(Finality::Final);
        let pinned = BlockReference::from(BlockId::Hash(block_hash));

        assert_eq!(
            fetch(vec![(&keys[..2], Some(&keys[1])), (&keys[2..], None)]),
            (
                keys.clone(),
                vec![
                    (first.clone(), None, limit),
                    (pinned.clone(), Some(keys[1].clone()), limit),
                ]
            )
        );
        // An empty page ends the walk even if it carries a cursor.
        assert_eq!(
            fetch(vec![(&keys[..], Some(&keys[2])), (&[], Some(&keys[2]))]),
            (
                keys.clone(),
                vec![(first, None, limit), (pinned, Some(keys[2].clone()), limit)]
            )
        );
    }

    fn timeout_error(
        cause: Option<TimeoutErrorCause>,
    ) -> near_jsonrpc_client::errors::JsonRpcError<RpcTransactionError> {
        near_jsonrpc_client::errors::JsonRpcError::ServerError(
            near_jsonrpc_client::errors::JsonRpcServerError::HandlerError(
                RpcTransactionError::TimeoutError(cause),
            ),
        )
    }

    #[test]
    fn only_pending_timeouts_stop_retrying() {
        let pending = Some(TimeoutErrorCause::Pending {
            status: Box::new(RpcTransactionResponse {
                final_execution_outcome: None,
                final_execution_status: near_primitives::views::TxExecutionStatus::Included,
            }),
        });
        assert!(pending_transaction_status(&timeout_error(pending)).is_some());
        for cause in [None, Some(TimeoutErrorCause::NotObserved)] {
            let err = timeout_error(cause);
            assert!(pending_transaction_status(&err).is_none());
            assert!(rpc_transaction_error(&err).is_ok());
        }
    }

    #[test]
    fn quiet_ft_transfer_call_suppresses_only_full_refunds() {
        assert!(!should_print_quiet_return_value(br#""0""#, true));
        assert!(should_print_quiet_return_value(br#""50""#, true));
        assert!(should_print_quiet_return_value(br#""0""#, false));
        assert!(should_print_quiet_return_value(b"invalid", true));
    }
}
