use color_eyre::eyre::Context;
use strum::{EnumDiscriminants, EnumIter, EnumMessage};

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(context = super::ConstructTransactionSenderContext)]
pub struct UniversalStateInitReceiver {
    #[interactive_clap(subcommand)]
    pub state_init: UniversalStateInitModeCommand,
}

#[derive(Debug, EnumDiscriminants, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(context = super::ConstructTransactionSenderContext)]
#[strum_discriminants(derive(EnumMessage, EnumIter))]
#[non_exhaustive]
/// Provide universal state-init details:
pub enum UniversalStateInitModeCommand {
    #[strum_discriminants(strum(
        message = "use-global-hash       - Use a global contract code hash"
    ))]
    /// Use a global contract code hash
    UseGlobalHash(StateInitWithContractHashRef),
    #[strum_discriminants(strum(
        message = "use-global-account-id - Use a global contract account ID"
    ))]
    /// Use a global contract account ID
    UseGlobalAccountId(StateInitWithContractRefByAccount),
    #[strum_discriminants(strum(
        message = "no-code               - Create a universal account without contract code"
    ))]
    /// Create a universal account without contract code
    NoCode(StateInitWithoutCode),
    #[strum_discriminants(strum(
        message = "from-json             - Provide JSON-serialized universal state init inline"
    ))]
    /// Provide JSON-serialized universal state init inline
    FromJson(StateInitFromJson),
    #[strum_discriminants(strum(
        message = "from-json-file        - Read JSON-serialized universal state init from a file"
    ))]
    /// Read JSON-serialized universal state init from a file
    FromJsonFile(StateInitFromJsonFile),
    #[strum_discriminants(strum(
        message = "from-borsh-base64     - Provide borsh-serialized base64-encoded universal state init"
    ))]
    /// Provide borsh-serialized base64-encoded universal state init
    FromBorshBase64(StateInitFromBorshBase64),
    #[strum_discriminants(strum(
        message = "from-borsh-file       - Read borsh-serialized universal state init from a file"
    ))]
    /// Read borsh-serialized universal state init from a file
    FromBorshFile(StateInitFromBorshFile),
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = super::ConstructTransactionSenderContext)]
#[interactive_clap(output_context = StateInitWithContractHashRefContext)]
pub struct StateInitWithContractHashRef {
    /// Enter the global contract code hash:
    pub hash: crate::types::crypto_hash::CryptoHash,
    #[interactive_clap(subcommand)]
    data: Data,
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = super::ConstructTransactionSenderContext)]
#[interactive_clap(output_context = StateInitWithContractRefByAccountContext)]
pub struct StateInitWithContractRefByAccount {
    #[interactive_clap(skip_default_input_arg)]
    pub account_id: crate::types::account_id::AccountId,
    #[interactive_clap(subcommand)]
    data: Data,
}

impl StateInitWithContractRefByAccount {
    pub fn input_account_id(
        context: &super::ConstructTransactionSenderContext,
    ) -> color_eyre::eyre::Result<Option<crate::types::account_id::AccountId>> {
        crate::common::input_non_signer_account_id_from_used_account_list(
            &context.global_context.config.credentials_home_dir,
            "Enter the global contract account ID:",
        )
    }
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = super::ConstructTransactionSenderContext)]
#[interactive_clap(output_context = StateInitWithoutCodeContext)]
pub struct StateInitWithoutCode {
    #[interactive_clap(subcommand)]
    data: Data,
}

#[derive(Debug, Clone)]
pub struct StateInitModeContext {
    pub global_context: crate::GlobalContext,
    pub signer_account_id: near_primitives::types::AccountId,
    pub code: Option<near_primitives::action::GlobalContractIdentifier>,
}

#[derive(Debug, Clone)]
pub struct StateInitWithContractHashRefContext(StateInitModeContext);

impl StateInitWithContractHashRefContext {
    pub fn from_previous_context(
        previous_context: super::ConstructTransactionSenderContext,
        scope: &<StateInitWithContractHashRef as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        Ok(Self(StateInitModeContext {
            global_context: previous_context.global_context,
            signer_account_id: previous_context.signer_account_id,
            code: Some(near_primitives::action::GlobalContractIdentifier::CodeHash(
                scope.hash.into(),
            )),
        }))
    }
}

