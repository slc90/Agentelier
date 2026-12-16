use bevy::{
    camera::NormalizedRenderTarget,
    ecs::system::SystemParam,
    picking::{
        events::{Pointer, PointerClick, PointerMove, PointerOut, PointerOver},
        pointer::PointerButton,
    },
    prelude::*,
    text::{ComputedTextBlock, TextLayoutInfo, Underline},
    ui::{OverrideClip, UiGlobalTransform, UiSystems},
    ui_widgets::Activate,
};
use bevy_widgetry::button::{WidgetryOpenUrl, WidgetryOpenUrlState};
use std::sync::Arc;

const NORMAL: Color = Color::srgb_u8(0x10, 0x52, 0x59);
const HOVER: Color = Color::srgb_u8(0x09, 0x37, 0x45);

#[derive(PartialEq, Eq)]
pub(super) struct Link {
    pub offset: usize,
    pub target: String,
    pub preview: Option<String>,
}

const PREVIEW_GAP: f32 = 18.0;
const PREVIEW_MARGIN: f32 = 12.0;
const PREVIEW_WIDTH: f32 = 400.0;
const PREVIEW_SIZE: f32 = 17.0;

#[derive(Component, Clone, Default)]
pub struct LinkPreview;

pub(super) fn install(app: &mut App) {
    app.add_systems(
        PostUpdate,
        contain_preview
            .after(UiSystems::Layout)
            .before(UiSystems::PostLayout),
    );
}

pub(super) fn preview_text(destination: &str, title: &str) -> Option<String> {
    if title.is_empty() {
        return None;
    }
    let url = url::Url::parse(destination).ok()?;
    let host = url.host_str()?;
    Some(if host == title {
        host.to_owned()
    } else {
        format!("{title}\n{host}")
    })
}

pub(super) fn preview(font: &Handle<Font>) -> impl Scene + use<> {
    let font = font.clone();
    bsn! {
        Name("MarkdownLinkPreview") LinkPreview
        GlobalZIndex({bevy_widgetry::style::z_index::TOOLTIP}) OverrideClip Pickable::IGNORE
        Text("") TextColor(NORMAL)
        template(move |_| Ok(TextFont { font: font.clone().into(), font_size: PREVIEW_SIZE.into(), ..default() }))
        TextLayout::linebreak(bevy::text::LineBreak::WordOrCharacter)
        Node { position_type: PositionType::Absolute, display: Display::None,
            max_width: px(PREVIEW_WIDTH), padding: UiRect::axes(px(12), px(8)),
            border_radius: BorderRadius::all(px(9)), border: UiRect::all(px(1)) }
        BackgroundColor({Color::srgb_u8(0xff, 0xf1, 0xdf)})
        BorderColor::all({Color::srgb_u8(0xce, 0xa7, 0xb2)})
        BoxShadow::new({Color::srgba_u8(0x33, 0x1c, 0x42, 0x48)}, px(0), px(4), px(0), px(10))
    }
}

fn contain_preview(
    mut previews: Query<
        (
            &ComputedNode,
            &ComputedUiRenderTargetInfo,
            &mut UiGlobalTransform,
        ),
        With<LinkPreview>,
    >,
) {
    for (node, target, mut transform) in &mut previews {
        if node.size() == Vec2::ZERO {
            continue;
        }
        let margin = Vec2::splat(PREVIEW_MARGIN * target.scale_factor());
        let half = node.size() * 0.5;
        let min = margin + half;
        let max = (target.physical_size().as_vec2() - min).max(min);
        let mut affine = transform.affine();
        if affine.translation.y > max.y {
            affine.translation.y -= node.size().y + 2.0 * PREVIEW_GAP * target.scale_factor();
        }
        affine.translation = affine.translation.clamp(min, max);
        *transform = affine.into();
    }
}

#[derive(Component, Clone)]
struct LinkSpan(Arc<Link>);

pub(super) fn local_path(target: &str) -> bool {
    let path = target.split(['?', '#']).next().unwrap_or_default();
    if path.is_empty() || path.starts_with("//") {
        return false;
    }
    if std::path::Path::new(path).is_absolute() {
        return true;
    }
    match url::Url::parse(target) {
        Ok(url) => url.scheme() == "file",
        Err(url::ParseError::RelativeUrlWithoutBase) => {
            path.contains(['/', '\\']) || std::path::Path::new(path).extension().is_some()
        }
        Err(_) => false,
    }
}

pub(super) fn supported(target: &str) -> bool {
    WidgetryOpenUrl::supports_url(target)
}

pub(super) fn span(link: Arc<Link>) -> impl Scene {
    bsn! {
        Underline
        TextColor(NORMAL)
        template(move |_| Ok(LinkSpan(Arc::clone(&link))))
    }
}

pub(super) fn opener(url: String) -> impl Scene {
    bsn! {
        Name("MarkdownLinkTarget")
        @WidgetryOpenUrl { @url: url }
        Node { display: Display::None }
        Pickable::IGNORE
    }
}

pub(super) fn interaction() -> impl Scene {
    bsn! { on(over) on(moved) on(out) on(click) }
}

