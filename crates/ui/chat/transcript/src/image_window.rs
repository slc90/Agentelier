use crate::artifact_animation::Animation;
use agentelier_bridge_connection::SessionImage;
use agentelier_ui_agent_host::AgentHost;
use agentelier_ui_chat_session::ScreenshotThumbnail;
use agentelier_ui_runtime::window::{FinishWindowClosing, WindowClosePhase};
use bevy::{
    camera::{NormalizedRenderTarget, RenderTarget},
    input::{ButtonState, keyboard::KeyboardInput},
    picking::{events::PointerClick, pointer::PointerButton},
    prelude::*,
    ui::{ComputedUiTargetCamera, UiSystems},
    window::{
        CursorSystems, RequestRedraw, WindowCloseRequested, WindowPosition, WindowResolution,
    },
    winit::WINIT_WINDOWS,
};
use bevy_widgetry::{
    scene::spawn_scene,
    text::WidgetryText,
    ui_scale::WindowScaleExcluded,
    window::{
        WidgetryWindowBackground, WidgetryWindowControlsConfig, WidgetryWindowTitle,
        prepare_native_window, widgetry_window,
    },
};

const SCREEN_FRACTION: f64 = 0.75;
const CONTROLS: WidgetryWindowControlsConfig = WidgetryWindowControlsConfig {
    minimize_visible: true,
    maximize_visible: true,
    close_visible: true,
    resizable: true,
    double_click_maximize: true,
};

#[derive(Component, Clone)]
pub(super) struct ImageEntry {
    pub source: SessionImage,
    pub surface: Entity,
    pub animated: bool,
    pub format: image::ImageFormat,
}

#[derive(Component)]
#[component(on_remove = remove_window)]
pub(super) struct ImageWindow {
    pub native: Entity,
    camera: Entity,
}

#[derive(Component)]
struct Preview;

#[derive(Component)]
pub(super) struct ImageFit(Vec2);

pub(super) fn install(app: &mut App) {
    app.add_systems(PostUpdate, fit_images.before(UiSystems::Layout))
        .add_systems(
            Last,
            close_windows
                .after(CursorSystems::Update)
                .before(FinishWindowClosing),
        );
    #[cfg(feature = "brp")]
    brp::install(app);
}

pub(super) fn preview_click(
    mut event: On<PointerClick>,
    entries: Query<(), Or<(With<ImageEntry>, With<ScreenshotThumbnail>)>>,
    parents: Query<&ChildOf>,
    mut commands: Commands,
) {
    if event.button != PointerButton::Primary {
        return;
    }
    let Some(entry) = std::iter::once(event.entity)
        .chain(parents.iter_ancestors(event.entity))
        .find(|entity| entries.contains(*entity))
    else {
        return;
    };
    event.propagate(false);
    commands.queue(move |world: &mut World| {
        open_preview(world, entry);
    });
}

fn open_preview(world: &mut World, entry: Entity) -> Option<Entity> {
    let (mut image, surface) = match world.get::<ScreenshotThumbnail>(entry) {
        Some(_) => (world.get::<ImageNode>(entry)?.clone(), entry),
        None => {
            let (source, image) = entry_image(world, entry)?;
            (image, source.surface)
        }
    };
    let size = image.rect?.size();
    let started = world.resource::<Time<Real>>().elapsed();
    let animation = world
        .get::<Animation>(surface)
        .map(|animation| animation.restart(started, &mut image));
    let root = open_image_window(
        world,
        entry,
        "图片预览",
        bsn_list! {
            Name("ChatImagePreviewCanvas")
            Node {
                width: percent(100), height: percent(100), min_height: px(0),
                align_items: AlignItems::Center, justify_content: JustifyContent::Center, overflow: Overflow::clip(),
            }
            Children [
                @image_surface(image, size, animation, ())
            ]
        },
    )?;
    world.entity_mut(root).insert(Preview);
    tracing::debug!(?entry, ?root, "已打开图片预览");
    #[cfg(feature = "brp")]
    brp::register_window(world, root, entry);
    Some(root)
}

