use crate::{ModelDirectory, ModelEdit, ModelSelection};
use agentelier_ui_config::{AppConfig, ConfigFile};
use bevy::prelude::*;

#[derive(Resource, Default)]
pub struct ModelDefaults(pub Option<ModelSelection>);

impl ModelDefaults {
    pub fn save(
        &mut self,
        config: &mut AppConfig,
        file: &ConfigFile,
        selection: &ModelSelection,
    ) -> std::io::Result<()> {
        config.save_model_defaults(file, selection)?;
        self.0 = Some(selection.clone());
        Ok(())
    }
}

pub(crate) fn initialize(
    directory: Res<ModelDirectory>,
    config: Res<AppConfig>,
    mut defaults: ResMut<ModelDefaults>,
) {
    if directory.is_changed()
        && let ModelDirectory::Ready(models) = &*directory
    {
        defaults.0 = Some(
            config
                .model_defaults()
                .and_then(|saved| saved.edited(models, ModelEdit::Model(&saved.model)))
                .unwrap_or_else(|| ModelSelection::initial(models)),
        );
    }
}
