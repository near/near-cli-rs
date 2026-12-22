use color_eyre::eyre::WrapErr;
use strum::{EnumDiscriminants, EnumIter, EnumMessage};

pub const MAINNET_ACCOUNT_SPONSOR_ID: &str = "helper.trezu.near";
pub const SPONSOR_CREATE_UNIVERSAL_ACCOUNT_METHOD: &str = "create_universal_account";
pub const SPONSOR_CREATE_UNIVERSAL_ACCOUNT_GAS_TERAGAS: u64 = 50;

pub fn build_sponsor_create_universal_account_transaction(
    sponsor_account_id: near_primitives::types::AccountId,
    public_key: &near_crypto::PublicKey,
) -> color_eyre::eyre::Result<crate::commands::PrepopulatedTransaction> {
    let state_init = crate::common::key_only_universal_state_init(public_key);
    let args = serde_json::to_vec(&serde_json::json!({ "state_init": state_init }))?;
    Ok(crate::commands::PrepopulatedTransaction {
        signer_id: sponsor_account_id.clone(),
        receiver_id: sponsor_account_id,
        actions: vec![near_primitives::transaction::Action::FunctionCall(
            Box::new(near_primitives::transaction::FunctionCallAction {
                method_name: SPONSOR_CREATE_UNIVERSAL_ACCOUNT_METHOD.to_string(),
                args,
                gas: near_primitives::gas::Gas::from_teragas(
                    SPONSOR_CREATE_UNIVERSAL_ACCOUNT_GAS_TERAGAS,
                ),
                deposit: near_token::NearToken::from_yoctonear(0),
            }),
        )],
    })
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(context = crate::GlobalContext)]
pub struct InitializeWithSponsor {
    #[interactive_clap(subcommand)]
    key_source: SponsorKeySource,
}

#[derive(Debug, Clone, EnumDiscriminants, interactive_clap::InteractiveClap)]
#[interactive_clap(context = crate::GlobalContext)]
#[strum_discriminants(derive(EnumMessage, EnumIter))]
/// Select how to provide the public key for the universal (0u) account:
pub enum SponsorKeySource {
    #[strum_discriminants(strum(
        message = "use-access-key-file  - Read the public key from a saved access key file"
    ))]
    /// Read the public key from a saved access key file
    UseAccessKeyFile(UseAccessKeyFile),
    #[strum_discriminants(strum(message = "use-public-key       - Provide a public key directly"))]
    /// Provide a public key directly
    UsePublicKey(UsePublicKey),
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = crate::GlobalContext)]
#[interactive_clap(output_context = UseAccessKeyFileContext)]
pub struct UseAccessKeyFile {
    /// What is the location of the account access key file (path/to/0u....json)?
    file_path: crate::types::path_buf::PathBuf,
    #[interactive_clap(long)]
    #[interactive_clap(skip_interactive_input)]
    /// Account ID of the near-account-sponsor contract (defaults to helper.trezu.near on mainnet)
    sponsor_account_id: Option<crate::types::account_id::AccountId>,
    #[interactive_clap(named_arg)]
    /// Select network
    network_config: crate::network_for_transaction::NetworkForTransactionArgs,
}

#[derive(Clone)]
pub struct UseAccessKeyFileContext(SponsorActionContext);

impl UseAccessKeyFileContext {
    pub fn from_previous_context(
        previous_context: crate::GlobalContext,
        scope: &<UseAccessKeyFile as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        let data =
            std::fs::read_to_string(&scope.file_path).wrap_err("Access key file not found!")?;
        let key_pair: crate::transaction_signature_options::AccountKeyPair =
            serde_json::from_str(&data)
                .wrap_err_with(|| format!("Error reading data from file: {:?}", scope.file_path))?;
        Ok(Self(SponsorActionContext {
            global_context: previous_context,
            public_key: key_pair.public_key,
            sponsor_account_id: scope.sponsor_account_id.clone().map(Into::into),
        }))
    }
}