impl From<StateInitWithContractHashRefContext> for StateInitModeContext {
    fn from(item: StateInitWithContractHashRefContext) -> Self {
        item.0
    }
}

#[derive(Debug, Clone)]
pub struct StateInitWithContractRefByAccountContext(StateInitModeContext);

impl StateInitWithContractRefByAccountContext {
    pub fn from_previous_context(
        previous_context: super::ConstructTransactionSenderContext,
        scope: &<StateInitWithContractRefByAccount as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        Ok(Self(StateInitModeContext {
            global_context: previous_context.global_context,
            signer_account_id: previous_context.signer_account_id,
            code: Some(
                near_primitives::action::GlobalContractIdentifier::AccountId(
                    scope.account_id.clone().into(),
                ),
            ),
        }))
    }
}

impl From<StateInitWithContractRefByAccountContext> for StateInitModeContext {
    fn from(item: StateInitWithContractRefByAccountContext) -> Self {
        item.0
    }
}

#[derive(Debug, Clone)]
pub struct StateInitWithoutCodeContext(StateInitModeContext);

impl StateInitWithoutCodeContext {
    pub fn from_previous_context(
        previous_context: super::ConstructTransactionSenderContext,
        _scope: &<StateInitWithoutCode as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        Ok(Self(StateInitModeContext {
            global_context: previous_context.global_context,
            signer_account_id: previous_context.signer_account_id,
            code: None,
        }))
    }
}

impl From<StateInitWithoutCodeContext> for StateInitModeContext {
    fn from(item: StateInitWithoutCodeContext) -> Self {
        item.0
    }
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = super::ConstructTransactionSenderContext)]
#[interactive_clap(output_context = StateInitFromBorshBase64Context)]
pub struct StateInitFromBorshBase64 {
    /// Enter the borsh-base64 encoded UniversalStateInit:
    pub state_init_base64: crate::types::base64_bytes::Base64Bytes,
    #[interactive_clap(named_arg)]
    pub deposit: Deposit,
}

#[derive(Debug, Clone)]
pub struct StateInitFromBorshBase64Context(StateInitDataContext);

impl StateInitFromBorshBase64Context {
    pub fn from_previous_context(
        previous_context: super::ConstructTransactionSenderContext,
        scope: &<StateInitFromBorshBase64 as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        let state_init =
            crate::common::parse_borsh_universal_state_init(scope.state_init_base64.as_bytes())?;
        Ok(Self(StateInitDataContext::new(
            previous_context.global_context,
            previous_context.signer_account_id,
            state_init,
        )))
    }
}

impl From<StateInitFromBorshBase64Context> for StateInitDataContext {
    fn from(item: StateInitFromBorshBase64Context) -> Self {
        item.0
    }
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = super::ConstructTransactionSenderContext)]
#[interactive_clap(output_context = StateInitFromBorshFileContext)]
pub struct StateInitFromBorshFile {
    /// Enter the path to a file containing borsh-serialized UniversalStateInit:
    pub file_path: crate::types::path_buf::PathBuf,
    #[interactive_clap(named_arg)]
    pub deposit: Deposit,
}

#[derive(Debug, Clone)]
pub struct StateInitFromBorshFileContext(StateInitDataContext);

impl StateInitFromBorshFileContext {
    pub fn from_previous_context(
        previous_context: super::ConstructTransactionSenderContext,
        scope: &<StateInitFromBorshFile as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        let data = scope.file_path.read_bytes()?;
        let state_init = crate::common::parse_borsh_universal_state_init(&data)?;
        Ok(Self(StateInitDataContext::new(
            previous_context.global_context,
            previous_context.signer_account_id,
            state_init,
        )))
    }
}

