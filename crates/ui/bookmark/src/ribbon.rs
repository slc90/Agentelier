use bevy::{
    input_focus::tab_navigation::TabIndex,
    picking::{cursor::EntityCursor, hover::Hovered},
    prelude::*,
    ui::Val2,
    ui_widgets::Activate,
    window::{RequestRedraw, SystemCursorIcon},
};
use bevy_widgetry::{
    button::WidgetryButtonHeadless,
    icon::{WidgetryIcon, WidgetryIconColorOverrides, WidgetryIconStateColorOverrides},
};

const INK: Color = Color::srgb_u8(72, 70, 101);
const DROP: f32 = 4.;
const HOVER_SECONDS: f32 = 0.14;

pub struct BookmarkPlugin;

impl Plugin for BookmarkPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, animate);
    }
}

#[derive(SceneComponent, Clone, Default)]
pub struct Bookmark {
    expanded: bool,
}

#[derive(Component, FromTemplate)]
struct Ribbon {
    tab: Entity,
    arrow: Entity,
    hover: f32,
}

impl Bookmark {
    pub fn expand(&mut self) {
        self.expanded = true;
    }

    pub fn expanded(&self) -> bool {
        self.expanded
    }

    fn scene() -> impl Scene {
        bsn! {
            Name("MintBookmark") @WidgetryButtonHeadless TabIndex(0)
            template(|_| Ok(EntityCursor::System(SystemCursorIcon::Pointer)))
            Ribbon { tab: #Tab, arrow: #Arrow, hover: 0. }
            Node { width: px(38), height: px(42), flex_shrink: 0., justify_content: JustifyContent::Center }
            on(toggle)
            Children [
                #Tab Pickable::IGNORE Node { width: px(26), height: px(36), justify_content: JustifyContent::Center }
                Children [
                    @WidgetryIcon {
                        @path: {agentelier_ui_assets::bookmark()},
                        @max_size: {Some(UVec2::new(26, 36))},
                        @colors: {WidgetryIconColorOverrides {
                            normal: WidgetryIconStateColorOverrides {foreground: Some(Color::WHITE)},
                            ..default()
                        }},
                    } Pickable::IGNORE--
                    #Arrow Pickable::IGNORE
                    Node { position_type: PositionType::Absolute, top: px(10), width: px(10), height: px(10),
                        border: UiRect::new(px(0),px(2.4),px(0),px(2.4)), border_radius: BorderRadius::all(px(1)) }
                    BorderColor::all(INK) UiTransform { rotation: Rot2::degrees(45.) }
                ]
            ]
        }
    }
}

fn toggle(event: On<Activate>, mut bookmarks: Query<&mut Bookmark>) {
    let mut bookmark = bookmarks
        .get_mut(event.entity)
        .unwrap_or_else(|error| panic!("Missing activated bookmark: {error}"));
    bookmark.expanded = !bookmark.expanded;
}

fn animate(
    time: Res<Time>,
    mut buttons: Query<(Ref<Bookmark>, &Hovered, &mut Ribbon)>,
    mut transforms: Query<&mut UiTransform>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    for (bookmark, hovered, mut ribbon) in &mut buttons {
        if bookmark.is_changed() {
            let mut arrow = transforms
                .get_mut(ribbon.arrow)
                .unwrap_or_else(|error| panic!("Missing bookmark arrow: {error}"));
            arrow.rotation = Rot2::degrees(if bookmark.expanded { 225. } else { 45. });
            arrow.translation = Val2::px(0., if bookmark.expanded { 3. } else { 0. });
        }
        let step = time.delta_secs() / HOVER_SECONDS;
        let t = (ribbon.hover + if hovered.0 { step } else { -step }).clamp(0., 1.);
        if t != ribbon.hover {
            ribbon.hover = t;
            transforms
                .get_mut(ribbon.tab)
                .unwrap_or_else(|error| panic!("Missing bookmark tab: {error}"))
                .translation = Val2::px(0., DROP * t * t * (3. - 2. * t));
            redraw.write(RequestRedraw);
        }
    }
}
