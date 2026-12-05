use super::{AvatarUi, Control, Feedback, cancel_edit, save};
use agentelier_ui_runtime::window::modal;
use bevy::{
    camera::NormalizedRenderTarget,
    picking::{events::PointerDrag, pointer::PointerButton},
    prelude::*,
    ui::{UiSystems, VisualBox, widget::NodeImageMode},
    ui_widgets::{Activate, ValueChange},
};
use bevy_widgetry::{
    slider::{WidgetrySlider, WidgetrySliderPlugin},
    text::WidgetryText,
};

const CANVAS_EXTENT: f32 = 300.0;
const PREVIEW_SIZE: f32 = 88.0;
const CIRCLE_RADIUS: f32 = 50.0;
const SELECTION_OUTLINE: f32 = 2.0;

#[derive(Clone, Copy)]
pub(super) struct Crop {
    pub center: Vec2,
    pub zoom: f32,
}

impl Default for Crop {
    fn default() -> Self {
        Self {
            center: Vec2::splat(0.5),
            zoom: Self::MIN_ZOOM,
        }
    }
}

impl Crop {
    const MIN_ZOOM: f32 = 1.0;
    const MAX_ZOOM: f32 = 5.0;

    pub fn restored(center: [f32; 2], zoom: f32, pixels: UVec2) -> Self {
        let center = Vec2::from_array(center);
        if !center.is_finite() || !zoom.is_finite() {
            return Self::default();
        }
        let mut crop = Self {
            center,
            zoom: zoom.clamp(Self::MIN_ZOOM, Self::MAX_ZOOM),
        };
        crop.constrain(pixels);
        crop
    }

    pub fn area(self, pixels: UVec2) -> Rect {
        let size = pixels.as_vec2();
        let radius = Vec2::splat(size.min_element() / self.zoom / 2.0);
        let center = (self.center * size).clamp(radius, size - radius);
        Rect::from_corners(center - radius, center + radius)
    }

    fn constrain(&mut self, pixels: UVec2) {
        self.center = self.area(pixels).center() / pixels.as_vec2();
    }
}

#[derive(Clone)]
pub(super) struct Picture {
    pub handle: Handle<Image>,
    pub pixels: UVec2,
    pub texture_pixels: UVec2,
}

impl Picture {
    pub fn sample(&self, crop: Crop) -> Rect {
        let area = crop.area(self.pixels);
        let texture_scale = self.texture_pixels.as_vec2() / self.pixels.as_vec2();
        Rect::from_corners(area.min * texture_scale, area.max * texture_scale)
    }

    pub fn update_image(&self, image: &mut Mut<ImageNode>, crop: Crop) {
        let rect = Some(self.sample(crop));
        if image.image != self.handle || image.rect != rect {
            image.image = self.handle.clone();
            image.rect = rect;
        }
    }
}

#[derive(Component, Clone)]
pub(super) struct Selection {
    pub picture: Picture,
    pub crop: Crop,
    display: Vec2,
}

#[derive(Component)]
struct Preview;

pub(super) fn install(app: &mut App) {
    app.add_plugins(WidgetrySliderPlugin)
        .add_systems(PostUpdate, sync_selection.before(UiSystems::Content));
}