impl From<StateInitFromBorshFileContext> for StateInitDataContext {
    fn from(item: StateInitFromBorshFileContext) -> Self {
        item.0
    }
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = super::ConstructTransactionSenderContext)]
#[interactive_clap(output_context = StateInitFromJsonContext)]
pub struct StateInitFromJson {
    /// Enter the JSON-serialized UniversalStateInit:
    pub state_init_json: String,
    #[interactive_clap(named_arg)]
    pub deposit: Deposit,
}

#[derive(Debug, Clone)]
pub struct StateInitFromJsonContext(StateInitDataContext);

impl StateInitFromJsonContext {
    pub fn from_previous_context(
        previous_context: super::ConstructTransactionSenderContext,
        scope: &<StateInitFromJson as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        let state_init = crate::common::parse_json_universal_state_init(&scope.state_init_json)?;
        Ok(Self(StateInitDataContext::new(
            previous_context.global_context,
            previous_context.signer_account_id,
            state_init,
        )))
    }
}

impl From<StateInitFromJsonContext> for StateInitDataContext {
    fn from(item: StateInitFromJsonContext) -> Self {
        item.0
    }
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = super::ConstructTransactionSenderContext)]
#[interactive_clap(output_context = StateInitFromJsonFileContext)]
pub struct StateInitFromJsonFile {
    /// Enter the path to a file containing JSON-serialized UniversalStateInit:
    pub file_path: crate::types::path_buf::PathBuf,
    #[interactive_clap(named_arg)]
    pub deposit: Deposit,
}

#[derive(Debug, Clone)]
pub struct StateInitFromJsonFileContext(StateInitDataContext);

impl StateInitFromJsonFileContext {
    pub fn from_previous_context(
        previous_context: super::ConstructTransactionSenderContext,
        scope: &<StateInitFromJsonFile as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        let json_str = std::fs::read_to_string(&scope.file_path).wrap_err_with(|| {
            format!(
                "Failed to open or read the file: {}",
                scope.file_path.0.display()
            )
        })?;
        let state_init = crate::common::parse_json_universal_state_init(&json_str)?;
        Ok(Self(StateInitDataContext::new(
            previous_context.global_context,
            previous_context.signer_account_id,
            state_init,
        )))
    }
}

impl From<StateInitFromJsonFileContext> for StateInitDataContext {
    fn from(item: StateInitFromJsonFileContext) -> Self {
        item.0
    }
}

#[derive(Debug, EnumDiscriminants, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(context = StateInitModeContext)]
#[strum_discriminants(derive(EnumMessage, EnumIter))]
#[non_exhaustive]
/// How would you like to provide the initial state data?
pub enum Data {
    #[strum_discriminants(strum(
        message = "data-from-json - Provide base64-encoded key-value JSON inline"
    ))]
    /// Provide base64-encoded key-value JSON inline
    DataFromJson(DataFromJson),
    #[strum_discriminants(strum(
        message = "data-from-file - Read base64-encoded key-value JSON data from a file"
    ))]
    /// Read base64-encoded key-value JSON data from a file
    DataFromFile(DataFromFile),
    #[strum_discriminants(strum(message = "no-data        - Start with empty initial state data"))]
    /// Start with empty initial state data
    NoData(NoData),
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = StateInitModeContext)]
#[interactive_clap(output_context = DataFromFileContext)]
pub struct DataFromFile {
    #[interactive_clap(skip_default_input_arg)]
    pub file_path: crate::types::path_buf::PathBuf,
    #[interactive_clap(subcommand)]
    access_keys: AccessKeys,
}

impl DataFromFile {
    pub fn input_file_path(
        _context: &StateInitModeContext,
    ) -> color_eyre::eyre::Result<Option<crate::types::path_buf::PathBuf>> {
        Ok(Some(
            inquire::CustomType::new(
                "Enter the path to the file with base64-encoded key-value JSON data:",
            )
            .prompt()?,
        ))
    }
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = StateInitModeContext)]
#[interactive_clap(output_context = DataFromJsonContext)]
pub struct DataFromJson {
    #[interactive_clap(skip_default_input_arg)]
    pub data: String,
    #[interactive_clap(subcommand)]
    access_keys: AccessKeys,
}

