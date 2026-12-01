use crate::row::{ModelControls, address, edit};
use agentelier_ui_runtime::{ModelDirectory, ModelEdit};
use bevy::{
    input_focus::{InputFocus, tab_navigation::TabIndex},
    prelude::*,
    text::FontWeight,
    ui::{Checked, InteractionDisabled},
};
use bevy_widgetry::{
    text::WidgetryText,
    theme::WidgetryButtonStateColors,
    toggle_button::{
        WidgetryToggleButton, WidgetryToggleButtonChanged, WidgetryToggleButtonColorOverrides,
        WidgetryToggleButtonStateColorOverrides,
    },
};

#[derive(Component)]
pub(super) struct Fast(Entity);

const fn grayscale(background: u8, border: u8, text: u8) -> WidgetryButtonStateColors {
    WidgetryButtonStateColors {
        background: Color::srgb_u8(background, background, background),
        border: Color::srgb_u8(border, border, border),
        foreground: Color::srgb_u8(text, text, text),
    }
}

pub(super) const OFF: WidgetryButtonStateColors = grayscale(0x26, 0x77, 0xd6);
pub(super) const ON: WidgetryButtonStateColors = grayscale(0xe1, 0xe1, 0x1b);

pub(super) fn field(row: Entity, scope: &'static str) -> impl Scene {
    let state = |colors: WidgetryButtonStateColors| WidgetryToggleButtonStateColorOverrides {
        background: Some(colors.background),
        border: Some(colors.border),
        foreground: Some(colors.foreground),
    };
    let colors = WidgetryToggleButtonColorOverrides {
        normal: state(OFF),
        hovered: state(grayscale(0x30, 0xad, 0xea)),
        pressed: state(grayscale(0x3c, 0xad, 0xea)),
        disabled: state(grayscale(0x2b, 0x47, 0x82)),
        selected: state(ON),
        selected_hovered: state(grayscale(0xee, 0xee, 0x1b)),
        selected_pressed: state(grayscale(0xc9, 0xc9, 0x1b)),
        ..default()
    };
    bsn! {
        @WidgetryToggleButton {
            @colors: colors,
            @children: { Some(Box::new(bsn_list! { Text("Fast") WidgetryText template(|_| Ok(Pickable::IGNORE)) }) as Box<dyn SceneList>) },
        }
        @address(scope, "model.fast")
        template(move |_| Ok(Fast(row)))
        template(|_| Ok(AccessibleLabel::new("Fast")))
        template(|_| Ok(Outline::new(px(2), px(2), Color::NONE)))
        TabIndex(0) Node { width: px(66), height: px(36), padding: UiRect::ZERO, border_radius: BorderRadius::all(px(18)) }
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
    focus: Res<InputFocus>,
    mut fields: Query<(
        Entity,
        &Fast,
        &Children,
        Has<Checked>,
        Has<InteractionDisabled>,
        &mut TabIndex,
        &mut Outline,
    )>,
    mut fonts: Query<&mut TextFont>,
    mut commands: Commands,
) {
    let ModelDirectory::Ready(models) = &*directory else {
        return;
    };
    for (entity, field, children, checked, disabled, mut tab, mut outline) in &mut fields {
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
            .set_if_neq(if enabled && focus.get() == Some(entity) {
                Color::WHITE
            } else {
                Color::NONE
            });
        for child in children.iter() {
            if let Ok(mut font) = fonts.get_mut(child) {
                font.reborrow()
                    .map_unchanged(|font| &mut font.weight)
                    .set_if_neq(if selection.fast {
                        FontWeight::BOLD
                    } else {
                        FontWeight::MEDIUM
                    });
            }
        }
    }
}
