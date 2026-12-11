use color_eyre::eyre::Context;
use serde_with::{base64::Base64, serde_as};
use strum::{EnumDiscriminants, EnumIter, EnumMessage};

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(context = crate::GlobalContext)]
pub struct UniversalStateInit {
    #[interactive_clap(subcommand)]
    state_init: UniversalStateInitModeCommand,
}

#[derive(Debug, EnumDiscriminants, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(context = crate::GlobalContext)]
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
#[interactive_clap(input_context = crate::GlobalContext)]
#[interactive_clap(output_context = StateInitWithContractHashRefContext)]
pub struct StateInitWithContractHashRef {
    /// Enter the global contract code hash:
    pub hash: crate::types::crypto_hash::CryptoHash,
    #[interactive_clap(subcommand)]
    data: Data,
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = crate::GlobalContext)]
#[interactive_clap(output_context = StateInitWithContractRefByAccountContext)]
pub struct StateInitWithContractRefByAccount {
    #[interactive_clap(skip_default_input_arg)]
    pub account_id: crate::types::account_id::AccountId,
    #[interactive_clap(subcommand)]
    data: Data,
}

impl StateInitWithContractRefByAccount {
    pub fn input_account_id(
        context: &crate::GlobalContext,
    ) -> color_eyre::eyre::Result<Option<crate::types::account_id::AccountId>> {
        crate::common::input_non_signer_account_id_from_used_account_list(
            &context.config.credentials_home_dir,
            "Enter the global contract account ID:",
        )
    }
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = crate::GlobalContext)]
#[interactive_clap(output_context = StateInitWithoutCodeContext)]
pub struct StateInitWithoutCode {
    #[interactive_clap(subcommand)]
    data: Data,
}

#[derive(Debug, Clone)]
pub struct StateInitModeContext {
    pub global_context: crate::GlobalContext,
    pub code: Option<near_primitives::action::GlobalContractIdentifier>,
}

#[derive(Debug, Clone)]
pub struct StateInitWithContractHashRefContext(StateInitModeContext);

