use crate::row::{ModelControls, address};
use agentelier_ui_runtime::ModelDirectory;
use bevy::{prelude::*, text::FontWeight};
use bevy_widgetry::text::WidgetryText;

#[derive(Component)]
pub(super) struct Readout(Entity);
#[derive(Component, Clone, Copy)]
pub(super) enum Value {
    Model(Entity),
    Effort(Entity),
    Fast(Entity),
}

pub(super) fn scene(row: Entity, scope: &'static str) -> impl Scene {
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
            Node { width: px(66), min_height: px(32), align_items: AlignItems::Center,
                justify_content: JustifyContent::Center, border: UiRect::all(px(1)), border_radius: BorderRadius::all(px(18)) }
            template(|_| Ok(BorderColor::all(Color::srgb_u8(119,119,119)))) BackgroundColor
            Children [ Text("Fast") ]
        ]
    }
}

pub(super) fn sync(
    directory: Res<ModelDirectory>,
    rows: Query<&ModelControls>,
    mut roots: Query<(&Readout, &mut Node)>,
    values: Query<(Entity, &Value, Option<&Children>)>,
    mut texts: Query<&mut Text>,
    mut colors: Query<&mut BackgroundColor>,
    mut labels: Query<(&mut TextColor, &mut TextFont)>,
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
    for (entity, kind, children) in &values {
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
                let light = Color::srgb_u8(225, 225, 225);
                let mut bg = colors
                    .get_mut(entity)
                    .unwrap_or_else(|e| panic!("Missing Fast readout surface: {e}"));
                bg.set_if_neq(BackgroundColor(if selected.fast {
                    light
                } else {
                    Color::NONE
                }));
                for child in children.into_iter().flat_map(|children| children.iter()) {
                    if let Ok((mut color, font)) = labels.get_mut(child) {
                        color.set_if_neq(TextColor(if selected.fast {
                            Color::srgb_u8(27, 27, 27)
                        } else {
                            light
                        }));
                        font.map_unchanged(|font| &mut font.weight)
                            .set_if_neq(if selected.fast {
                                FontWeight::BOLD
                            } else {
                                FontWeight::MEDIUM
                            });
                    }
                }
            }
        }
    }
}
