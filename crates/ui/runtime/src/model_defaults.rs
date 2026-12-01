use crate::{ModelDirectory, ModelSelection};
use bevy::prelude::*;

#[derive(Resource, Default)]
pub struct ModelDefaults(pub Option<ModelSelection>);

pub(crate) fn initialize(directory: Res<ModelDirectory>, mut defaults: ResMut<ModelDefaults>) {
    if directory.is_changed()
        && let ModelDirectory::Ready(models) = &*directory
    {
        defaults.0 = Some(ModelSelection::initial(models));
    }
}
