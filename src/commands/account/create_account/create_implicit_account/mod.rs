use std::io::Write;
use std::str::FromStr;

use color_eyre::eyre::Context;
use inquire::CustomType;
use strum::{EnumDiscriminants, EnumIter, EnumMessage};

pub mod initialize_with_sponsor;
mod use_auto_generation;
#[cfg(feature = "ledger")]
mod use_ledger;
mod use_seed_phrase;

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(context = crate::GlobalContext)]
pub struct ImplicitAccount {
    #[interactive_clap(subcommand)]
    mode: Mode,
}

#[derive(Debug, Clone, EnumDiscriminants, interactive_clap_derive::InteractiveClap)]
#[interactive_clap(context = crate::GlobalContext)]
#[strum_discriminants(derive(EnumMessage, EnumIter))]
/// Choose a mode to create an implicit account:
pub enum Mode {
    #[strum_discriminants(strum(
        message = "use-auto-generation      - Use auto-generation to create an implicit or universal (0u) account"
    ))]
    /// Use auto-generation to create an implicit or universal (0u) account
    UseAutoGeneration(self::use_auto_generation::SaveWithUseAutoGeneration),
    #[cfg(feature = "ledger")]
    #[strum_discriminants(strum(
        message = "use-ledger               - Use ledger to create an implicit account"
    ))]
    /// Use ledger to create an implicit account
    UseLedger(self::use_ledger::SaveWithLedger),
    #[strum_discriminants(strum(
        message = "use-seed-phrase          - Use seed phrase to create an implicit or universal (0u) account"
    ))]
    /// Use seed phrase to create an implicit or universal (0u) account
    UseSeedPhrase(self::use_seed_phrase::SaveWithSeedPhrase),
    #[strum_discriminants(strum(
        message = "initialize-with-sponsor  - Initialize a zero-balance 0u universal account via near-account-sponsor"
    ))]
    /// Initialize a zero-balance 0u universal account via near-account-sponsor
    InitializeWithSponsor(self::initialize_with_sponsor::InitializeWithSponsor),
}

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = SaveImplicitAccountContext)]
#[interactive_clap(output_context = SaveToFolderContext)]
pub struct SaveToFolder {
    #[interactive_clap(skip_default_input_arg)]
    /// Enter the file path where to save the implicit account:
    folder_path: crate::types::path_buf::PathBuf,
}

#[derive(Clone)]
struct SaveToFolderContext;

impl SaveToFolderContext {
    pub fn from_previous_context(
        previous_context: SaveImplicitAccountContext,
        scope: &<SaveToFolder as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        (previous_context.on_after_getting_folder_path_callback)(
            &scope.folder_path.clone().into(),
        )?;
        Ok(Self)
    }
}

impl SaveToFolder {
    fn input_folder_path(
        context: &SaveImplicitAccountContext,
    ) -> color_eyre::eyre::Result<Option<crate::types::path_buf::PathBuf>> {
        Ok(Some(
            CustomType::new("Enter the file path where to save the implicit account:")
                .with_starting_input(&format!(
                    "{}/implicit",
                    context.config.credentials_home_dir.to_string_lossy()
                ))
                .prompt()?,
        ))
    }
}

pub type OnAfterGettingFolderPathCallback =
    std::sync::Arc<dyn Fn(&std::path::PathBuf) -> crate::CliResult>;

#[derive(Clone)]
pub struct SaveImplicitAccountContext {
    config: crate::config::Config,
    on_after_getting_folder_path_callback: OnAfterGettingFolderPathCallback,
}

pub(super) fn save_account_key_file(
    folder_path: &std::path::Path,
    key_pair_properties: &crate::common::KeyPairProperties,
    signature_scheme: crate::common::SignatureScheme,
    verbosity: crate::Verbosity,
) -> crate::CliResult {
    let buf = serde_json::json!({
        "master_seed_phrase": key_pair_properties.master_seed_phrase,
        "seed_phrase_hd_path": key_pair_properties.seed_phrase_hd_path,
        "implicit_account_id": key_pair_properties.implicit_account_id,
        "public_key": key_pair_properties.public_key_str,
        "private_key": key_pair_properties.secret_keypair_str,
    })
    .to_string();

    std::fs::create_dir_all(folder_path)?;
    let file_path = folder_path.join(format!("{}.json", key_pair_properties.implicit_account_id));
    std::fs::File::create(&file_path)
        .wrap_err_with(|| format!("Failed to create file: {file_path:?}"))?
        .write_all(buf.as_bytes())
        .wrap_err_with(|| format!("Failed to write to file: {folder_path:?}"))?;

    if let crate::Verbosity::Interactive | crate::Verbosity::TeachMe = verbosity {
        if matches!(signature_scheme, crate::common::SignatureScheme::MlDsa65) {
            let public_key = near_crypto::PublicKey::from_str(&key_pair_properties.public_key_str)?;
            let key_handle = near_crypto::PublicKeyHandle::from(&public_key);
            eprintln!(
                "\nUniversal Account ID: {}",
                key_pair_properties.implicit_account_id
            );
            eprintln!("Public Key Handle:    {key_handle}");
        }
        eprintln!("\nThe file {file_path:?} was saved successfully");
    }

    Ok(())
}
