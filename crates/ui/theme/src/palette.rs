use bevy::prelude::*;
use bevy_widgetry::{
    button::{WidgetryButton, WidgetryButtonColorOverrides, WidgetryButtonStateColorOverrides},
    text::{WidgetryTextColorOverrides, WidgetryTextStateColorOverrides},
    theme::{
        WIDGETRY_DARK_THEME, WidgetryButtonColors, WidgetryButtonStateColors,
        WidgetryCheckBoxColors, WidgetryCheckBoxInteractionColors, WidgetryCheckBoxStateColors,
        WidgetryComboBoxColors, WidgetryComboBoxFieldColors, WidgetryComboBoxFieldStateColors,
        WidgetryComboBoxPopupColors, WidgetryComboBoxPopupStateColors,
        WidgetryFileDialogBodyColors, WidgetryFileDialogBodyStateColors, WidgetryFileDialogColors,
        WidgetryFileDialogEntryColors, WidgetryFileDialogEntryStateColors,
        WidgetryFileDialogStatusColors, WidgetryFileDialogStatusStateColors, WidgetryIconColors,
        WidgetryIconStateColors, WidgetryListViewColors, WidgetryListViewContainerColors,
        WidgetryListViewContainerStateColors, WidgetryListViewItemColors,
        WidgetryListViewItemStateColors, WidgetryMessageBoxBodyColors,
        WidgetryMessageBoxBodyStateColors, WidgetryMessageBoxColors, WidgetryScrollAreaColors,
        WidgetryScrollThumbColors, WidgetryScrollThumbStateColors, WidgetryTextColors,
        WidgetryTextFieldColors, WidgetryTextFieldInteractionColors, WidgetryTextFieldStateColors,
        WidgetryTextStateColors, WidgetryTheme, WidgetryThemePlugin, WidgetryWindowButtonColors,
        WidgetryWindowButtonStateColors, WidgetryWindowColors, WidgetryWindowStateColors,
        WidgetryWindowSurfaceColors,
    },
    window::{
        WidgetryWindowColorOverrides, WidgetryWindowStateColorOverrides,
        WidgetryWindowSurfaceColorOverrides,
    },
};

const TITLE_BAR_LEFT: Color = Color::srgba_u8(0x18, 0x18, 0x18, 0xB3);
const TITLE_BAR_RIGHT: Color = Color::srgba_u8(0x46, 0x46, 0x46, 0x00);
const TITLE_BAR_DIVIDER_FADE_START: f32 = 25.0;
const TITLE_BAR_FADE_END: f32 = 50.0;
pub const SIDEBAR: Color = gray(0x20);
pub const WORKSPACE: Color = gray(0x29);
pub const DIVIDER: Color = gray(0x41);
const DIALOG: Color = gray(0x26);
const CONTROL: Color = gray(0x22);
const CONTROL_BORDER: Color = gray(0x77);
const TEXT: Color = gray(0xEA);
const MUTED: Color = gray(0xAD);
const HOVER: Color = gray(0x30);
const SELECTED: Color = gray(0x3C);
pub const FOCUS: Color = gray(0xBD);
const DISABLED: Color = gray(0x2B);
const DISABLED_TEXT: Color = gray(0x82);
const PRIMARY: Color = gray(0xE1);
const PRIMARY_HOVER: Color = gray(0xEE);
const PRIMARY_PRESSED: Color = gray(0xC9);
const PRIMARY_TEXT: Color = gray(0x1B);
const DANGER: Color = Color::srgb_u8(0x93, 0x42, 0x4A);
const DANGER_HOVER: Color = Color::srgb_u8(0xA0, 0x47, 0x50);
const DANGER_PRESSED: Color = Color::srgb_u8(0x77, 0x35, 0x3C);
const DANGER_TEXT: Color = gray(0xFA);
const DANGER_ACCENT_TEXT: Color = Color::srgb_u8(0xFF, 0x87, 0x91);

pub fn danger_text_colors() -> WidgetryTextColorOverrides {
    let state = WidgetryTextStateColorOverrides {
        foreground: Some(DANGER_ACCENT_TEXT),
    };
    WidgetryTextColorOverrides {
        normal: state.clone(),
        disabled: state,
    }
}

pub fn destructive_button_colors() -> WidgetryButtonColorOverrides {
    button_color_overrides(secondary_button_colors(
        DANGER_ACCENT_TEXT,
        DANGER_ACCENT_TEXT,
    ))
}