impl From<UseAccessKeyFileContext> for crate::commands::ActionContext {
    fn from(item: UseAccessKeyFileContext) -> Self {
        item.0.into()
    }
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = crate::GlobalContext)]
#[interactive_clap(output_context = UsePublicKeyContext)]
pub struct UsePublicKey {
    /// Enter the public key for the universal (0u) account:
    public_key: crate::types::public_key::PublicKey,
    #[interactive_clap(long)]
    #[interactive_clap(skip_interactive_input)]
    /// Account ID of the near-account-sponsor contract (defaults to helper.trezu.near on mainnet)
    sponsor_account_id: Option<crate::types::account_id::AccountId>,
    #[interactive_clap(named_arg)]
    /// Select network
    network_config: crate::network_for_transaction::NetworkForTransactionArgs,
}

#[derive(Clone)]
pub struct UsePublicKeyContext(SponsorActionContext);

impl UsePublicKeyContext {
    pub fn from_previous_context(
        previous_context: crate::GlobalContext,
        scope: &<UsePublicKey as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        Ok(Self(SponsorActionContext {
            global_context: previous_context,
            public_key: scope.public_key.clone().into(),
            sponsor_account_id: scope.sponsor_account_id.clone().map(Into::into),
        }))
    }
}

impl From<UsePublicKeyContext> for crate::commands::ActionContext {
    fn from(item: UsePublicKeyContext) -> Self {
        item.0.into()
    }
}

#[derive(Clone)]
struct SponsorActionContext {
    global_context: crate::GlobalContext,
    public_key: near_crypto::PublicKey,
    sponsor_account_id: Option<near_primitives::types::AccountId>,
}

// TODO(vsavchyn-dev): move this to local config
fn resolve_sponsor_account_id(
    override_id: Option<&near_primitives::types::AccountId>,
    network_config: &crate::config::NetworkConfig,
) -> color_eyre::eyre::Result<near_primitives::types::AccountId> {
    if let Some(account_id) = override_id {
        return Ok(account_id.clone());
    }
    if network_config.network_name == "mainnet" {
        return Ok(MAINNET_ACCOUNT_SPONSOR_ID
            .parse()
            .expect("mainnet sponsor account id is valid"));
    }
    color_eyre::eyre::bail!(
        "No default near-account-sponsor contract is configured for network <{}>. Pass --sponsor-account-id <account_id> to specify the sponsor contract.",
        network_config.network_name
    );
}

impl From<SponsorActionContext> for crate::commands::ActionContext {
    fn from(item: SponsorActionContext) -> Self {
        let universal_account_id =
            crate::common::derive_key_only_universal_account_id(&item.public_key);
        let public_key = item.public_key.clone();
        let sponsor_override = item.sponsor_account_id.clone();
        let get_prepopulated_transaction_after_getting_network_callback: crate::commands::GetPrepopulatedTransactionAfterGettingNetworkCallback =
            std::sync::Arc::new({
                let sponsor_override = sponsor_override.clone();
                move |network_config| {
                    let sponsor_account_id =
                        resolve_sponsor_account_id(sponsor_override.as_ref(), network_config)?;
                    build_sponsor_create_universal_account_transaction(
                        sponsor_account_id,
                        &public_key,
                    )
                }
            });

        let credentials_home_dir = item.global_context.config.credentials_home_dir.clone();
        let verbosity = item.global_context.verbosity;
        let on_after_sending_transaction_callback: crate::transaction_signature_options::OnAfterSendingTransactionCallback =
            std::sync::Arc::new({
                move |outcome_view, network_config| {
                    if matches!(
                        outcome_view.status,
                        near_primitives::views::FinalExecutionStatus::SuccessValue(_)
                    ) {
                        crate::common::update_used_account_list_as_signer(
                            &credentials_home_dir,
                            &universal_account_id,
                        );
                        if let crate::Verbosity::Interactive | crate::Verbosity::TeachMe = verbosity
                        {
                            let sponsor_account_id = resolve_sponsor_account_id(
                                sponsor_override.as_ref(),
                                network_config,
                            )
                            .map(|id| id.to_string())
                            .unwrap_or_default();
                            tracing_indicatif::suspend_tracing_indicatif(|| {
                                eprintln!(
                                    "\nUniversal account <{universal_account_id}> was initialized via sponsor <{sponsor_account_id}>."
                                );
                            });
                        }
                    }
                    Ok(())
                }
            });

        let interacting_with_account_ids = item.sponsor_account_id.into_iter().collect();

        Self {
            global_context: item.global_context,
            interacting_with_account_ids,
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
        }
    }
}
