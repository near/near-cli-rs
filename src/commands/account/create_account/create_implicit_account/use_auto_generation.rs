#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = crate::GlobalContext)]
#[interactive_clap(output_context = SaveWithUseAutoGenerationContext)]
pub struct SaveWithUseAutoGeneration {
    #[interactive_clap(long)]
    #[interactive_clap(skip_default_input_arg)]
    /// Which signature scheme should the new key pair use?
    signature_scheme: crate::common::SignatureScheme,
    #[interactive_clap(named_arg)]
    /// Specify a folder to save the implicit account file
    save_to_folder: super::SaveToFolder,
}

#[derive(Clone)]
struct SaveWithUseAutoGenerationContext(super::SaveImplicitAccountContext);

impl SaveWithUseAutoGenerationContext {
    pub fn from_previous_context(
        previous_context: crate::GlobalContext,
        scope: &<SaveWithUseAutoGeneration as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        let signature_scheme = scope.signature_scheme;
        let on_after_getting_folder_path_callback: super::OnAfterGettingFolderPathCallback =
            std::sync::Arc::new({
                move |folder_path| {
                    let key_pair_properties =
                        crate::common::generate_keypair_for_scheme(&signature_scheme)?;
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

impl From<SaveWithUseAutoGenerationContext> for super::SaveImplicitAccountContext {
    fn from(item: SaveWithUseAutoGenerationContext) -> Self {
        item.0
    }
}

impl SaveWithUseAutoGeneration {
    fn input_signature_scheme(
        _context: &crate::GlobalContext,
    ) -> color_eyre::eyre::Result<Option<crate::common::SignatureScheme>> {
        crate::common::input_signature_scheme()
    }
}