#[derive(SystemParam)]
struct HitTest<'w, 's> {
    text: Query<
        'w,
        's,
        (
            &'static ComputedNode,
            &'static UiGlobalTransform,
            &'static ComputedTextBlock,
            &'static TextLayoutInfo,
        ),
    >,
    windows: Query<'w, 's, &'static Window>,
    links: Query<'w, 's, &'static LinkSpan>,
}

impl HitTest<'_, '_> {
    fn link_at(&self, entity: Entity, pointer: &Pointer) -> Option<&Arc<Link>> {
        let (node, transform, block, info) = self.text.get(entity).ok()?;
        let position = text_point(pointer, node, transform, &self.windows)?;
        info.run_geometry.iter().find_map(|run| {
            if !run.bounds.contains(position) {
                return None;
            }
            let span = block.entities().get(run.section_index as usize)?;
            self.links.get(span.entity).ok().map(|link| &link.0)
        })
    }
}

pub(super) fn text_point(
    pointer: &Pointer,
    node: &ComputedNode,
    transform: &UiGlobalTransform,
    windows: &Query<&Window>,
) -> Option<Vec2> {
    let NormalizedRenderTarget::Window(window) = pointer.target else {
        return None;
    };
    let scale = windows.get(window.entity()).ok()?.scale_factor();
    let physical = pointer.position * scale;
    Some(transform.try_inverse()?.transform_point2(physical) - node.content_box().min)
}

fn over(
    event: On<PointerOver>,
    hit: HitTest,
    children: Query<&Children>,
    colors: Query<&mut TextColor>,
    preview: Preview,
) {
    hover(
        event.entity,
        hit.link_at(event.entity, &event.pointer),
        &hit,
        &children,
        colors,
        preview,
        Some(&event.pointer),
    );
}

fn moved(
    event: On<PointerMove>,
    hit: HitTest,
    children: Query<&Children>,
    colors: Query<&mut TextColor>,
    preview: Preview,
) {
    hover(
        event.entity,
        hit.link_at(event.entity, &event.pointer),
        &hit,
        &children,
        colors,
        preview,
        Some(&event.pointer),
    );
}

fn out(
    event: On<PointerOut>,
    hit: HitTest,
    children: Query<&Children>,
    colors: Query<&mut TextColor>,
    preview: Preview,
) {
    hover(event.entity, None, &hit, &children, colors, preview, None);
}

#[derive(SystemParam)]
struct Preview<'w, 's> {
    parents: Query<'w, 's, &'static ChildOf>,
    panels: Query<'w, 's, (&'static mut Text, &'static mut Node), With<LinkPreview>>,
}

fn hover(
    entity: Entity,
    active: Option<&Arc<Link>>,
    hit: &HitTest,
    children: &Query<&Children>,
    mut colors: Query<&mut TextColor>,
    mut preview: Preview,
    pointer: Option<&Pointer>,
) {
    if let Ok(parent) = preview.parents.get(entity)
        && let Ok(siblings) = children.get(parent.parent())
        && let Some(popup) = siblings.iter().find(|id| preview.panels.contains(*id))
        && let Ok((mut text, mut panel)) = preview.panels.get_mut(popup)
    {
        if let Some(label) = active.and_then(|link| link.preview.as_deref())
            && let Some(pointer) = pointer
            && let Ok((node, transform, ..)) = hit.text.get(entity)
            && let Some(point) = text_point(pointer, node, transform, &hit.windows)
        {
            if text.0 != label {
                text.0 = label.to_owned();
            }
            let cursor = point * node.inverse_scale_factor();
            panel.left = px(cursor.x);
            panel.top = px(cursor.y + PREVIEW_GAP);
            panel.display = Display::Flex;
        } else {
            panel.display = Display::None;
        }
    }
    for child in children
        .get(entity)
        .into_iter()
        .flat_map(|children| children.iter())
    {
        if let Ok(link) = hit.links.get(child) {
            let color = if active == Some(&link.0) {
                HOVER
            } else {
                NORMAL
            };
            colors
                .get_mut(child)
                .unwrap_or_else(|error| panic!("Missing Markdown link span color: {error}"))
                .set_if_neq(TextColor(color));
        }
    }
}

fn click(
    event: On<PointerClick>,
    hit: HitTest,
    parents: Query<&ChildOf>,
    children: Query<&Children>,
    openers: Query<&WidgetryOpenUrlState>,
    selection: Res<crate::selection::TextSelection>,
    mut commands: Commands,
) {
    if event.button != PointerButton::Primary || selection.dragged(event.entity, event.pointer.id) {
        return;
    }
    if let Some(link) = hit.link_at(event.entity, &event.pointer) {
        let parent = parents
            .get(event.entity)
            .unwrap_or_else(|error| panic!("Missing Markdown link paragraph container: {error}"))
            .parent();
        let opener = children
            .get(parent)
            .into_iter()
            .flat_map(|children| children.iter())
            .find(|child| {
                openers
                    .get(*child)
                    .is_ok_and(|state| state.url() == link.target)
            })
            .unwrap_or_else(|| panic!("Missing Markdown link opener"));
        commands.trigger(Activate { entity: opener });
    }
}
