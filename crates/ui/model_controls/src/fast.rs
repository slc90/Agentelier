use crate::row::{ModelControls, address, edit};
use agentelier_ui_agent_host::{ModelDirectory, ModelEdit};
use agentelier_ui_theme::{FOCUS, HOVER, PRESSED};
use bevy::{
    asset::AssetPath,
    input_focus::{IsFocused, IsFocusedHelper, tab_navigation::TabIndex},
    prelude::*,
    scene::SceneScope,
    ui::{Checked, InteractionDisabled},
};
use bevy_widgetry::{
    icon::{WidgetryIcon, WidgetryIconColorOverrides, WidgetryIconStateColorOverrides},
    toggle_button::{
        WidgetryToggleButton, WidgetryToggleButtonChanged, WidgetryToggleButtonColorOverrides,
        WidgetryToggleButtonStateColorOverrides,
    },
};

#[derive(Component)]
pub(super) struct Fast(Entity);

#[derive(Resource, Clone)]
pub(super) struct Icons {
    pub off: AssetPath<'static>,
    pub on: AssetPath<'static>,
}

#[derive(Component)]
pub(super) struct Bolt {
    row: Entity,
    filled: bool,
}

const CONTROL_SIZE: f32 = 36.0;
const BOLT_SIZE: u32 = 22;

pub(super) fn icon(row: Entity, icons: &Icons) -> impl Scene + use<> {
    let off = icons.off.clone();
    let on = icons.on.clone();
    bsn! {
        Node { width: px(BOLT_SIZE as f32), height: px(BOLT_SIZE as f32), flex_shrink: 0.0 }
        Pickable::IGNORE
        Children [ @bolt(row, false, off)--@bolt(row, true, on) ]
    }
}

fn bolt(row: Entity, filled: bool, path: AssetPath<'static>) -> impl Scene {
    let colors = WidgetryIconColorOverrides {
        normal: WidgetryIconStateColorOverrides {
            foreground: Some(Color::WHITE),
        },
        disabled: WidgetryIconStateColorOverrides {
            foreground: Some(Color::srgb_u8(0xa4, 0x9a, 0xb8)),
        },
    };
    bsn! {
        @WidgetryIcon { @path: path, @max_size: {Some(UVec2::splat(BOLT_SIZE))}, @colors: colors }
        template(move |_| Ok(Bolt { row, filled }))
        template(move |_| Ok(if filled { Visibility::Hidden } else { Visibility::Inherited }))
        Node { position_type: PositionType::Absolute, top: px(0), left: px(0), width: percent(100), height: percent(100) }
        Pickable::IGNORE
    }
}

pub(super) fn field(row: Entity, scope: &'static str, icons: &Icons) -> impl Scene + use<> {
    let icon = icon(row, icons);
    let state = |background| WidgetryToggleButtonStateColorOverrides {
        background: Some(background),
        border: Some(Color::NONE),
        ..default()
    };
    let hover = HOVER;
    let press = PRESSED;
    let colors = WidgetryToggleButtonColorOverrides {
        normal: state(Color::NONE),
        hovered: state(hover),
        pressed: state(press),
        disabled: state(Color::NONE),
        selected: state(Color::NONE),
        selected_hovered: state(hover),
        selected_pressed: state(press),
        selected_disabled: state(Color::NONE),
    };
    bsn! {
        @WidgetryToggleButton {
            @colors: colors,
            @children: { Some(Box::new(bsn_list! { {SceneScope(icon)} }) as Box<dyn SceneList>) },
        }
        @address(scope, "model.fast")
        template(move |_| Ok(Fast(row)))
        template(|_| Ok(AccessibleLabel::new("Fast")))
        template(|_| Ok(Outline::new(px(2), px(2), Color::NONE)))
        TabIndex(0) Node { width: px(CONTROL_SIZE), height: px(CONTROL_SIZE), padding: UiRect::ZERO, border_radius: BorderRadius::all(px(CONTROL_SIZE * 0.5)) }
        on(toggle)
    }
}

fn toggle(
    event: On<WidgetryToggleButtonChanged>,
    fields: Query<&Fast>,
    rows: Query<&ModelControls>,
    directory: Res<ModelDirectory>,
    mut commands: Commands,
) {
    let field = fields
        .get(event.entity)
        .unwrap_or_else(|error| panic!("Fast field missing: {error}"));
    let row = rows
        .get(field.0)
        .unwrap_or_else(|error| panic!("Fast model row missing: {error}"));
    edit(
        field.0,
        row,
        &directory,
        ModelEdit::Fast(event.selected),
        &mut commands,
    );
}

pub(super) fn sync(
    directory: Res<ModelDirectory>,
    rows: Query<&ModelControls>,
    focus: IsFocusedHelper,
    mut fields: Query<(
        Entity,
        &Fast,
        Has<Checked>,
        Has<InteractionDisabled>,
        &mut TabIndex,
        &mut Outline,
    )>,
    mut commands: Commands,
) {
    let ModelDirectory::Ready(models) = &*directory else {
        return;
    };
    for (entity, field, checked, disabled, mut tab, mut outline) in &mut fields {
        let Some(selection) = rows
            .get(field.0)
            .ok()
            .filter(|row| !row.read_only)
            .and_then(|row| row.selection.as_ref())
        else {
            continue;
        };
        let enabled = models
            .iter()
            .any(|model| model.id == selection.model && model.fast);
        if disabled == enabled {
            if enabled {
                commands.entity(entity).remove::<InteractionDisabled>();
            } else {
                commands.entity(entity).insert(InteractionDisabled);
            }
        }
        if checked != selection.fast {
            if selection.fast {
                commands.entity(entity).insert(Checked);
            } else {
                commands.entity(entity).remove::<Checked>();
            }
        }
        tab.reborrow()
            .map_unchanged(|tab| &mut tab.0)
            .set_if_neq(if enabled { 0 } else { -1 });
        outline
            .reborrow()
            .map_unchanged(|outline| &mut outline.color)
            .set_if_neq(if enabled && focus.is_focus_visible(entity) {
                FOCUS
            } else {
                Color::NONE
            });
    }
}

pub(super) fn sync_icons(rows: Query<&ModelControls>, mut bolts: Query<(&Bolt, &mut Visibility)>) {
    for (bolt, mut visibility) in &mut bolts {
        let fast = rows.get(bolt.row).is_ok_and(|row| {
            row.selection
                .as_ref()
                .is_some_and(|selection| selection.fast)
        });
        visibility.set_if_neq(if fast == bolt.filled {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
}
