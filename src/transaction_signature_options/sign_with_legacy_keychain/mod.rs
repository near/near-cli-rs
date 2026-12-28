extern crate dirs;

use std::str::FromStr;

use color_eyre::eyre::{ContextCompat, WrapErr};
use inquire::{CustomType, Select};

use crate::common::JsonRpcClientExt;
use crate::common::RpcQueryResponseExt;

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = crate::commands::TransactionContext)]
#[interactive_clap(output_context = SignLegacyKeychainContext)]
pub struct SignLegacyKeychain {
    #[interactive_clap(long)]
    #[interactive_clap(skip_default_input_arg)]
    signer_public_key: Option<crate::types::public_key::PublicKeyOrKeyHandle>,
    #[interactive_clap(long)]
    #[interactive_clap(skip_default_input_arg)]
    nonce: Option<u64>,
    #[interactive_clap(long)]
    #[interactive_clap(skip_default_input_arg)]
    pub block_hash: Option<crate::types::crypto_hash::CryptoHash>,
    #[interactive_clap(long)]
    #[interactive_clap(skip_default_input_arg)]
    pub block_height: Option<near_primitives::types::BlockHeight>,
    #[interactive_clap(long)]
    #[interactive_clap(skip_interactive_input)]
    nonce_index: Option<u64>,
    #[interactive_clap(long)]
    #[interactive_clap(skip_interactive_input)]
    meta_transaction_valid_for: Option<u64>,
    #[interactive_clap(subcommand)]
    submit: super::Submit,
}

#[derive(Clone)]
pub struct SignLegacyKeychainContext(pub(crate) super::SubmitContext);

impl SignLegacyKeychainContext {
    #[tracing::instrument(
        name = "Signing the transaction with a key saved in legacy keychain ...",
        skip_all
    )]
    pub fn from_previous_context(
        previous_context: crate::commands::TransactionContext,
        scope: &<SignLegacyKeychain as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        tracing::info!(target: "near_teach_me", "Signing the transaction with a key saved in legacy keychain ...");

        let network_config = previous_context.network_config.clone();

        // A `--nonce-index` means the user wants to sign with a gas key, so match
        // gas-key credential files (gas keys are excluded from the ordinary
        // full-access selection); otherwise keep the full-access-only behavior.
        let want_gas_key = scope.nonce_index.is_some();

        let keychain_folder = previous_context
            .global_context
            .config
            .credentials_home_dir
            .join(&network_config.network_name);
        let signer_keychain_folder =
            keychain_folder.join(previous_context.prepopulated_transaction.signer_id.as_str());
        let fallback_account_file = keychain_folder.join(format!(
            "{}.json",
            previous_context.prepopulated_transaction.signer_id
        ));
        let signer_access_key_file_path: std::path::PathBuf = {
            if previous_context.global_context.offline || scope.signer_public_key.is_some() {
                let signer_public_key = scope.signer_public_key.as_ref().wrap_err(
                    "Signer public key is required to sign a transaction in offline mode",
                )?;
                let keychain_key_id = signer_public_key.to_string();
                let key_file = signer_keychain_folder
                    .join(format!("{}.json", keychain_key_id.replace(':', "_")));
                if !key_file.exists() && fallback_account_file.exists() {
                    fallback_account_file
                } else {
                    key_file
                }
            } else if signer_keychain_folder.exists() {
                match network_config
                    .json_rpc_client()
                    .blocking_call_view_access_key_list(
                        &previous_context.prepopulated_transaction.signer_id,
                        near_primitives::types::Finality::Final.into(),
                    ) {
                    Ok(rpc_response) => {
                        let full_access_key_filenames = rpc_response
                            .access_key_list_view()?
                            .keys
                            .iter()
                            .filter(|access_key_info| {
                                if want_gas_key {
                                    super::is_gas_key_permission(
                                        &access_key_info.access_key.permission,
                                    )
                                } else {
                                    matches!(
                                        access_key_info.access_key.permission,
                                        near_primitives::views::AccessKeyPermissionView::FullAccess
                                    )
                                }
                            })
                            .map(|access_key_info| {
                                format!(
                                    "{}.json",
                                    access_key_info.public_key.to_string().replace(":", "_")
                                )
                                .into()
                            })
                            .collect::<std::collections::HashSet<std::ffi::OsString>>();

                        signer_keychain_folder
                            .read_dir()
                            .wrap_err("There are no access keys found in the keychain for the signer account. Import an access key for an account before signing transactions with keychain.")?
                            .filter_map(Result::ok)
                            .find(|entry| full_access_key_filenames.contains(&entry.file_name()))
                            .map(|signer_access_key| signer_access_key.path())
                            .unwrap_or_else(|| fallback_account_file.clone())
                    }
                    Err(err)
                        if super::universal_bootstrap::is_universal_uninitialized_rpc_error(
                            &previous_context.prepopulated_transaction.signer_id,
                            &err,
                        ) =>
                    {
                        super::universal_bootstrap::find_matching_universal_key_file(
                            &signer_keychain_folder,
                            &fallback_account_file,
                            &previous_context.prepopulated_transaction.signer_id,
                        )
                        .unwrap_or_else(|| fallback_account_file.clone())
                    }
                    Err(err) => {
                        return Err(err).wrap_err_with(|| {
                            format!(
                                "Failed to fetch access KeyList for {}",
                                previous_context.prepopulated_transaction.signer_id
                            )
                        });
                    }
                }
            } else {
                fallback_account_file
            }
        };
        let signer_access_key_json =
            std::fs::read(&signer_access_key_file_path).wrap_err_with(|| {
                format!(
                    "Access key file for account <{}> on network <{}> not found! \nSearch location: {:?}",
                    previous_context.prepopulated_transaction.signer_id,
                    network_config.network_name, signer_access_key_file_path
                )
            })?;
        let signer_access_key: super::AccountKeyPair =
            serde_json::from_slice(&signer_access_key_json).wrap_err_with(|| {
                format!(
                    "Error reading data from file: {:?}",
                    signer_access_key_file_path
                )
            })?;
        // The fallback file is named after the account, so it can hold a different key.
        if let Some(signer_public_key) = &scope.signer_public_key
            && near_crypto::PublicKeyHandle::from(&signer_access_key.public_key)
                != signer_public_key.0
        {
            color_eyre::eyre::bail!(
                "Access key <{signer_public_key}> for account <{}> on network <{}> not found! \nFile {:?} holds a different key.",
                previous_context.prepopulated_transaction.signer_id,
                network_config.network_name,
                signer_access_key_file_path
            );
        }

        Ok(Self(
            super::universal_bootstrap::sign_transaction_with_software_key(
                previous_context,
                signer_access_key.public_key,
                signer_access_key.private_key,
                super::universal_bootstrap::OfflineSignParams {
                    nonce: scope.nonce,
                    block_hash: scope.block_hash,
                    block_height: scope.block_height,
                    nonce_index: scope.nonce_index,
                    meta_transaction_valid_for: scope.meta_transaction_valid_for,
                },
            )?,
        ))
    }
}

