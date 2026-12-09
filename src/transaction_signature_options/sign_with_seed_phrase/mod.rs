use std::str::FromStr;

use inquire::CustomType;

#[derive(Debug, Clone, interactive_clap_derive::InteractiveClap)]
#[interactive_clap(input_context = crate::commands::TransactionContext)]
#[interactive_clap(output_context = SignSeedPhraseContext)]
pub struct SignSeedPhrase {
    /// Enter the seed-phrase for this account:
    master_seed_phrase: String,
    #[interactive_clap(long)]
    #[interactive_clap(skip_default_input_arg)]
    seed_phrase_hd_path: crate::types::slip10::BIP32Path,
    #[interactive_clap(long)]
    #[interactive_clap(skip_interactive_input)]
    signature_scheme: Option<crate::common::SignatureScheme>,
    #[interactive_clap(long)]
    #[interactive_clap(skip_default_input_arg)]
    pub nonce: Option<u64>,
    #[interactive_clap(long)]
    #[interactive_clap(skip_default_input_arg)]
    pub block_hash: Option<crate::types::crypto_hash::CryptoHash>,
    #[interactive_clap(long)]
    #[interactive_clap(skip_default_input_arg)]
    pub block_height: Option<near_primitives::types::BlockHeight>,
    #[interactive_clap(long)]
    #[interactive_clap(skip_interactive_input)]
    pub nonce_index: Option<u64>,
    #[interactive_clap(long)]
    #[interactive_clap(skip_interactive_input)]
    meta_transaction_valid_for: Option<u64>,
    #[interactive_clap(subcommand)]
    submit: super::Submit,
}

#[derive(Clone)]
pub struct SignSeedPhraseContext(pub(crate) super::SubmitContext);

impl SignSeedPhraseContext {
    #[tracing::instrument(name = "Signing the transaction using the seed phrase ...", skip_all)]
    pub fn from_previous_context(
        previous_context: crate::commands::TransactionContext,
        scope: &<SignSeedPhrase as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        tracing::info!(target: "near_teach_me", "Signing the transaction using the seed phrase ...");

        let key_pair_properties = match scope.signature_scheme {
            Some(scheme) => crate::common::get_key_pair_properties_from_seed_phrase_for_scheme(
                scope.seed_phrase_hd_path.clone(),
                scope.master_seed_phrase.clone(),
                &scheme,
            )?,
            None if crate::common::is_universal_account(
                &previous_context.prepopulated_transaction.signer_id,
            ) =>
            {
                if let Ok(ml_dsa_props) =
                    crate::common::get_key_pair_properties_from_seed_phrase_for_scheme(
                        scope.seed_phrase_hd_path.clone(),
                        scope.master_seed_phrase.clone(),
                        &crate::common::SignatureScheme::MlDsa65,
                    )
                    && ml_dsa_props.implicit_account_id
                        == previous_context.prepopulated_transaction.signer_id
                {
                    ml_dsa_props
                } else {
                    crate::common::get_key_pair_properties_from_seed_phrase(
                        scope.seed_phrase_hd_path.clone(),
                        scope.master_seed_phrase.clone(),
                    )?
                }
            }
            None => crate::common::get_key_pair_properties_from_seed_phrase(
                scope.seed_phrase_hd_path.clone(),
                scope.master_seed_phrase.clone(),
            )?,
        };

        let signer_secret_key: near_crypto::SecretKey =
            near_crypto::SecretKey::from_str(&key_pair_properties.secret_keypair_str)?;
        let signer_public_key =
            near_crypto::PublicKey::from_str(&key_pair_properties.public_key_str)?;

        Ok(Self(
            super::universal_bootstrap::sign_transaction_with_software_key(
                previous_context,
                signer_public_key,
                signer_secret_key,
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

impl From<SignSeedPhraseContext> for super::SubmitContext {
    fn from(item: SignSeedPhraseContext) -> Self {
        item.0
    }
}

impl SignSeedPhrase {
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

    fn input_seed_phrase_hd_path(
        _context: &crate::commands::TransactionContext,
    ) -> color_eyre::eyre::Result<Option<crate::types::slip10::BIP32Path>> {
        input_seed_phrase_hd_path()
    }
}

pub fn input_seed_phrase_hd_path()
-> color_eyre::eyre::Result<Option<crate::types::slip10::BIP32Path>> {
    Ok(Some(
        CustomType::new("Enter seed phrase HD Path (if you're not sure, keep the default):")
            .with_starting_input("m/44'/397'/0'")
            .prompt()?,
    ))
}