const fn gray(value: u8) -> Color {
    Color::srgb_u8(value, value, value)
}

pub struct ThemePlugin;

impl Plugin for ThemePlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(WidgetryThemePlugin);
        WidgetryTheme::set_in_world(app.world_mut(), app_theme())
            .unwrap_or_else(|error| panic!("Invalid application theme: {error}"));
    }
}

pub fn main_window_colors() -> WidgetryWindowColorOverrides {
    let title_bar = WidgetryWindowStateColorOverrides {
        background: Some(Color::NONE),
        border: Some(Color::NONE),
        ..default()
    };
    WidgetryWindowColorOverrides {
        frame: WidgetryWindowSurfaceColorOverrides {
            normal: WidgetryWindowStateColorOverrides {
                background: Some(WORKSPACE),
                ..default()
            },
            ..default()
        },
        title_bar: WidgetryWindowSurfaceColorOverrides {
            normal: title_bar.clone(),
            disabled: title_bar,
        },
        ..default()
    }
}

pub fn main_window_title_bar_gradients() -> (BackgroundGradient, BorderGradient) {
    let background = BackgroundGradient::from(LinearGradient::to_right(vec![
        ColorStop::auto(TITLE_BAR_LEFT),
        ColorStop::percent(TITLE_BAR_RIGHT, TITLE_BAR_FADE_END),
        ColorStop::auto(TITLE_BAR_RIGHT),
    ]));
    let transparent_divider = DIVIDER.with_alpha(0.0);
    let border = BorderGradient::from(LinearGradient::to_right(vec![
        ColorStop::auto(DIVIDER),
        ColorStop::percent(DIVIDER, TITLE_BAR_DIVIDER_FADE_START),
        ColorStop::percent(transparent_divider, TITLE_BAR_FADE_END),
        ColorStop::auto(transparent_divider),
    ]));
    (background, border)
}

fn app_theme() -> WidgetryTheme {
    let window = window_colors();
    let primary = filled_button(PRIMARY, PRIMARY_HOVER, PRIMARY_PRESSED, PRIMARY_TEXT);
    let secondary = secondary_button_colors(TEXT, DISABLED_TEXT);
    let list_view = list_colors();
    let text_field = text_field_colors();
    let combo_box = combo_box_colors(list_view);
    let check_box = check_box_colors();
    let mut scroll_axis = WIDGETRY_DARK_THEME.scroll_area.vertical;
    let thumb = |background| WidgetryScrollThumbStateColors { background };
    scroll_axis.thumb = WidgetryScrollThumbColors {
        normal: thumb(DIVIDER),
        hovered: thumb(CONTROL_BORDER),
        dragged: thumb(MUTED),
        disabled: thumb(DISABLED),
    };
    let scroll_area = WidgetryScrollAreaColors {
        horizontal: scroll_axis,
        vertical: scroll_axis,
    };
    let message_box = WidgetryMessageBoxColors {
        window,
        body: WidgetryMessageBoxBodyColors {
            normal: WidgetryMessageBoxBodyStateColors {
                background: DIALOG,
                foreground: TEXT,
            },
            disabled: WidgetryMessageBoxBodyStateColors {
                background: DIALOG,
                foreground: DISABLED_TEXT,
            },
        },
        action_button: primary,
    };
    let file_dialog = WidgetryFileDialogColors {
        window,
        body: WidgetryFileDialogBodyColors {
            normal: WidgetryFileDialogBodyStateColors {
                background: DIALOG,
                foreground: TEXT,
            },
            disabled: WidgetryFileDialogBodyStateColors {
                background: DIALOG,
                foreground: DISABLED_TEXT,
            },
        },
        entry: file_entries(),
        status: WidgetryFileDialogStatusColors {
            normal: WidgetryFileDialogStatusStateColors { foreground: MUTED },
            disabled: WidgetryFileDialogStatusStateColors {
                foreground: DISABLED_TEXT,
            },
        },
        sidebar_button: secondary,
        toolbar_button: secondary,
        accept_button: primary,
        cancel_button: secondary,
        folder_create_button: primary,
        folder_cancel_button: secondary,
        overwrite_accept_button: filled_button(DANGER, DANGER_HOVER, DANGER_PRESSED, DANGER_TEXT),
        overwrite_cancel_button: secondary,
        path_field: text_field,
        search_field: text_field,
        filename_field: text_field,
        folder_name_field: text_field,
        filter: combo_box,
        sort: combo_box,
        hidden_option: check_box,
        system_option: check_box,
        sidebar_scroll: scroll_area,
        entries_scroll: scroll_area,
        confirmation: message_box,
    };
    WidgetryTheme {
        window,
        text: WidgetryTextColors {
            normal: WidgetryTextStateColors { foreground: TEXT },
            disabled: WidgetryTextStateColors {
                foreground: DISABLED_TEXT,
            },
        },
        icon: WidgetryIconColors {
            normal: WidgetryIconStateColors { foreground: TEXT },
            disabled: WidgetryIconStateColors {
                foreground: DISABLED_TEXT,
            },
        },
        button: primary,
        check_box,
        text_field,
        list_view,
        combo_box,
        scroll_area,
        message_box,
        file_dialog,
        ..WIDGETRY_DARK_THEME
    }
}

