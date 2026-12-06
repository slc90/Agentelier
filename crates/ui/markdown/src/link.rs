use bevy::{
    camera::NormalizedRenderTarget,
    ecs::system::SystemParam,
    picking::{
        events::{Pointer, PointerClick, PointerMove, PointerOut, PointerOver},
        pointer::PointerButton,
    },
    prelude::*,
    text::{ComputedTextBlock, TextLayoutInfo, Underline},
    ui::UiGlobalTransform,
    ui_widgets::Activate,
};
use bevy_widgetry::button::{WidgetryOpenUrl, WidgetryOpenUrlState};
use std::sync::Arc;

const NORMAL: Color = Color::srgb_u8(0x38, 0x86, 0x70);
const HOVER: Color = Color::srgb_u8(0x21, 0x60, 0x4F);

#[derive(PartialEq, Eq)]
pub(super) struct Link {
    pub offset: usize,
    pub target: String,
}

#[derive(Component, Clone)]
struct LinkSpan(Arc<Link>);

pub(super) fn supported(target: &str) -> bool {
    let Some((scheme, rest)) = target.split_once("://") else {
        return false;
    };
    if !["http", "https"]
        .iter()
        .any(|web| scheme.eq_ignore_ascii_case(web))
        || rest.is_empty()
        || rest.starts_with(['/', '?', '#'])
        || target.contains('\\')
        || target
            .chars()
            .any(|character| character.is_control() || character.is_whitespace())
    {
        return false;
    }
    let violation = std::cell::Cell::new(false);
    url::Url::options()
        .syntax_violation_callback(Some(&|warning| {
            if warning != url::SyntaxViolation::EmbeddedCredentials {
                violation.set(true);
            }
        }))
        .parse(target)
        .is_ok_and(|url| url.has_host() && !violation.get())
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
) {
    hover(
        event.entity,
        hit.link_at(event.entity, &event.pointer),
        &hit,
        &children,
        colors,
    );
}

fn moved(
    event: On<PointerMove>,
    hit: HitTest,
    children: Query<&Children>,
    colors: Query<&mut TextColor>,
) {
    hover(
        event.entity,
        hit.link_at(event.entity, &event.pointer),
        &hit,
        &children,
        colors,
    );
}

fn out(
    event: On<PointerOut>,
    hit: HitTest,
    children: Query<&Children>,
    colors: Query<&mut TextColor>,
) {
    hover(event.entity, None, &hit, &children, colors);
}

fn hover(
    entity: Entity,
    active: Option<&Arc<Link>>,
    hit: &HitTest,
    children: &Query<&Children>,
    mut colors: Query<&mut TextColor>,
) {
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
    mut commands: Commands,
) {
    if event.button != PointerButton::Primary {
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
