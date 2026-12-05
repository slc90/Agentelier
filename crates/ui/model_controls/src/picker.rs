use crate::row::{ModelControls, address, edit};
use agentelier_ui_agent_host::{ModelDirectory, ModelEdit};
use bevy::{prelude::*, ui_widgets::ValueChange};
use bevy_widgetry::{
    combo_box::{WidgetryComboBox, WidgetryComboBoxParts},
    list_view::{
        WidgetryListItemId, WidgetryListModel, WidgetryListSelectionState, WidgetryListViewRenderer,
    },
    text::WidgetryText,
};

#[cfg(feature = "brp")]
pub(super) fn register_parts(app: &mut App) {
    use agentelier_ui_runtime::brp::{BrpEntity, BrpRegistrationPlugin};
    use bevy_widgetry::list_view::WidgetryListViewItem;
    if !app.is_plugin_added::<BrpRegistrationPlugin>() {
        return;
    }
    app.add_systems(
        Last,
        |fields: Query<(&Picker, Ref<WidgetryComboBoxParts>)>,
         owners: Query<&ModelControls>,
         options: Query<(Entity, &WidgetryListViewItem), Changed<WidgetryListViewItem>>,
         lists: Query<&WidgetryListModel<String>>,
         parents: Query<&ChildOf>,
         mut commands: Commands| {
            for (field, parts) in &fields {
                let Ok(owner) = owners.get(field.row) else {
                    continue;
                };
                let prefix = match field.kind {
                    Kind::Model => "model",
                    Kind::Effort => "effort",
                };
                if parts.is_changed() {
                    for (entity, suffix) in [
                        (parts.trigger, "trigger"),
                        (parts.popup, "popup"),
                        (parts.list, "options"),
                    ] {
                        commands
                            .entity(entity)
                            .try_insert(BrpEntity::new(owner.scope, format!("{prefix}.{suffix}")));
                    }
                }
                for (entity, option) in &options {
                    if parents
                        .iter_ancestors(entity)
                        .any(|ancestor| ancestor == parts.list)
                        && let Some(value) = lists
                            .get(field.source)
                            .ok()
                            .and_then(|list| list.get_by_id(option.id))
                    {
                        commands.entity(entity).try_insert(BrpEntity::new(
                            owner.scope,
                            format!("{prefix}.option/{value}"),
                        ));
                    }
                }
            }
        },
    );
}

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Model,
    Effort,
}

#[derive(Component)]
pub(super) struct Picker {
    row: Entity,
    source: Entity,
    kind: Kind,
}

pub(super) fn field(row: Entity, scope: &'static str, source: Entity, kind: Kind) -> impl Scene {
    let (label, key, width) = match kind {
        Kind::Model => ("模型", "model.selector", 170.0),
        Kind::Effort => ("推理强度", "model.effort", 96.0),
    };
    bsn! {
        @WidgetryComboBox::<String> {
            @source: source, @max_visible_items: 6,
            @renderer: {WidgetryListViewRenderer::new(|value: &String| bsn_list! { Text({value.clone()}) WidgetryText })},
        }
        template(move |_| Ok(Picker { row, source, kind }))
        template(move |_| Ok(AccessibleLabel::new(label)))
        @address(scope, key)
        Node { width: px(width) }
        on(selected)
    }
}

fn selected(
    event: On<ValueChange<Option<WidgetryListItemId>>>,
    fields: Query<&Picker>,
    lists: Query<&WidgetryListModel<String>>,
    rows: Query<&ModelControls>,
    directory: Res<ModelDirectory>,
    mut commands: Commands,
) {
    let field = fields
        .get(event.source)
        .unwrap_or_else(|error| panic!("Model picker missing: {error}"));
    let list = lists
        .get(field.source)
        .unwrap_or_else(|error| panic!("Model options missing: {error}"));
    let Some(value) = event.value.and_then(|id| list.get_by_id(id)) else {
        return;
    };
    let row = rows
        .get(field.row)
        .unwrap_or_else(|error| panic!("Model row missing: {error}"));
    edit(
        field.row,
        row,
        &directory,
        match field.kind {
            Kind::Model => ModelEdit::Model(value),
            Kind::Effort => ModelEdit::Effort(value),
        },
        &mut commands,
    );
}

pub(super) fn sync(
    directory: Res<ModelDirectory>,
    rows: Query<&ModelControls>,
    fields: Query<(Entity, &Picker, &WidgetryComboBoxParts)>,
    mut lists: Query<&mut WidgetryListModel<String>>,
    states: Query<&WidgetryListSelectionState>,
    mut commands: Commands,
) {
    let ModelDirectory::Ready(models) = &*directory else {
        return;
    };
    for (entity, field, parts) in &fields {
        let Some(selection) = rows
            .get(field.row)
            .ok()
            .filter(|row| !row.read_only)
            .and_then(|row| row.selection.as_ref())
        else {
            continue;
        };
        let mut list = lists
            .get_mut(field.source)
            .unwrap_or_else(|error| panic!("Model options missing: {error}"));
        let selected = match field.kind {
            Kind::Model => {
                fill(&mut list, models.iter().map(|model| &model.id));
                &selection.model
            }
            Kind::Effort => {
                let model = models
                    .iter()
                    .find(|model| model.id == selection.model)
                    .unwrap_or_else(|| panic!("Editable model {} is missing", selection.model));
                fill(&mut list, model.efforts.iter());
                &selection.effort
            }
        };
        let id = (0..list.len())
            .find(|&index| list.get(index) == Some(selected))
            .and_then(|index| list.id(index))
            .unwrap_or_else(|| panic!("Selected value {selected} is missing from the model field"));
        if states
            .get(parts.list)
            .is_ok_and(|state| state.selected_id() != Some(id))
        {
            WidgetryComboBox::<String>::select_id(&mut commands, entity, id);
        }
    }
}

fn fill<'a>(
    list: &mut Mut<'_, WidgetryListModel<String>>,
    values: impl Iterator<Item = &'a String> + Clone,
) {
    if (0..list.len())
        .filter_map(|index| list.get(index))
        .eq(values.clone())
    {
        return;
    }
    list.clear();
    for value in values {
        list.push(value.clone())
            .unwrap_or_else(|error| panic!("Could not add model option: {error}"));
    }
}