impl DataFromJson {
    pub fn input_data(_context: &StateInitModeContext) -> color_eyre::eyre::Result<Option<String>> {
        Ok(Some(
            inquire::Text::new(
                "Enter the base64-encoded key-value JSON data (e.g. '{\"AAEC\": \"AwQF\"}'):",
            )
            .prompt()?,
        ))
    }
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = StateInitModeContext)]
#[interactive_clap(output_context = NoDataContext)]
pub struct NoData {
    #[interactive_clap(subcommand)]
    access_keys: AccessKeys,
}

#[derive(Debug, Clone)]
pub struct StateInitCodeAndDataContext {
    pub global_context: crate::GlobalContext,
    pub signer_account_id: near_primitives::types::AccountId,
    pub code: Option<near_primitives::action::GlobalContractIdentifier>,
    pub data: std::collections::BTreeMap<Vec<u8>, Vec<u8>>,
}

#[derive(Debug, Clone)]
pub struct DataFromFileContext(StateInitCodeAndDataContext);

impl DataFromFileContext {
    pub fn from_previous_context(
        previous_context: StateInitModeContext,
        scope: &<DataFromFile as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        let json_str = std::fs::read_to_string(&scope.file_path).wrap_err_with(|| {
            format!(
                "Failed to open or read the file: {}",
                scope.file_path.0.display()
            )
        })?;
        let data = crate::common::parse_base64_kv_map(&json_str)?;
        Ok(Self(StateInitCodeAndDataContext {
            global_context: previous_context.global_context,
            signer_account_id: previous_context.signer_account_id,
            code: previous_context.code,
            data,
        }))
    }
}

impl From<DataFromFileContext> for StateInitCodeAndDataContext {
    fn from(item: DataFromFileContext) -> Self {
        item.0
    }
}

#[derive(Debug, Clone)]
pub struct DataFromJsonContext(StateInitCodeAndDataContext);

impl DataFromJsonContext {
    pub fn from_previous_context(
        previous_context: StateInitModeContext,
        scope: &<DataFromJson as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        let data = crate::common::parse_base64_kv_map(&scope.data)?;
        Ok(Self(StateInitCodeAndDataContext {
            global_context: previous_context.global_context,
            signer_account_id: previous_context.signer_account_id,
            code: previous_context.code,
            data,
        }))
    }
}

impl From<DataFromJsonContext> for StateInitCodeAndDataContext {
    fn from(item: DataFromJsonContext) -> Self {
        item.0
    }
}

#[derive(Debug, Clone)]
pub struct NoDataContext(StateInitCodeAndDataContext);

impl NoDataContext {
    pub fn from_previous_context(
        previous_context: StateInitModeContext,
        _scope: &<NoData as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        Ok(Self(StateInitCodeAndDataContext {
            global_context: previous_context.global_context,
            signer_account_id: previous_context.signer_account_id,
            code: previous_context.code,
            data: std::collections::BTreeMap::new(),
        }))
    }
}

impl From<NoDataContext> for StateInitCodeAndDataContext {
    fn from(item: NoDataContext) -> Self {
        item.0
    }
}

#[derive(Debug, EnumDiscriminants, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(context = StateInitCodeAndDataContext)]
#[strum_discriminants(derive(EnumMessage, EnumIter))]
#[non_exhaustive]
/// Would you like to add initial full-access keys?
pub enum AccessKeys {
    #[strum_discriminants(strum(message = "no-access-keys   - Do not add initial access keys"))]
    /// Do not add initial access keys
    NoAccessKeys(NoAccessKeys),
    #[strum_discriminants(strum(
        message = "with-access-keys - Add initial full-access keys (public keys or key handles)"
    ))]
    /// Add initial full-access keys (public keys or key handles)
    WithAccessKeys(WithAccessKeys),
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = StateInitCodeAndDataContext)]
#[interactive_clap(output_context = NoAccessKeysContext)]
pub struct NoAccessKeys {
    #[interactive_clap(named_arg)]
    pub deposit: Deposit,
}

