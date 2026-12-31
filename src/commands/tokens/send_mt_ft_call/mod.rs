use color_eyre::eyre::ContextCompat;

use crate::types::mt_ft_properties::{IntentsTokenId, MtFtMetadata, TokenId};

mod amount_mt_ft;

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = super::TokensCommandsContext)]
#[interactive_clap(output_context = IntentContractIdContext)]
pub struct IntentContractId {
    #[interactive_clap(skip_default_input_arg)]
    /// What is the Intent Contract Identifier?
    mt_contract: crate::types::account_id::AccountId,
    #[interactive_clap(named_arg)]
    /// Enter the multi-token for the transfer
    token_id: MtFtToken,
}

#[derive(Debug, Clone)]
pub struct IntentContractIdContext {
    global_context: crate::GlobalContext,
    signer_account_id: near_primitives::types::AccountId,
    mt_contract: near_primitives::types::AccountId,
}

impl IntentContractIdContext {
    pub fn from_previous_context(
        previous_context: super::TokensCommandsContext,
        scope: &<IntentContractId as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        Ok(Self {
            global_context: previous_context.global_context,
            signer_account_id: previous_context.owner_account_id,
            mt_contract: scope.mt_contract.clone().into(),
        })
    }
}

impl IntentContractId {
    pub fn input_mt_contract(
        context: &super::TokensCommandsContext,
    ) -> color_eyre::eyre::Result<Option<crate::types::account_id::AccountId>> {
        crate::common::input_non_signer_account_id_from_used_account_list(
            &context.global_context.config.credentials_home_dir,
            "What is the account ID of a contract that supports the multi-token (MT) standard for a fungible token (FT)?",
        )
    }
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = IntentContractIdContext)]
#[interactive_clap(output_context = MtFtTokenContext)]
pub struct MtFtToken {
    #[interactive_clap(skip_default_input_arg)]
    /// Which multi-token do you want to transfer? (e.g., nep141:usdt.tether-token.near)
    token_id: IntentsTokenId,
    #[interactive_clap(subargs)]
    /// Specify sending MT-FT command parameters:
    amount_mt_ft: self::amount_mt_ft::AmountMtFt,
}

#[derive(Debug, Clone)]
pub struct MtFtTokenContext {
    global_context: crate::GlobalContext,
    signer_account_id: near_primitives::types::AccountId,
    mt_contract: near_primitives::types::AccountId,
    token_id: IntentsTokenId,
    mt_ft_metadata: MtFtMetadata,
}

impl MtFtTokenContext {
    pub fn from_previous_context(
        previous_context: IntentContractIdContext,
        scope: &<MtFtToken as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        let token_id = scope.token_id.clone();
        let mt_contract = previous_context.mt_contract;

        if previous_context.global_context.offline {
            let mt_ft_token =
                crate::common::get_used_mt_ft_token_list(&previous_context.global_context.config.credentials_home_dir)
                    .into_iter()
                    .find(|t| t.token_id == token_id)
                    .wrap_err_with(|| {
                        format!(
                            "Metadata for token ID <{token_id}> is not available in the local cache.\nRun this command in online mode once to fetch and cache the token metadata, then retry in offline mode.",
                        )
                    })?;
            return Ok(Self {
                global_context: previous_context.global_context,
                signer_account_id: previous_context.signer_account_id,
                mt_contract,
                token_id,
                mt_ft_metadata: mt_ft_token.mt_ft_metadata,
            });
        }

        let network_config = crate::common::find_network_where_account_exist(
            &previous_context.global_context,
            mt_contract.clone(),
        )?
        .wrap_err_with(|| format!("Contract <{mt_contract}> does not exist in networks"))?;

        let mt_ft_metadata = token_id.get_mt_ft_metadata(&network_config)?;

        crate::common::update_used_mt_ft_token_list(
            &previous_context.global_context.config.credentials_home_dir,
            &crate::types::mt_ft_properties::MtFtTokenInfo {
                mt_ft_metadata: mt_ft_metadata.clone(),
                token_id: token_id.clone(),
            },
        );

        Ok(Self {
            global_context: previous_context.global_context,
            signer_account_id: previous_context.signer_account_id,
            mt_contract,
            token_id,
            mt_ft_metadata,
        })
    }
}

impl MtFtToken {
    pub fn input_token_id(
        context: &IntentContractIdContext,
    ) -> color_eyre::eyre::Result<Option<IntentsTokenId>> {
        crate::commands::tokens::send_mt_ft::input_token_id(
            &context.global_context.config.credentials_home_dir,
        )
    }
}

