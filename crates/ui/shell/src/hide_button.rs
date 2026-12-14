use bevy::{
    picking::{cursor::EntityCursor, hover::Hovered},
    prelude::*,
    ui::Val2,
    ui_widgets::Activate,
    window::{RequestRedraw, SystemCursorIcon},
};
use bevy_widgetry::{
    button::WidgetryButtonHeadless,
    window::{WidgetryWindowAction, WidgetryWindowMaximized},
};

const FADE_SECONDS: f32 = 0.85;
const PORTRAIT_SIZE: f32 = 32.0;
const DROP: f32 = 6.0;
const GOLD: Color = Color::srgb_u8(255, 208, 127);

#[derive(Component, FromTemplate)]
pub(super) struct HideButton {
    portrait: Entity,
    tray: Entity,
    progress: f32,
}

pub(super) fn scene(image: Handle<Image>) -> impl Scene {
    bsn! {
        Name("MainHideButton") @WidgetryButtonHeadless
        HideButton { portrait: #Portrait, tray: #Tray, progress: 0.0 }
        template(|_| Ok(AccessibleLabel::new("收起到系统托盘")))
        template(|_| Ok(EntityCursor::System(SystemCursorIcon::Pointer)))
        Node {
            width: px(48), height: px(PORTRAIT_SIZE), margin: UiRect::right(px(6)),
            justify_content: JustifyContent::Center, align_items: AlignItems::Center,
        }
        on(hide)
        Children [
            #Portrait Name("HidePortrait") Pickable::IGNORE
            Node { width: px(PORTRAIT_SIZE), height: px(PORTRAIT_SIZE) }
            ImageNode { image: {image.clone()} }--
            #Tray Pickable::IGNORE
            Node {
                position_type: PositionType::Absolute, bottom: px(5), width: px(21), height: px(7),
                border: UiRect::new(px(2), px(2), px(0), px(2)), border_radius: BorderRadius::bottom(px(4)),
            }
            template(|_| Ok(BorderColor::all(Color::NONE)))
        ]
    }
}

fn hide(
    event: On<Activate>,
    parents: Query<&ChildOf>,
    windows: Query<(), With<WidgetryWindowMaximized>>,
    mut commands: Commands,
) {
    let root = parents
        .iter_ancestors(event.entity)
        .find(|&entity| windows.contains(entity))
        .unwrap_or_else(|| panic!("Missing main window for hide button {}", event.entity));
    WidgetryWindowAction::RequestClose.queue(&mut commands, root);
}

pub(super) fn fade(
    time: Res<Time>,
    mut buttons: Query<(&Hovered, &mut HideButton)>,
    mut portraits: Query<(&mut ImageNode, &mut UiTransform)>,
    mut trays: Query<&mut BorderColor>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    for (hover, mut button) in &mut buttons {
        let step = time.delta_secs() / FADE_SECONDS;
        let t = (button.progress + if hover.0 { step } else { -step }).clamp(0.0, 1.0);
        if t == button.progress {
            continue;
        }
        button.progress = t;
        let eased = t * t * (3.0 - 2.0 * t);
        let (mut image, mut transform) = portraits
            .get_mut(button.portrait)
            .unwrap_or_else(|error| panic!("Missing hide portrait: {error}"));
        image.color.set_alpha(1.0 - eased);
        transform.translation = Val2::px(0.0, DROP * eased);
        let mut tray = trays
            .get_mut(button.tray)
            .unwrap_or_else(|error| panic!("Missing tray mark: {error}"));
        *tray = BorderColor::all(GOLD.with_alpha(eased));
        redraw.write(RequestRedraw);
    }
}
