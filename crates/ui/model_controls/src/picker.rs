use crate::row::{ModelControls, address, edit};
use agentelier_ui_agent_host::{ModelDirectory, ModelEdit};
use bevy::{input_focus::tab_navigation::TabIndex, prelude::*, ui_widgets::ValueChange};
use bevy_widgetry::{
    combo_box::{WidgetryComboBox, WidgetryComboBoxHeadless, WidgetryComboBoxParts},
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
                    Kind::SubagentModel => "subagent.model",
                    Kind::SubagentEffort => "subagent.effort",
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
    SubagentModel,
    SubagentEffort,
}

impl Kind {
    fn is_subagent(self) -> bool {
        matches!(self, Self::SubagentModel | Self::SubagentEffort)
    }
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
        Kind::SubagentModel => ("SubAgent 模型", "subagent.model.selector", 170.0),
        Kind::SubagentEffort => ("SubAgent 推理强度", "subagent.effort.selector", 96.0),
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
            Kind::SubagentModel => ModelEdit::SubagentModel(value),
            Kind::SubagentEffort => ModelEdit::SubagentEffort(value),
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
    mut tabs: Query<&mut TabIndex>,
    mut commands: Commands,
) {
    let ModelDirectory::Ready(models) = &*directory else {
        return;
    };
    for (entity, field, parts) in &fields {
        let row = rows.get(field.row).ok();
        let selection = row
            .filter(|row| !row.read_only || field.kind.is_subagent())
            .and_then(|row| row.selection.as_ref());
        let child = if field.kind.is_subagent() {
            let child = selection.and_then(|selection| selection.subagent_selection(models));
            if let Ok(mut tab) = tabs.get_mut(parts.trigger) {
                let target = if child.is_some() { 0 } else { -1 };
                if tab.0 != target {
                    tab.0 = target;
                    if child.is_none() {
                        WidgetryComboBoxHeadless::<String>::close(&mut commands, entity);
                    }
                }
            }
            if child.is_none() {
                continue;
            }
            child
        } else {
            None
        };
        let Some(selection) = selection else { continue };
        let mut list = lists
            .get_mut(field.source)
            .unwrap_or_else(|error| panic!("Model options missing: {error}"));
        let selected = match field.kind {
            Kind::Model => {
                fill(&mut list, models.iter().map(|model| model.id.as_str()));
                selection.model.as_str()
            }
            Kind::Effort => {
                let model = models
                    .iter()
                    .find(|model| model.id == selection.model)
                    .unwrap_or_else(|| panic!("Editable model {} is missing", selection.model));
                fill(&mut list, model.efforts.iter().map(String::as_str));
                if let Some(channel) = row.and_then(|row| row.channel) {
                    for (index, effort) in model.efforts.iter().enumerate() {
                        let disabled = !channel.supports_effort(effort);
                        if list.is_disabled(index) != Some(disabled) {
                            assert!(
                                list.set_disabled(index, disabled),
                                "Missing effort option {effort}"
                            );
                        }
                    }
                }
                selection.effort.as_str()
            }
            Kind::SubagentModel => {
                let child = child
                    .as_ref()
                    .unwrap_or_else(|| panic!("Subagent model picker requires a selection"));
                let ids = models
                    .iter()
                    .filter(|model| model.subagent_efforts().next().is_some())
                    .map(|model| model.id.as_str());
                let saved =
                    (!ids.clone().any(|id| id == child.model)).then_some(child.model.as_str());
                fill(&mut list, ids.chain(saved));
                &child.model
            }
            Kind::SubagentEffort => {
                let child = child
                    .as_ref()
                    .unwrap_or_else(|| panic!("Subagent effort picker requires a selection"));
                let efforts = models
                    .iter()
                    .find(|model| model.id == child.model)
                    .into_iter()
                    .flat_map(|model| model.subagent_efforts());
                let saved = (!efforts.clone().any(|effort| effort == child.effort))
                    .then_some(child.effort.as_str());
                fill(&mut list, efforts.chain(saved));
                &child.effort
            }
        };
        let id = (0..list.len())
            .find(|&index| list.get(index).map(String::as_str) == Some(selected))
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
    values: impl Iterator<Item = &'a str> + Clone,
) {
    if (0..list.len())
        .filter_map(|index| list.get(index).map(String::as_str))
        .eq(values.clone())
    {
        return;
    }
    list.clear();
    for value in values {
        list.push(value.to_owned())
            .unwrap_or_else(|error| panic!("Could not add model option: {error}"));
    }
}