pub(super) fn entry_image(world: &World, entry: Entity) -> Option<(&ImageEntry, ImageNode)> {
    let source = world.get::<ImageEntry>(entry)?;
    Some((source, world.get::<ImageNode>(source.surface)?.clone()))
}

pub(super) fn image_surface(
    image: ImageNode,
    size: Vec2,
    animation: Option<Animation>,
    overlay: impl SceneList,
) -> impl Scene {
    bsn! {
        Name("ChatImageWindowSurface")
        Node { width: px(0), height: px(0), flex_shrink: 0.0 }
        template(move |_| Ok(image.clone()))
        template(move |_| Ok(ImageFit(size)))
        @{animation.map(|animation| bsn! { template(move |_| Ok(animation.clone())) })}
        Children [{overlay}]
    }
}

pub(super) fn open_image_window(
    world: &mut World,
    entry: Entity,
    title: &'static str,
    content: impl SceneList,
) -> Option<Entity> {
    if world.resource::<AgentHost>().is_closing() {
        return None;
    }
    let source_camera = world.get::<ComputedUiTargetCamera>(entry)?.get()?;
    let RenderTarget::Window(target) = *world.get::<RenderTarget>(source_camera)? else {
        return None;
    };
    let mut primaries = world.query_filtered::<Entity, With<bevy::window::PrimaryWindow>>();
    let primary = primaries.iter(world).next();
    let NormalizedRenderTarget::Window(window) = RenderTarget::Window(target).normalize(primary)?
    else {
        return None;
    };
    let native_window = initial_window(window.entity(), title)?;
    let native = spawn_scene(
        world,
        bsn! {
            Name({title}) WindowScaleExcluded
            template(move |_| Ok(native_window.clone()))
        },
    )
    .unwrap_or_else(|error| panic!("Cannot create image window: {error}"));
    let camera = spawn_scene(world, bsn! { Camera2d })
        .unwrap_or_else(|error| panic!("Cannot create image window camera: {error}"));
    let root = spawn_scene(
        world,
        bsn! {
            Name("ChatImageWindow")
            template(move |_| Ok(ImageWindow { native, camera }))
            @widgetry_window(
                native, camera, CONTROLS, WidgetryWindowBackground::Theme, Default::default(),
                bsn_list! {
                    WidgetryWindowTitle WidgetryText Pickable::IGNORE
                    Node { margin: UiRect::left(px(12)) }
                },
                content,
            )
        },
    )
    .unwrap_or_else(|error| panic!("Cannot mount image window: {error}"));
    Some(root)
}

fn initial_window(source: Entity, title: &str) -> Option<Window> {
    let monitor =
        WINIT_WINDOWS.with_borrow(|windows| windows.get_window(source)?.current_monitor())?;
    let screen = monitor.size();
    let origin = monitor.position();
    let width = (f64::from(screen.width) * SCREEN_FRACTION).round() as u32;
    let height = (f64::from(screen.height) * SCREEN_FRACTION).round() as u32;
    let mut resolution = WindowResolution::new(width, height);
    resolution.set_scale_factor(monitor.scale_factor() as f32);
    let offset = |edge, window| ((f64::from(edge) - f64::from(window)) * 0.5).round() as i32;
    Some(prepare_native_window(Window {
        title: title.into(),
        position: WindowPosition::At(IVec2::new(
            origin.x + offset(screen.width, width),
            origin.y + offset(screen.height, height),
        )),
        resolution,
        ..default()
    }))
}

fn fit_images(
    mut surfaces: Query<(&ImageFit, &ChildOf, &mut Node)>,
    canvases: Query<&ComputedNode>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    for (image, parent, mut node) in &mut surfaces {
        let Ok(canvas) = canvases.get(parent.parent()) else {
            continue;
        };
        let available = canvas.size() * canvas.inverse_scale_factor();
        let fit = (available / image.0).min_element().max(0.0);
        let size = image.0 * fit;
        if node.width != px(size.x) || node.height != px(size.y) {
            node.width = px(size.x);
            node.height = px(size.y);
            redraw.write(RequestRedraw);
        }
    }
}