#[allow(clippy::too_many_arguments)]
#[tracing::instrument(
    name = "Creating a pre-populated transaction for signature ...",
    skip_all
)]
pub fn get_prepopulated_transaction(
    mt_contract: &near_primitives::types::AccountId,
    receiver_account_id: &near_primitives::types::AccountId,
    token_id: TokenId,
    signer_id: &near_primitives::types::AccountId,
    amount_ft: &crate::types::ft_properties::FungibleToken,
    memo: &str,
    msg: &str,
    deposit: crate::types::near_token::NearToken,
    gas: crate::common::NearGas,
) -> color_eyre::eyre::Result<crate::commands::PrepopulatedTransaction> {
    tracing::info!(target: "near_teach_me", "Creating a pre-populated transaction for signature ...");
    let args_mt_transfer = serde_json::to_vec(&crate::types::mt_ft_properties::MtFtTransferCall {
        receiver_id: receiver_account_id.clone(),
        token_id,
        amount: amount_ft.amount(),
        approval: None, // The approval option is not currently in use, but it can be added in the future if needed.
        memo: if memo.is_empty() {
            None
        } else {
            Some(memo.to_string())
        },
        msg: msg.to_string(),
    })?;

    let action_mt_transfer = near_primitives::transaction::Action::FunctionCall(Box::new(
        near_primitives::transaction::FunctionCallAction {
            method_name: "mt_transfer_call".to_string(),
            args: args_mt_transfer,
            gas: near_primitives::gas::Gas::from_gas(gas.as_gas()),
            deposit: deposit.into(),
        },
    ));

    Ok(crate::commands::PrepopulatedTransaction {
        signer_id: signer_id.clone(),
        receiver_id: mt_contract.clone(),
        actions: vec![action_mt_transfer.clone()],
    })
}

#[cfg(test)]
mod tests {
    use super::get_prepopulated_transaction;
    use crate::types::{
        ft_properties::FungibleToken, mt_ft_properties::MtFtTransferCall, near_token::NearToken,
    };
    use std::str::FromStr;

    fn account_id(value: &str) -> near_primitives::types::AccountId {
        near_primitives::types::AccountId::from_str(value).unwrap()
    }

    fn assert_mt_transfer_call_action(memo: &str, expected_memo: Option<&str>) {
        let mt_contract = account_id("intents.near");
        let receiver_account_id = account_id("receiver.near");
        let signer_id = account_id("sender.near");
        let token_id = "nep141:wrap.near".to_string();
        let amount = FungibleToken::from_params_ft(123_456_789, 6, "USDC".to_string());
        let deposit = NearToken::from_yoctonear(1);
        let gas = crate::common::NearGas::from_tgas(100);
        let msg = "contract message";

        let transaction = get_prepopulated_transaction(
            &mt_contract,
            &receiver_account_id,
            token_id.clone(),
            &signer_id,
            &amount,
            memo,
            msg,
            deposit,
            gas,
        )
        .unwrap();

        assert_eq!(transaction.signer_id, signer_id);
        assert_eq!(transaction.receiver_id, mt_contract);
        assert_eq!(transaction.actions.len(), 1);

        let action = match &transaction.actions[0] {
            near_primitives::transaction::Action::FunctionCall(action) => action,
            other => panic!("Expected FunctionCall action, got {other:?}"),
        };

        assert_eq!(action.method_name, "mt_transfer_call");
        assert_eq!(
            action.gas,
            near_primitives::gas::Gas::from_gas(gas.as_gas())
        );
        assert_eq!(
            action.deposit,
            near_token::NearToken::from_yoctonear(deposit.as_yoctonear())
        );

        let transfer: MtFtTransferCall = serde_json::from_slice(&action.args).unwrap();
        assert_eq!(transfer.receiver_id, receiver_account_id);
        assert_eq!(transfer.token_id, token_id);
        assert_eq!(transfer.amount, amount.amount());
        assert_eq!(transfer.approval, None);
        assert_eq!(transfer.memo.as_deref(), expected_memo);
        assert_eq!(transfer.msg, msg);

        let args: serde_json::Value = serde_json::from_slice(&action.args).unwrap();
        assert_eq!(args["amount"], amount.amount().to_string());
    }

    #[test]
    fn creates_mt_transfer_call_action_with_expected_arguments() {
        assert_mt_transfer_call_action("transfer note", Some("transfer note"));
    }

    #[test]
    fn omits_empty_memo_from_mt_transfer_call_action() {
        assert_mt_transfer_call_action("", None);
    }

    #[test]
    fn preserves_empty_msg_in_mt_transfer_call_action() {
        let mt_contract = account_id("intents.near");
        let receiver_account_id = account_id("receiver.near");
        let signer_id = account_id("sender.near");
        let amount = FungibleToken::from_params_ft(1, 0, "TOKEN".to_string());

        let transaction = get_prepopulated_transaction(
            &mt_contract,
            &receiver_account_id,
            "nep245:v2.omni.near:token".to_string(),
            &signer_id,
            &amount,
            "",
            "",
            NearToken::from_yoctonear(1),
            crate::common::NearGas::from_tgas(100),
        )
        .unwrap();

        let action = match &transaction.actions[0] {
            near_primitives::transaction::Action::FunctionCall(action) => action,
            other => panic!("Expected FunctionCall action, got {other:?}"),
        };
        let transfer: MtFtTransferCall = serde_json::from_slice(&action.args).unwrap();

        assert_eq!(transfer.token_id, "nep245:v2.omni.near:token");
        assert_eq!(transfer.memo, None);
        assert_eq!(transfer.msg, "");
    }
}