fn window_colors() -> WidgetryWindowColors {
    let surface = |background| WidgetryWindowSurfaceColors {
        normal: WidgetryWindowStateColors {
            background,
            border: DIVIDER,
            foreground: TEXT,
        },
        disabled: WidgetryWindowStateColors {
            background,
            border: DIVIDER,
            foreground: DISABLED_TEXT,
        },
    };
    let control = |background, foreground| WidgetryWindowButtonStateColors {
        background,
        foreground,
    };
    let neutral = WidgetryWindowButtonColors {
        normal: control(Color::NONE, TEXT),
        hovered: control(HOVER, TEXT),
        pressed: control(SELECTED, TEXT),
        disabled: control(Color::NONE, DISABLED_TEXT),
    };
    WidgetryWindowColors {
        frame: surface(DIALOG),
        title_bar: surface(SIDEBAR),
        minimize: neutral,
        maximize: neutral,
        close: WidgetryWindowButtonColors {
            hovered: control(DANGER_HOVER, DANGER_TEXT),
            pressed: control(DANGER_PRESSED, DANGER_TEXT),
            ..neutral
        },
        image_tint: Color::WHITE,
    }
}

fn button_state(background: Color, border: Color, foreground: Color) -> WidgetryButtonStateColors {
    WidgetryButtonStateColors {
        background,
        border,
        foreground,
    }
}

fn secondary_button_colors(foreground: Color, disabled_foreground: Color) -> WidgetryButtonColors {
    WidgetryButtonColors {
        normal: button_state(CONTROL, CONTROL_BORDER, foreground),
        hovered: button_state(HOVER, CONTROL_BORDER, foreground),
        pressed: button_state(SELECTED, CONTROL_BORDER, foreground),
        disabled: button_state(DISABLED, DIVIDER, disabled_foreground),
    }
}

fn button_color_overrides(colors: WidgetryButtonColors) -> WidgetryButtonColorOverrides {
    let state = |colors: WidgetryButtonStateColors| WidgetryButtonStateColorOverrides {
        background: Some(colors.background),
        border: Some(colors.border),
        foreground: Some(colors.foreground),
    };
    WidgetryButtonColorOverrides {
        normal: state(colors.normal),
        hovered: state(colors.hovered),
        pressed: state(colors.pressed),
        disabled: state(colors.disabled),
    }
}

pub fn secondary_button(children: impl SceneList + 'static) -> impl Scene {
    bsn! {
        @WidgetryButton {
            @colors: {secondary_button_color_overrides()},
            @children: {Some(Box::new(children) as Box<dyn SceneList>)},
        }
    }
}

pub fn secondary_button_color_overrides() -> WidgetryButtonColorOverrides {
    button_color_overrides(secondary_button_colors(TEXT, DISABLED_TEXT))
}

fn filled_button(
    normal: Color,
    hovered: Color,
    pressed: Color,
    foreground: Color,
) -> WidgetryButtonColors {
    WidgetryButtonColors {
        normal: button_state(normal, normal, foreground),
        hovered: button_state(hovered, hovered, foreground),
        pressed: button_state(pressed, pressed, foreground),
        disabled: button_state(DISABLED, DIVIDER, DISABLED_TEXT),
    }
}