impl StateInitWithContractHashRefContext {
    pub fn from_previous_context(
        previous_context: crate::GlobalContext,
        scope: &<StateInitWithContractHashRef as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        Ok(Self(StateInitModeContext {
            global_context: previous_context,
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
        previous_context: crate::GlobalContext,
        scope: &<StateInitWithContractRefByAccount as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        Ok(Self(StateInitModeContext {
            global_context: previous_context,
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
        previous_context: crate::GlobalContext,
        _scope: &<StateInitWithoutCode as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        Ok(Self(StateInitModeContext {
            global_context: previous_context,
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
#[interactive_clap(input_context = crate::GlobalContext)]
#[interactive_clap(output_context = StateInitFromBorshBase64Context)]
pub struct StateInitFromBorshBase64 {
    /// Enter the borsh-base64 encoded UniversalStateInit:
    pub state_init_base64: crate::types::base64_bytes::Base64Bytes,
    #[interactive_clap(subcommand)]
    action: StateInitAction,
}

#[derive(Debug, Clone)]
pub struct StateInitFromBorshBase64Context(StateInitDataContext);

impl StateInitFromBorshBase64Context {
    pub fn from_previous_context(
        previous_context: crate::GlobalContext,
        scope: &<StateInitFromBorshBase64 as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        let state_init =
            crate::common::parse_borsh_universal_state_init(scope.state_init_base64.as_bytes())?;
        Ok(Self(StateInitDataContext::new(
            previous_context,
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
#[interactive_clap(input_context = crate::GlobalContext)]
#[interactive_clap(output_context = StateInitFromBorshFileContext)]
pub struct StateInitFromBorshFile {
    /// Enter the path to a file containing borsh-serialized UniversalStateInit:
    pub file_path: crate::types::path_buf::PathBuf,
    #[interactive_clap(subcommand)]
    action: StateInitAction,
}

#[derive(Debug, Clone)]
pub struct StateInitFromBorshFileContext(StateInitDataContext);

impl StateInitFromBorshFileContext {
    pub fn from_previous_context(
        previous_context: crate::GlobalContext,
        scope: &<StateInitFromBorshFile as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        let data = scope.file_path.read_bytes()?;
        let state_init = crate::common::parse_borsh_universal_state_init(&data)?;
        Ok(Self(StateInitDataContext::new(
            previous_context,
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
#[interactive_clap(input_context = crate::GlobalContext)]
#[interactive_clap(output_context = StateInitFromJsonContext)]
pub struct StateInitFromJson {
    /// Enter the JSON-serialized UniversalStateInit:
    pub state_init_json: String,
    #[interactive_clap(subcommand)]
    action: StateInitAction,
}

#[derive(Debug, Clone)]
pub struct StateInitFromJsonContext(StateInitDataContext);

impl StateInitFromJsonContext {
    pub fn from_previous_context(
        previous_context: crate::GlobalContext,
        scope: &<StateInitFromJson as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        let state_init = crate::common::parse_json_universal_state_init(&scope.state_init_json)?;
        Ok(Self(StateInitDataContext::new(
            previous_context,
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
#[interactive_clap(input_context = crate::GlobalContext)]
#[interactive_clap(output_context = StateInitFromJsonFileContext)]
pub struct StateInitFromJsonFile {
    /// Enter the path to a file containing JSON-serialized UniversalStateInit:
    pub file_path: crate::types::path_buf::PathBuf,
    #[interactive_clap(subcommand)]
    action: StateInitAction,
}

#[derive(Debug, Clone)]
pub struct StateInitFromJsonFileContext(StateInitDataContext);

impl StateInitFromJsonFileContext {
    pub fn from_previous_context(
        previous_context: crate::GlobalContext,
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
            previous_context,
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
    /// Enter the path to the file with base64-encoded key-value JSON data:
    pub file_path: crate::types::path_buf::PathBuf,
    #[interactive_clap(subcommand)]
    access_keys: AccessKeys,
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = StateInitModeContext)]
#[interactive_clap(output_context = DataFromJsonContext)]
pub struct DataFromJson {
    /// Enter the base64-encoded key-value JSON data (e.g. '{"AAEC": "AwQF"}'):
    pub data: String,
    #[interactive_clap(subcommand)]
    access_keys: AccessKeys,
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
    #[interactive_clap(subcommand)]
    action: StateInitAction,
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
    #[interactive_clap(subcommand)]
    action: StateInitAction,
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
    pub state_init: near_primitives::universal_state_init::UniversalStateInit,
    pub receiver_account_id: near_primitives::types::AccountId,
}

impl StateInitDataContext {
    fn new(
        global_context: crate::GlobalContext,
        state_init: near_primitives::universal_state_init::UniversalStateInit,
    ) -> Self {
        let receiver_account_id = crate::common::derive_universal_account_id(&state_init);
        Self {
            global_context,
            state_init,
            receiver_account_id,
        }
    }
}

#[derive(Debug, EnumDiscriminants, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(context = StateInitDataContext)]
#[strum_discriminants(derive(EnumMessage, EnumIter))]
#[non_exhaustive]
/// What would you like to do with the universal state-init?
pub enum StateInitAction {
    #[strum_discriminants(strum(
        message = "execute - Submit a transaction to initialize the universal account"
    ))]
    /// Submit a transaction to initialize the universal account
    Execute(Deposit),
    #[strum_discriminants(strum(message = "inspect - Inspect universal state-init details"))]
    /// Inspect universal state-init details
    Inspect(Inspect),
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(context = StateInitDataContext)]
pub struct Inspect {
    #[interactive_clap(subcommand)]
    action: InspectAction,
}

#[derive(Debug, EnumDiscriminants, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(context = StateInitDataContext)]
#[strum_discriminants(derive(EnumMessage, EnumIter))]
#[non_exhaustive]
/// What would you like to inspect?
pub enum InspectAction {
    #[strum_discriminants(strum(
        message = "account-id  - Inspect the derived universal account ID"
    ))]
    /// Inspect the derived universal account ID
    AccountId(InspectAccountId),
    #[strum_discriminants(strum(message = "state-init  - Inspect the universal state-init"))]
    /// Inspect the universal state-init
    StateInit(InspectStateInit),
    #[strum_discriminants(strum(message = "kv-map      - Inspect the key-value data map"))]
    /// Inspect the key-value data map
    KvMap(InspectKvMap),
    #[strum_discriminants(strum(message = "access-keys - Inspect the initial access key handles"))]
    /// Inspect the initial access key handles
    AccessKeys(InspectAccessKeys),
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = StateInitDataContext)]
#[interactive_clap(output_context = InspectAccountIdContext)]
pub struct InspectAccountId {}

#[derive(Debug, Clone)]
pub struct InspectAccountIdContext;

impl InspectAccountIdContext {
    pub fn from_previous_context(
        previous_context: StateInitDataContext,
        _scope: &<InspectAccountId as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        println!("{}", previous_context.receiver_account_id);
        Ok(Self)
    }
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(context = StateInitDataContext)]
pub struct InspectStateInit {
    #[interactive_clap(subcommand)]
    format: InspectStateInitFormat,
}

#[derive(Debug, EnumDiscriminants, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(context = StateInitDataContext)]
#[strum_discriminants(derive(EnumMessage, EnumIter))]
/// In which format would you like to display the universal state-init?
pub enum InspectStateInitFormat {
    #[strum_discriminants(strum(message = "json  - JSON-serialized"))]
    /// JSON-serialized
    Json(InspectStateInitJson),
    #[strum_discriminants(strum(message = "borsh - Borsh-serialized base64"))]
    /// Borsh-serialized base64
    Borsh(InspectStateInitBorsh),
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = StateInitDataContext)]
#[interactive_clap(output_context = InspectStateInitBorshContext)]
pub struct InspectStateInitBorsh {}

#[derive(Debug, Clone)]
pub struct InspectStateInitBorshContext;

impl InspectStateInitBorshContext {
    pub fn from_previous_context(
        previous_context: StateInitDataContext,
        _scope: &<InspectStateInitBorsh as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        let raw = previous_context.state_init.to_raw();
        println!("{}", near_primitives::serialize::to_base64(&raw.0));
        Ok(Self)
    }
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = StateInitDataContext)]
#[interactive_clap(output_context = InspectStateInitJsonContext)]
pub struct InspectStateInitJson {}

#[derive(Debug, Clone)]
pub struct InspectStateInitJsonContext;

impl InspectStateInitJsonContext {
    pub fn from_previous_context(
        previous_context: StateInitDataContext,
        _scope: &<InspectStateInitJson as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        println!(
            "{}",
            serde_json::to_string_pretty(&previous_context.state_init).map_err(|e| {
                color_eyre::eyre::eyre!("Failed to serialize universal state-init to JSON: {e}")
            })?
        );
        Ok(Self)
    }
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = StateInitDataContext)]
#[interactive_clap(output_context = InspectKvMapContext)]
pub struct InspectKvMap {}

#[derive(Debug, Clone)]
pub struct InspectKvMapContext;

impl InspectKvMapContext {
    pub fn from_previous_context(
        previous_context: StateInitDataContext,
        _scope: &<InspectKvMap as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        #[serde_as]
        #[derive(serde::Serialize)]
        struct Data(
            #[serde_as(as = "std::collections::BTreeMap<Base64, Base64>")]
            std::collections::BTreeMap<Vec<u8>, Vec<u8>>,
        );

        let data = Data(previous_context.state_init.data().clone());
        println!(
            "{}",
            serde_json::to_string(&data).expect("Data should be serializable")
        );
        Ok(Self)
    }
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = StateInitDataContext)]
#[interactive_clap(output_context = InspectAccessKeysContext)]
pub struct InspectAccessKeys {}

#[derive(Debug, Clone)]
pub struct InspectAccessKeysContext;

impl InspectAccessKeysContext {
    pub fn from_previous_context(
        previous_context: StateInitDataContext,
        _scope: &<InspectAccessKeys as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        println!(
            "{}",
            serde_json::to_string(previous_context.state_init.access_keys())
                .expect("Access keys should be serializable")
        );
        Ok(Self)
    }
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = StateInitDataContext)]
#[interactive_clap(output_context = DepositContext)]
pub struct Deposit {
    #[interactive_clap(skip_default_input_arg)]
    pub deposit: crate::types::near_token::NearToken,
    #[interactive_clap(named_arg)]
    /// What is the signer account ID?
    sign_as: SignerAccountId,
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
pub struct DepositContext {
    pub global_context: crate::GlobalContext,
    pub state_init: near_primitives::universal_state_init::UniversalStateInit,
    pub receiver_account_id: near_primitives::types::AccountId,
    pub deposit: near_token::NearToken,
}

impl DepositContext {
    pub fn from_previous_context(
        previous_context: StateInitDataContext,
        scope: &<Deposit as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        Ok(Self {
            global_context: previous_context.global_context,
            state_init: previous_context.state_init,
            receiver_account_id: previous_context.receiver_account_id,
            deposit: scope.deposit.into(),
        })
    }
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = DepositContext)]
#[interactive_clap(output_context = SignerAccountIdContext)]
pub struct SignerAccountId {
    #[interactive_clap(skip_default_input_arg)]
    /// What is the signer account ID?
    signer_account_id: crate::types::account_id::AccountId,
    #[interactive_clap(named_arg)]
    /// Select network
    network_config: crate::network_for_transaction::NetworkForTransactionArgs,
}

impl SignerAccountId {
    pub fn input_signer_account_id(
        context: &DepositContext,
    ) -> color_eyre::eyre::Result<Option<crate::types::account_id::AccountId>> {
        crate::common::input_signer_account_id_from_used_account_list(
            &context.global_context.config.credentials_home_dir,
            "What is the signer account ID?",
        )
    }
}

#[derive(Debug, Clone)]
pub struct SignerAccountIdContext {
    pub global_context: crate::GlobalContext,
    pub state_init: near_primitives::universal_state_init::UniversalStateInit,
    pub receiver_account_id: near_primitives::types::AccountId,
    pub deposit: near_token::NearToken,
    pub signer_account_id: near_primitives::types::AccountId,
}

impl SignerAccountIdContext {
    pub fn from_previous_context(
        previous_context: DepositContext,
        scope: &<SignerAccountId as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        Ok(Self {
            global_context: previous_context.global_context,
            state_init: previous_context.state_init,
            receiver_account_id: previous_context.receiver_account_id,
            deposit: previous_context.deposit,
            signer_account_id: scope.signer_account_id.clone().into(),
        })
    }
}

impl From<SignerAccountIdContext> for crate::commands::ActionContext {
    fn from(item: SignerAccountIdContext) -> Self {
        let signer_id = item.signer_account_id.clone();
        let receiver_id = item.receiver_account_id.clone();
        let offline = item.global_context.offline;

        let get_prepopulated_transaction_after_getting_network_callback: crate::commands::GetPrepopulatedTransactionAfterGettingNetworkCallback =
            std::sync::Arc::new({
                move |network_config| {
                    if !offline {
                        use crate::common::{JsonRpcClientExt as _, RpcQueryResponseExt as _};
                        let receiver_id = &item.receiver_account_id;
                        let result = network_config
                            .json_rpc_client()
                            .blocking_call_view_account(
                                receiver_id,
                                near_primitives::types::Finality::Final.into(),
                            );
                        // A funded 0u account exists in RPC as Uninitialized and still needs
                        // UniversalStateInit; only skip when already initialized.
                        if let Ok(response) = result
                            && let Ok(account_view) = response.account_view()
                            && account_view.state.is_initialized()
                        {
                            eprintln!(
                                "\nUniversal account <{}> is already initialized on <{}> network. No transaction needed.",
                                receiver_id,
                                network_config.network_name,
                            );
                            return Ok(crate::commands::PrepopulatedTransaction {
                                signer_id: item.signer_account_id.clone(),
                                receiver_id: item.receiver_account_id.clone(),
                                actions: vec![],
                            });
                        }
                    }
                    Ok(crate::commands::PrepopulatedTransaction {
                        signer_id: item.signer_account_id.clone(),
                        receiver_id: item.receiver_account_id.clone(),
                        actions: vec![near_primitives::transaction::Action::UniversalStateInit(
                            Box::new(near_primitives::action::UniversalStateInitAction {
                                state_init: item.state_init.to_raw(),
                                deposit: item.deposit,
                            }),
                        )],
                    })
                }
            });

        Self {
            global_context: item.global_context,
            interacting_with_account_ids: vec![signer_id, receiver_id],
            get_prepopulated_transaction_after_getting_network_callback,
            on_before_signing_callback: std::sync::Arc::new(
                |_prepopulated_unsigned_transaction, _network_config| Ok(()),
            ),
            on_before_sending_transaction_callback: std::sync::Arc::new(
                |_signed_transaction, _network_config| Ok(String::new()),
            ),
            on_after_sending_transaction_callback: std::sync::Arc::new(
                |_outcome_view, _network_config| Ok(()),
            ),
            on_sending_delegate_action_callback: None,
            sign_as_delegate_action: false,
            suppress_function_return_value: false,
        }
    }
}
