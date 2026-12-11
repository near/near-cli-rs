#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = crate::GlobalContext)]
#[interactive_clap(output_context = SaveWithSeedPhraseContext)]
pub struct SaveWithSeedPhrase {
    /// Enter the seed-phrase for this account:
    master_seed_phrase: String,
    #[interactive_clap(long)]
    #[interactive_clap(skip_default_input_arg)]
    seed_phrase_hd_path: crate::types::slip10::BIP32Path,
    #[interactive_clap(long)]
    #[interactive_clap(skip_default_input_arg)]
    /// Which signature scheme should the new key pair use?
    signature_scheme: crate::common::SignatureScheme,
    #[interactive_clap(named_arg)]
    /// Specify a folder to save the implicit account file
    save_to_folder: super::SaveToFolder,
}

#[derive(Clone)]
struct SaveWithSeedPhraseContext(super::SaveImplicitAccountContext);

impl SaveWithSeedPhraseContext {
    pub fn from_previous_context(
        previous_context: crate::GlobalContext,
        scope: &<SaveWithSeedPhrase as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        let signature_scheme = scope.signature_scheme;
        let key_pair_properties: crate::common::KeyPairProperties =
            crate::common::get_key_pair_properties_from_seed_phrase_for_scheme(
                scope.seed_phrase_hd_path.clone(),
                scope.master_seed_phrase.clone(),
                &signature_scheme,
            )?;
        let on_after_getting_folder_path_callback: super::OnAfterGettingFolderPathCallback =
            std::sync::Arc::new({
                move |folder_path| {
                    super::save_account_key_file(
                        folder_path,
                        &key_pair_properties,
                        signature_scheme,
                        previous_context.verbosity,
                    )
                }
            });
        Ok(Self(super::SaveImplicitAccountContext {
            config: previous_context.config,
            on_after_getting_folder_path_callback,
        }))
    }
}

impl From<SaveWithSeedPhraseContext> for super::SaveImplicitAccountContext {
    fn from(item: SaveWithSeedPhraseContext) -> Self {
        item.0
    }
}

impl SaveWithSeedPhrase {
    pub fn input_seed_phrase_hd_path(
        _context: &crate::GlobalContext,
    ) -> color_eyre::eyre::Result<Option<crate::types::slip10::BIP32Path>> {
        crate::transaction_signature_options::sign_with_seed_phrase::input_seed_phrase_hd_path()
    }

    fn input_signature_scheme(
        _context: &crate::GlobalContext,
    ) -> color_eyre::eyre::Result<Option<crate::common::SignatureScheme>> {
        crate::common::input_signature_scheme()
    }
}