pub(super) fn scene(parent: Entity, picture: Picture) -> impl Scene {
    let pixels = picture.pixels.as_vec2();
    let display = pixels * (CANVAS_EXTENT / pixels.max_element());
    let crop = Crop::default();
    let area = crop.area(picture.pixels);
    let original = picture.handle.clone();
    let selection_image = crop_image(&picture, crop);
    let preview_image = selection_image.clone();
    let selection = Selection {
        picture,
        crop,
        display,
    };
    let display_scale = display / pixels;
    let min = area.min * display_scale;
    let extent = area.size() * display_scale;
    bsn! {
        Name("AvatarEditor")
        @modal(parent, "编辑头像", (520, 520), bsn_list! {
            Node {
                width: percent(100), flex_direction: FlexDirection::Column,
                row_gap: px(10), padding: UiRect::all(px(16)),
            }
            Children [
                Node { min_height: px(CANVAS_EXTENT), align_items: AlignItems::Center, column_gap: px(16) }
                Children [
                    Node {
                        width: px(CANVAS_EXTENT), height: px(CANVAS_EXTENT),
                        justify_content: JustifyContent::Center, align_items: AlignItems::Center, flex_shrink: 0.0,
                    }
                    Children [
                        Name("AvatarOriginal")
                        template(move |_| Ok(ImageNode {
                            color: Color::linear_rgb(0.42, 0.42, 0.42),
                            image_mode: NodeImageMode::Stretch,
                            ..ImageNode::new(original.clone())
                        }))
                        template(|_| Ok(Pickable::IGNORE))
                        Node { width: px(display.x), height: px(display.y), flex_shrink: 0.0 }
                        Children [
                            Name("AvatarSelection") template(move |_| Ok(selection.clone()))
                            template(move |_| Ok(selection_image.clone()))
                            template(|_| Ok(Outline::new(px(SELECTION_OUTLINE), px(0), Color::WHITE)))
                            Node {
                                position_type: PositionType::Absolute,
                                left: px(min.x), top: px(min.y), width: px(extent.x), height: px(extent.y),
                                border_radius: BorderRadius::all(percent(CIRCLE_RADIUS)),
                            }
                            on(drag)
                        ]
                    ]--
                    Node { flex_grow: 1.0, flex_direction: FlexDirection::Column, align_items: AlignItems::Center, row_gap: px(8) }
                    Children [
                        Text("预览") WidgetryText--
                        Name("AvatarPreview") template(|_| Ok(Preview))
                        template(move |_| Ok(preview_image.clone()))
                        template(|_| Ok(Pickable::IGNORE))
                        @circle(PREVIEW_SIZE)
                    ]
                ]--
                Text("缩放") WidgetryText--
                @WidgetrySlider { @min: Crop::MIN_ZOOM, @max: Crop::MAX_ZOOM, @value: {Some(Crop::MIN_ZOOM)} }
                Name("AvatarZoom") template(|_| Ok(Control::Edit))
                template(|_| Ok(AccessibleLabel::new("头像缩放")))
                Node { width: percent(100) } on(zoom)--
                @super::feedback("AvatarEditorFeedback", Feedback::Editor)--
                Node { justify_content: JustifyContent::End, column_gap: px(8) }
                Children [
                    @super::button("AvatarCancel", "取消") template(|_| Ok(Control::Edit)) on(cancel_pressed)--
                    @super::button("AvatarSave", "保存") template(|_| Ok(Control::Edit)) on(save_pressed)
                ]
            ]
        })
    }
}

fn crop_image(picture: &Picture, crop: Crop) -> ImageNode {
    ImageNode {
        image_mode: NodeImageMode::Stretch,
        visual_box: VisualBox::BorderBox,
        rect: Some(picture.sample(crop)),
        ..ImageNode::new(picture.handle.clone())
    }
}

pub(super) fn circle(size: f32) -> impl Scene {
    bsn! {
        Node {
            width: px(size), height: px(size), flex_shrink: 0.0,
            border_radius: BorderRadius::all(percent(CIRCLE_RADIUS)),
        }
    }
}

fn drag(
    mut event: On<PointerDrag>,
    ui: Res<AvatarUi>,
    mut selections: Query<(&mut Selection, &ComputedNode)>,
    windows: Query<&Window>,
) {
    if event.button != PointerButton::Primary || !ui.is_editable() {
        return;
    }
    let Ok((mut selection, computed)) = selections.get_mut(event.entity) else {
        return;
    };
    let NormalizedRenderTarget::Window(window) = event.pointer.target else {
        return;
    };
    let window = windows
        .get(window.entity())
        .unwrap_or_else(|_| panic!("Avatar drag lost its target window"));
    let delta =
        event.delta * window.scale_factor() * computed.inverse_scale_factor() / selection.display;
    let pixels = selection.picture.pixels;
    selection.crop.center += delta;
    selection.crop.constrain(pixels);
    event.propagate(false);
}

fn zoom(event: On<ValueChange<f32>>, ui: Res<AvatarUi>, mut selections: Query<&mut Selection>) {
    if ui.is_editable()
        && let Ok(mut selection) = selections.single_mut()
    {
        let pixels = selection.picture.pixels;
        selection.crop.zoom = event.value.clamp(Crop::MIN_ZOOM, Crop::MAX_ZOOM);
        selection.crop.constrain(pixels);
    }
}

fn save_pressed(_: On<Activate>, mut commands: Commands) {
    commands.queue(|world: &mut World| {
        save(world);
    });
}

fn cancel_pressed(_: On<Activate>, mut commands: Commands) {
    commands.queue(|world: &mut World| {
        cancel_edit(world);
    });
}

fn sync_selection(
    mut selection: Query<
        (&Selection, &mut Node, &mut ImageNode),
        (Changed<Selection>, Without<Preview>),
    >,
    mut preview: Query<&mut ImageNode, With<Preview>>,
) {
    let Ok((selection, mut node, mut image)) = selection.single_mut() else {
        return;
    };
    let area = selection.crop.area(selection.picture.pixels);
    let display_scale = selection.display / selection.picture.pixels.as_vec2();
    let min = area.min * display_scale;
    let extent = area.size() * display_scale;
    node.left = px(min.x);
    node.top = px(min.y);
    node.width = px(extent.x);
    node.height = px(extent.y);
    selection.picture.update_image(&mut image, selection.crop);
    let mut preview = preview
        .single_mut()
        .unwrap_or_else(|_| panic!("Avatar editor lost its preview"));
    selection.picture.update_image(&mut preview, selection.crop);
}