fn close_windows(
    mut close: MessageReader<WindowCloseRequested>,
    mut keys: MessageReader<KeyboardInput>,
    roots: Query<(Entity, &ImageWindow, Has<Preview>), Without<WindowClosePhase>>,
    windows: Query<&Window>,
    mut commands: Commands,
) {
    let requested: Vec<_> = close.read().map(|request| request.window).collect();
    let escape: Vec<_> = keys
        .read()
        .filter(|key| key.key_code == KeyCode::Escape && key.state == ButtonState::Pressed)
        .map(|key| key.window)
        .collect();
    for (root, binding, preview) in &roots {
        if requested.contains(&binding.native)
            || (!preview
                && escape.contains(&binding.native)
                && windows
                    .get(binding.native)
                    .is_ok_and(|window| window.focused))
        {
            commands.entity(root).insert(WindowClosePhase::Requested);
        }
    }
}

fn remove_window(
    mut world: bevy::ecs::world::DeferredWorld,
    context: bevy::ecs::lifecycle::HookContext,
) {
    if let Some(binding) = world.get::<ImageWindow>(context.entity) {
        let (native, camera) = (binding.native, binding.camera);
        world.commands().entity(camera).try_despawn();
        world.commands().entity(native).try_despawn();
    }
}

#[cfg(feature = "brp")]
mod brp {
    use super::*;
    use agentelier_ui_runtime::brp::{
        BrpEntity, BrpError, Request, register_close_button_at, register_method,
    };
    use schemars::JsonSchema;
    use serde::Deserialize;

    #[derive(Deserialize, JsonSchema)]
    struct EntityParams {
        entity: u64,
    }

    pub(super) fn install(app: &mut App) {
        register_method(
            app,
            "chat_image_preview",
            "Open a preview for a loaded screenshot or transcript image entity.",
            |In(params): Request<EntityParams>, world: &mut World| {
                Ok(Entity::try_from_bits(params?.entity)
                    .and_then(|entry| open_preview(world, entry))
                    .map(Entity::to_bits))
            },
        );
        register_method(
            app,
            "chat_image_window_close",
            "Close an image window by its root entity.",
            |In(params): Request<EntityParams>, world: &mut World| -> Result<bool, BrpError> {
                let Some(root) = Entity::try_from_bits(params?.entity) else {
                    return Ok(false);
                };
                if world.get::<ImageWindow>(root).is_none()
                    || world.get::<WindowClosePhase>(root).is_some()
                {
                    return Ok(false);
                }
                world.entity_mut(root).insert(WindowClosePhase::Requested);
                Ok(true)
            },
        );
    }

    pub(super) fn register_window(world: &mut World, root: Entity, entry: Entity) {
        let native = world
            .get::<ImageWindow>(root)
            .unwrap_or_else(|| panic!("Missing image window binding"))
            .native;
        let key = if let Some(screenshot) = world.get::<ScreenshotThumbnail>(entry) {
            format!("preview/screenshot/{}/{}", screenshot.0.id, root.to_bits())
        } else {
            let original = &world
                .get::<ImageEntry>(entry)
                .unwrap_or_else(|| panic!("Missing preview source {entry}"))
                .source;
            format!(
                "preview/{}/{:?}/{}",
                original.session,
                original.source,
                root.to_bits()
            )
        };
        world
            .entity_mut(root)
            .insert(BrpEntity::new("image", format!("{key}/root")));
        world
            .entity_mut(native)
            .insert(BrpEntity::new("image", format!("{key}/native")));
        register_close_button_at(world, root, BrpEntity::new("image", format!("{key}/close")));
    }
}