#[derive(Debug, Clone)]
pub struct NoAccessKeysContext(StateInitDataContext);

impl NoAccessKeysContext {
    pub fn from_previous_context(
        previous_context: StateInitCodeAndDataContext,
        _scope: &<NoAccessKeys as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        let state_init = crate::common::build_universal_state_init(
            previous_context.code,
            previous_context.data,
            [],
        );
        Ok(Self(StateInitDataContext::new(
            previous_context.global_context,
            previous_context.signer_account_id,
            state_init,
        )))
    }
}

impl From<NoAccessKeysContext> for StateInitDataContext {
    fn from(item: NoAccessKeysContext) -> Self {
        item.0
    }
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = StateInitCodeAndDataContext)]
#[interactive_clap(output_context = WithAccessKeysContext)]
pub struct WithAccessKeys {
    /// Enter a comma-separated list of public keys or key handles:
    pub access_keys: crate::types::public_key_list::PublicKeyHandleList,
    #[interactive_clap(named_arg)]
    pub deposit: Deposit,
}

#[derive(Debug, Clone)]
pub struct WithAccessKeysContext(StateInitDataContext);

impl WithAccessKeysContext {
    pub fn from_previous_context(
        previous_context: StateInitCodeAndDataContext,
        scope: &<WithAccessKeys as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        let state_init = crate::common::build_universal_state_init(
            previous_context.code,
            previous_context.data,
            scope.access_keys.0.clone(),
        );
        Ok(Self(StateInitDataContext::new(
            previous_context.global_context,
            previous_context.signer_account_id,
            state_init,
        )))
    }
}

impl From<WithAccessKeysContext> for StateInitDataContext {
    fn from(item: WithAccessKeysContext) -> Self {
        item.0
    }
}

#[derive(Debug, Clone)]
pub struct StateInitDataContext {
    pub global_context: crate::GlobalContext,
    pub signer_account_id: near_primitives::types::AccountId,
    pub state_init: near_primitives::universal_state_init::UniversalStateInit,
    pub receiver_account_id: near_primitives::types::AccountId,
}

impl StateInitDataContext {
    fn new(
        global_context: crate::GlobalContext,
        signer_account_id: near_primitives::types::AccountId,
        state_init: near_primitives::universal_state_init::UniversalStateInit,
    ) -> Self {
        let receiver_account_id = crate::common::derive_universal_account_id(&state_init);
        Self {
            global_context,
            signer_account_id,
            state_init,
            receiver_account_id,
        }
    }
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = StateInitDataContext)]
#[interactive_clap(output_context = DepositContext)]
pub struct Deposit {
    #[interactive_clap(skip_default_input_arg)]
    pub deposit: crate::types::near_token::NearToken,
    #[interactive_clap(subcommand)]
    pub next_actions: super::add_action_1::NextAction,
}

impl Deposit {
    pub fn input_deposit(
        _context: &StateInitDataContext,
    ) -> color_eyre::eyre::Result<Option<crate::types::near_token::NearToken>> {
        Ok(Some(
            inquire::CustomType::new("What is the deposit for the state init call?")
                .with_starting_input("0 NEAR")
                .prompt()?,
        ))
    }
}

#[derive(Debug, Clone)]
pub struct DepositContext(super::ConstructTransactionContext);

impl DepositContext {
    pub fn from_previous_context(
        previous_context: StateInitDataContext,
        scope: &<Deposit as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        let deposit: near_token::NearToken = scope.deposit.into();
        Ok(Self(super::ConstructTransactionContext {
            global_context: previous_context.global_context,
            signer_account_id: previous_context.signer_account_id,
            receiver_account_id: previous_context.receiver_account_id,
            actions: vec![near_primitives::transaction::Action::UniversalStateInit(
                Box::new(near_primitives::action::UniversalStateInitAction {
                    state_init: previous_context.state_init.to_raw(),
                    deposit,
                }),
            )],
            sign_as_delegate_action: false,
        }))
    }
}

impl From<DepositContext> for super::ConstructTransactionContext {
    fn from(item: DepositContext) -> Self {
        item.0
    }
}