fn text_field_colors() -> WidgetryTextFieldColors {
    let state = |background, border, foreground| WidgetryTextFieldStateColors {
        background,
        border,
        foreground,
        caret: foreground,
        selection_background: SELECTED,
        unfocused_selection_background: HOVER,
        selection_foreground: foreground,
    };
    let interaction = WidgetryTextFieldInteractionColors {
        normal: state(CONTROL, CONTROL_BORDER, TEXT),
        hovered: state(HOVER, CONTROL_BORDER, TEXT),
        focused: state(CONTROL, FOCUS, TEXT),
        disabled: state(DISABLED, DIVIDER, DISABLED_TEXT),
    };
    WidgetryTextFieldColors {
        editable: interaction,
        read_only: interaction,
        ..WIDGETRY_DARK_THEME.text_field
    }
}

fn list_colors() -> WidgetryListViewColors {
    let container = |border, foreground| WidgetryListViewContainerStateColors {
        background: DIALOG,
        border,
        foreground,
    };
    let item = |background, foreground| WidgetryListViewItemStateColors {
        background,
        border: Color::NONE,
        foreground,
    };
    WidgetryListViewColors {
        container: WidgetryListViewContainerColors {
            normal: container(DIVIDER, TEXT),
            focused: container(FOCUS, TEXT),
            disabled: container(DIVIDER, DISABLED_TEXT),
        },
        item: WidgetryListViewItemColors {
            normal: item(Color::NONE, TEXT),
            hovered: item(HOVER, TEXT),
            pressed: item(SELECTED, TEXT),
            selected: item(SELECTED, TEXT),
            disabled: item(DISABLED, DISABLED_TEXT),
            active_border: FOCUS,
            disabled_active_border: Color::NONE,
        },
    }
}

fn combo_box_colors(list: WidgetryListViewColors) -> WidgetryComboBoxColors {
    let field =
        |background, border, foreground, indicator_foreground| WidgetryComboBoxFieldStateColors {
            background,
            border,
            foreground,
            indicator_foreground,
        };
    let popup = |foreground| WidgetryComboBoxPopupStateColors {
        background: DIALOG,
        border: DIVIDER,
        foreground,
    };
    WidgetryComboBoxColors {
        field: WidgetryComboBoxFieldColors {
            normal: field(CONTROL, CONTROL_BORDER, TEXT, MUTED),
            hovered: field(HOVER, CONTROL_BORDER, TEXT, MUTED),
            pressed: field(SELECTED, CONTROL_BORDER, TEXT, TEXT),
            open: field(CONTROL, FOCUS, TEXT, TEXT),
            disabled: field(DISABLED, DIVIDER, DISABLED_TEXT, DISABLED_TEXT),
        },
        popup: WidgetryComboBoxPopupColors {
            normal: popup(TEXT),
            disabled: popup(DISABLED_TEXT),
        },
        list,
    }
}

fn check_box_colors() -> WidgetryCheckBoxColors {
    let state = |background, border, foreground, mark| WidgetryCheckBoxStateColors {
        background,
        border,
        foreground,
        mark,
    };
    let checked = WidgetryCheckBoxInteractionColors {
        normal: state(PRIMARY, PRIMARY, TEXT, PRIMARY_TEXT),
        hovered: state(PRIMARY_HOVER, PRIMARY_HOVER, TEXT, PRIMARY_TEXT),
        pressed: state(PRIMARY_PRESSED, PRIMARY_PRESSED, TEXT, PRIMARY_TEXT),
        disabled: state(DISABLED, DIVIDER, DISABLED_TEXT, DISABLED_TEXT),
    };
    WidgetryCheckBoxColors {
        unchecked: WidgetryCheckBoxInteractionColors {
            normal: state(CONTROL, CONTROL_BORDER, TEXT, Color::NONE),
            hovered: state(HOVER, CONTROL_BORDER, TEXT, Color::NONE),
            pressed: state(SELECTED, CONTROL_BORDER, TEXT, Color::NONE),
            disabled: state(DISABLED, DIVIDER, DISABLED_TEXT, Color::NONE),
        },
        checked,
        indeterminate: checked,
    }
}

fn file_entries() -> WidgetryFileDialogEntryColors {
    let state = |background, foreground| WidgetryFileDialogEntryStateColors {
        background,
        border: Color::NONE,
        foreground,
    };
    WidgetryFileDialogEntryColors {
        normal: state(Color::NONE, TEXT),
        selected: state(SELECTED, TEXT),
        disabled: state(Color::NONE, DISABLED_TEXT),
        active_border: FOCUS,
        disabled_active_border: Color::NONE,
    }
}