impl From<SignLegacyKeychainContext> for super::SubmitContext {
    fn from(item: SignLegacyKeychainContext) -> Self {
        item.0
    }
}

impl SignLegacyKeychain {
    fn input_signer_public_key(
        context: &crate::commands::TransactionContext,
    ) -> color_eyre::eyre::Result<Option<crate::types::public_key::PublicKeyOrKeyHandle>> {
        if context.global_context.offline {
            let network_config = context.network_config.clone();

            let mut path =
                std::path::PathBuf::from(&context.global_context.config.credentials_home_dir);

            let dir_name = network_config.network_name;
            path.push(&dir_name);

            path.push(context.prepopulated_transaction.signer_id.to_string());

            let signer_dir = path.read_dir()?;

            let key_list = signer_dir
                .filter_map(|entry| entry.ok())
                .filter_map(|entry| entry.file_name().into_string().ok())
                .map(|file_name_str| file_name_str.replace(".json", "").replace('_', ":"))
                .filter_map(|public_key| {
                    crate::types::public_key::PublicKeyOrKeyHandle::from_str(&public_key).ok()
                })
                .collect::<Vec<_>>();

            let selected_input = Select::new("Choose a public key:", key_list).prompt()?;

            return Ok(Some(selected_input));
        }
        Ok(None)
    }

    fn input_nonce(
        context: &crate::commands::TransactionContext,
    ) -> color_eyre::eyre::Result<Option<u64>> {
        if context.global_context.offline {
            return Ok(Some(
                CustomType::<u64>::new("Enter a nonce for the access key:").prompt()?,
            ));
        }
        Ok(None)
    }

    fn input_block_hash(
        context: &crate::commands::TransactionContext,
    ) -> color_eyre::eyre::Result<Option<crate::types::crypto_hash::CryptoHash>> {
        if context.global_context.offline {
            return Ok(Some(
                CustomType::<crate::types::crypto_hash::CryptoHash>::new(
                    "Enter recent block hash:",
                )
                .prompt()?,
            ));
        }
        Ok(None)
    }

    fn input_block_height(
        context: &crate::commands::TransactionContext,
    ) -> color_eyre::eyre::Result<Option<near_primitives::types::BlockHeight>> {
        if context.global_context.offline {
            return Ok(Some(
                CustomType::<near_primitives::types::BlockHeight>::new(
                    "Enter recent block height:",
                )
                .prompt()?,
            ));
        }
        Ok(None)
    }
}
