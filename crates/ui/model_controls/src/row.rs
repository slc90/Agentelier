use crate::{fast, picker};
use agentelier_ui_agent_host::{ModelDirectory, ModelEdit, ModelSelection};
use bevy::{asset::AssetPath, prelude::*, scene::SceneScope, ui::UiSystems};
use bevy_widgetry::{
    combo_box::WidgetryComboBoxAppExt, list_view::WidgetryListModel,
    scene::WidgetrySceneCommandsExt, text::WidgetryText, toggle_button::WidgetryToggleButtonPlugin,
};

#[derive(Component)]
pub struct ModelControls {
    pub(super) scope: &'static str,
    pub selection: Option<ModelSelection>,
    pub read_only: bool,
}

#[derive(EntityEvent)]
pub struct ModelSelectionChanged {
    pub entity: Entity,
    pub selection: ModelSelection,
}

pub fn model_controls(scope: &'static str) -> impl Scene {
    bsn! {
        template(move |_| Ok(ModelControls { scope, selection: None, read_only: false }))
        Node { align_items: AlignItems::Center, min_width: px(0) }
    }
}

pub struct ModelControlsPlugin(fast::Icons);

impl ModelControlsPlugin {
    pub fn new(fast_off: AssetPath<'static>, fast_on: AssetPath<'static>) -> Self {
        Self(fast::Icons {
            off: fast_off,
            on: fast_on,
        })
    }
}

impl Plugin for ModelControlsPlugin {
    fn build(&self, app: &mut App) {
        app.register_widgetry_combo_box::<String>()
            .unwrap_or_else(|error| panic!("Could not register model setting options: {error}"));
        if !app.is_plugin_added::<WidgetryToggleButtonPlugin>() {
            app.add_plugins(WidgetryToggleButtonPlugin);
        }
        app.insert_resource(self.0.clone())
            .add_systems(Update, build_rows)
            .add_systems(
                PostUpdate,
                (
                    sync_status,
                    picker::sync,
                    fast::sync,
                    fast::sync_icons,
                    crate::readout::sync,
                )
                    .before(UiSystems::Prepare),
            );
        #[cfg(feature = "brp")]
        picker::register_parts(app);
    }
}

#[derive(Component)]
struct Status(Entity);

#[derive(Component)]
struct Fields(Entity);

fn build_rows(
    rows: Query<(Entity, &ModelControls), Added<ModelControls>>,
    icons: Res<fast::Icons>,
    mut commands: Commands,
) {
    for (row, controls) in &rows {
        let scope = controls.scope;
        commands
            .spawn_scene_with_error_handler(crate::readout::scene(row, scope, &icons))
            .insert(ChildOf(row));
        let models = commands
            .spawn((WidgetryListModel::<String>::default(), ChildOf(row)))
            .id();
        let efforts = commands
            .spawn((WidgetryListModel::<String>::default(), ChildOf(row)))
            .id();
        let fast = fast::field(row, scope, &icons);
        commands
            .spawn_scene_with_error_handler(bsn! {
                template(move |_| Ok(Status(row)))
                Text("正在读取模型列表") WidgetryText
                TextLayout { linebreak: bevy::text::LineBreak::WordOrCharacter }
                @address(scope, "model.status")
            })
            .insert(ChildOf(row));
        commands
            .spawn_scene_with_error_handler(bsn! {
                template(move |_| Ok(Fields(row)))
                Node { display: Display::None, align_items: AlignItems::Center, column_gap: px(7) }
                Children [
                    @picker::field(row, scope, models, picker::Kind::Model)--
                    @picker::field(row, scope, efforts, picker::Kind::Effort)--
                    {SceneScope(fast)}
                ]
            })
            .insert(ChildOf(row));
    }
}

fn sync_status(
    directory: Res<ModelDirectory>,
    rows: Query<&ModelControls>,
    mut status: Query<(&Status, &mut Node, &mut Text)>,
    mut fields: Query<(&Fields, &mut Node), Without<Status>>,
) {
    for (owner, mut node, mut text) in &mut status {
        let message = match &*directory {
            ModelDirectory::Failed(reason) => Some(reason.as_str()),
            ModelDirectory::Ready(_)
                if rows.get(owner.0).is_ok_and(|row| row.selection.is_some()) =>
            {
                None
            }
            _ => Some("正在读取模型列表"),
        };
        node.reborrow()
            .map_unchanged(|node| &mut node.display)
            .set_if_neq(if message.is_some() {
                Display::Flex
            } else {
                Display::None
            });
        if let Some(message) = message
            && text.0 != message
        {
            text.0 = message.to_owned();
        }
    }
    for (owner, mut node) in &mut fields {
        let visible = matches!(*directory, ModelDirectory::Ready(_))
            && rows
                .get(owner.0)
                .is_ok_and(|row| !row.read_only && row.selection.is_some());
        node.reborrow()
            .map_unchanged(|node| &mut node.display)
            .set_if_neq(if visible {
                Display::Flex
            } else {
                Display::None
            });
    }
}

pub(super) fn edit(
    row: Entity,
    current: &ModelControls,
    directory: &ModelDirectory,
    edit: ModelEdit<'_>,
    commands: &mut Commands,
) {
    if let ModelDirectory::Ready(models) = directory
        && !current.read_only
        && let Some(selection) = &current.selection
        && let Some(next) = selection.edited(models, edit)
        && next != *selection
    {
        commands.trigger(ModelSelectionChanged {
            entity: row,
            selection: next,
        });
    }
}

pub(super) fn address(_scope: &'static str, _key: &'static str) -> impl Scene {
    #[cfg(feature = "brp")]
    return bsn! { template(move |_| Ok(agentelier_ui_runtime::brp::BrpEntity::new(_scope, _key))) };
    #[cfg(not(feature = "brp"))]
    bsn! {}
}
