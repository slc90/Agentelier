use crate::{
    fast,
    row::{ModelControls, address},
};
use agentelier_ui_agent_host::ModelDirectory;
use bevy::{prelude::*, scene::SceneScope};
use bevy_widgetry::text::WidgetryText;

#[derive(Component)]
pub(super) struct Readout(Entity);
#[derive(Component, Clone, Copy)]
pub(super) enum Value {
    Model(Entity),
    Effort(Entity),
    Fast(Entity),
}

pub(super) fn scene(row: Entity, scope: &'static str, icons: &fast::Icons) -> impl Scene + use<> {
    let icon = fast::icon(row, icons);
    bsn! {
        template(move |_| Ok(Readout(row)))
        Node { display: Display::None, align_items: AlignItems::Center, column_gap: px(12) }
        Children [
            @address(scope, "model.fixed_id") template(move |_| Ok(Value::Model(row)))
            Text("") WidgetryText--
            @address(scope, "model.fixed_effort") template(move |_| Ok(Value::Effort(row)))
            Text("") WidgetryText--
            @address(scope, "model.fixed_fast") template(move |_| Ok(Value::Fast(row)))
            template(|_| Ok(AccessibleLabel::new("Fast")))
            Node Pickable::IGNORE
            Children [ {SceneScope(icon)} ]
        ]
    }
}

pub(super) fn sync(
    directory: Res<ModelDirectory>,
    rows: Query<&ModelControls>,
    mut roots: Query<(&Readout, &mut Node)>,
    values: Query<(Entity, &Value)>,
    mut texts: Query<&mut Text>,
    accessible: Query<&AccessibleLabel>,
    mut commands: Commands,
) {
    for (owner, mut node) in &mut roots {
        let visible = matches!(*directory, ModelDirectory::Ready(_))
            && rows
                .get(owner.0)
                .is_ok_and(|row| row.read_only && row.selection.is_some());
        node.reborrow()
            .map_unchanged(|node| &mut node.display)
            .set_if_neq(if visible {
                Display::Flex
            } else {
                Display::None
            });
    }
    for (entity, kind) in &values {
        let owner = match *kind {
            Value::Model(row) | Value::Effort(row) | Value::Fast(row) => row,
        };
        let Some(selected) = rows
            .get(owner)
            .ok()
            .filter(|row| row.read_only)
            .and_then(|row| row.selection.as_ref())
        else {
            continue;
        };
        match kind {
            Value::Model(_) | Value::Effort(_) => {
                let value = if matches!(kind, Value::Model(_)) {
                    &selected.model
                } else {
                    &selected.effort
                };
                if let Ok(mut text) = texts.get_mut(entity)
                    && &text.0 != value
                {
                    text.0.clone_from(value);
                }
            }
            Value::Fast(_) => {
                if let Ok(label) = accessible.get(entity) {
                    let name = if selected.fast {
                        "Fast 已开启"
                    } else {
                        "Fast 已关闭"
                    };
                    if label.0 != name {
                        commands.entity(entity).insert(AccessibleLabel::new(name));
                    }
                }
            }
        }
    }
}
