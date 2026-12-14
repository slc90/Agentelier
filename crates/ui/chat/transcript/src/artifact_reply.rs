use crate::{
    artifact_action::{self, ActionError, LocalActions},
    artifact_canvas::{self, InitialDrawings},
    artifact_canvas3d,
    artifact_choice::{self, Selections},
    artifact_number::{self, Numbers, Surface},
    artifact_state::SaveStatus,
    artifact_text::{self, Texts},
    transcript,
};
use agentelier_bridge_connection::{
    PreparedReplyArtifact, PreparedReplyArtifactNode, ReplyArtifact, ReplyArtifactVersion, Session,
};
use agentelier_markdown::ResolvedImage;
use agentelier_ui_agent_host::{InteractiveArtifactRoot, MountedReplyArtifact};
use agentelier_ui_chat_images::render_image;
use agentelier_ui_chat_session::Records;
use agentelier_ui_chat_session::address_scene;
use agentelier_ui_theme::{REPLY_ARTIFACT_COLUMN_WIDTH, REPLY_ARTIFACT_GAP};
use bevy::{
    prelude::*,
    tasks::{IoTaskPool, Task, futures::check_ready},
    window::RequestRedraw,
};
use bevy_widgetry::scene::WidgetrySceneCommandsExt;
use image::DynamicImage;
use std::{collections::BTreeMap, sync::Arc};

#[derive(Component, Clone)]
struct Preparation {
    reference: ReplyArtifactVersion,
    artifact: Option<ReplyArtifact>,
    font: Handle<Font>,
    address: String,
}

#[derive(Component)]
struct Loading(Task<Result<PreparedReplyArtifact, String>>);

#[derive(Component, FromTemplate)]
struct StatusLabel {
    loading: Entity,
    action_error: Entity,
    save_message: Entity,
}

pub(super) fn install(app: &mut App) {
    #[cfg(feature = "brp")]
    agentelier_ui_runtime::brp::register_method(
        app,
        "chat_reply_artifacts",
        "Read the mounted interactive reply artifact roots, definition versions and restore errors.",
        reply_artifacts,
    );
    app.add_systems(
        Update,
        (start, finish, artifact_canvas::mount)
            .chain()
            .after(transcript::show_progress),
    );
}

pub(super) fn scene(
    reference: ReplyArtifactVersion,
    session: &Session,
    font: &Handle<Font>,
    address: String,
) -> impl Scene + use<> {
    let address = format!("{}/{}/{address}", reference.session, reference.artifact);
    let artifact = (session.id == reference.session)
        .then(|| session.reply_artifact(reference.artifact))
        .flatten()
        .filter(|artifact| artifact.version == reference.version)
        .cloned();
    let preparation = Preparation {
        reference,
        artifact,
        font: font.clone(),
        address: format!("{address}/root"),
    };
    bsn! {
        Name("ChatReplyArtifact")
        InteractiveArtifactRoot
        @address_scene(address)
        @debug_mount(reference)
        template(move |_| Ok(preparation.clone()))
        StatusLabel { loading: #Status, action_error: #ActionError, save_message: #SaveMessage }
        Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column }
        Children [
            #Status Text("正在准备交互产物…") @agentelier_markdown::message_ink()
            TextLayout::linebreak(bevy::text::LineBreak::WordOrCharacter)
            Node { width: percent(100), min_width: px(0) }--
            #ActionError Text("") @agentelier_markdown::message_ink()
            TextLayout::linebreak(bevy::text::LineBreak::WordOrCharacter)
            Node { display: Display::None, width: percent(100), min_width: px(0) }--
            #SaveMessage Text("") @agentelier_markdown::message_ink()
            TextLayout::linebreak(bevy::text::LineBreak::WordOrCharacter)
            Node { display: Display::None, width: percent(100), min_width: px(0) }
        ]
    }
}

fn start(
    added: Query<(Entity, &Preparation), Added<Preparation>>,
    records: Res<Records>,
    mut commands: Commands,
) {
    for (entity, preparation) in &added {
        let store = Arc::clone(records.sessions());
        let artifact = preparation.artifact.clone();
        let reference = preparation.reference;
        let task = IoTaskPool::get().spawn(async move {
            artifact
                .ok_or_else(|| "找不到所属会话的产物定义版本".to_owned())?
                .prepare(&store, reference.session)
                .map_err(|error| error.to_string())
        });
        commands.entity(entity).insert(Loading(task));
    }
}

fn finish(
    mut loading: Query<(Entity, &Preparation, &StatusLabel, &mut Loading)>,
    mut labels: Query<&mut Text>,
    mut images: ResMut<Assets<Image>>,
    mut commands: Commands,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    for (entity, preparation, status, mut task) in &mut loading {
        redraw.write(RequestRedraw);
        let Some(result) = check_ready(&mut task.0) else {
            continue;
        };
        match result {
            Ok(prepared) => {
                let numbers = Numbers::new(&prepared.parameters);
                let texts = Texts::new(&prepared.parameters);
                let selections = Selections::new(prepared.parameters);
                let mut view = ArtifactView {
                    font: &preparation.font,
                    images: &mut images,
                    handles: BTreeMap::new(),
                    owner: entity,
                    numbers: &numbers,
                    selections: &selections,
                    texts: &texts,
                };
                let content = node_scene(prepared.root, &mut view, &preparation.address, None);
                commands.entity(entity).insert((
                    numbers,
                    selections,
                    texts,
                    MountedReplyArtifact {
                        version: preparation.reference,
                        selected: prepared.effective.values.clone(),
                        effective: prepared.effective,
                    },
                    SaveStatus::new(prepared.saved, status.save_message),
                    ActionError(status.action_error),
                ));
                if !prepared.drawings.is_empty() {
                    commands
                        .entity(entity)
                        .insert(InitialDrawings(prepared.drawings));
                }
                if let Some((script, initial)) = prepared.script {
                    commands.entity(entity).insert(LocalActions::new(
                        script,
                        initial,
                        prepared.playback,
                    ));
                }
                let content = commands
                    .spawn_scene_with_error_handler(bsn! { @{content} })
                    .id();
                commands.entity(status.loading).despawn();
                commands.entity(entity).add_child(content);
                #[cfg(feature = "brp")]
                commands.entity(entity).insert(DebugMount {
                    reference: preparation.reference,
                    error: None,
                    loading: false,
                });
            }
            Err(reason) => {
                let message = format!("交互产物无法恢复：{reason}");
                labels
                    .get_mut(status.loading)
                    .unwrap_or_else(|error| panic!("Missing artifact status label: {error}"))
                    .0 = message.clone();
                #[cfg(feature = "brp")]
                commands.entity(entity).insert(DebugMount {
                    reference: preparation.reference,
                    error: Some(message),
                    loading: false,
                });
            }
        }
        commands
            .entity(entity)
            .remove::<(Loading, Preparation, StatusLabel)>();
    }
}

struct ArtifactView<'a> {
    font: &'a Handle<Font>,
    images: &'a mut Assets<Image>,
    handles: BTreeMap<String, ResolvedImage>,
    owner: Entity,
    numbers: &'a Numbers,
    selections: &'a Selections,
    texts: &'a Texts,
}

impl ArtifactView<'_> {
    fn image(&mut self, source: String, image: Arc<DynamicImage>) -> ResolvedImage {
        self.handles
            .entry(source)
            .or_insert_with(|| {
                let image = render_image(Arc::unwrap_or_clone(image));
                let size = image.size_f32();
                ResolvedImage {
                    handle: self.images.add(image),
                    size,
                }
            })
            .clone()
    }
}

fn node_scene(
    node: PreparedReplyArtifactNode,
    view: &mut ArtifactView,
    address: &str,
    ink: Option<Color>,
) -> Box<dyn Scene> {
    match node {
        PreparedReplyArtifactNode::Markdown { markdown, images } => {
            let images = images
                .into_iter()
                .map(|(source, image)| {
                    let resolved = view.image(source.clone(), image);
                    (source, resolved)
                })
                .collect();
            let text = agentelier_markdown::artifact_scene(&markdown, view.font, ink, &images);
            Box::new(bsn! { @address_scene(address.to_owned()) @text })
        }
        PreparedReplyArtifactNode::Row(children) => {
            let children = children
                .into_iter()
                .enumerate()
                .map(|(index, child)| {
                    let width = match &child {
                        PreparedReplyArtifactNode::Column {
                            preferred_width, ..
                        } => preferred_width.unwrap_or(REPLY_ARTIFACT_COLUMN_WIDTH),
                        _ => REPLY_ARTIFACT_COLUMN_WIDTH,
                    };
                    let scene = node_scene(child, view, &format!("{address}/{index}"), ink);
                    bsn! {
                        @{scene}
                        Node { flex_basis: px(width), min_width: px(0), max_width: percent(100),
                            flex_grow: 1.0 }
                    }
                })
                .collect::<Vec<_>>();
            Box::new(bsn! {
                Name("ChatReplyArtifactRow")
                @address_scene(address.to_owned())
                Node { width: percent(100), min_width: px(0), flex_wrap: FlexWrap::Wrap,
                    column_gap: px(REPLY_ARTIFACT_GAP), row_gap: px(REPLY_ARTIFACT_GAP) }
                Children [{children}]
            })
        }
        PreparedReplyArtifactNode::Column { children, .. } => {
            column_scene("ChatReplyArtifactColumn", children, view, address, ink)
        }
        PreparedReplyArtifactNode::List(children) => {
            column_scene("ChatReplyArtifactList", children, view, address, ink)
        }
        PreparedReplyArtifactNode::Image { source, image, alt } => {
            let image = agentelier_markdown::resolved_image_scene(
                view.image(source, image),
                alt.unwrap_or_default(),
            );
            Box::new(bsn! { @address_scene(address.to_owned()) @image })
        }
        PreparedReplyArtifactNode::Preview {
            background,
            foreground,
            content,
        } => {
            let background = artifact_color(background);
            let foreground = artifact_color(foreground);
            let content = node_scene(
                *content,
                view,
                &format!("{address}/content"),
                Some(foreground),
            );
            Box::new(bsn! {
                Name("ChatReplyArtifactPreview")
                @address_scene(address.to_owned())
                Node { width: percent(100), min_width: px(0), padding: UiRect::all(px(REPLY_ARTIFACT_GAP)) }
                BackgroundColor(background)
                Children [@{content}]
            })
        }
        PreparedReplyArtifactNode::Slider { parameter, id } => artifact_number::control(
            view.numbers,
            view.owner,
            parameter,
            id,
            Surface::Slider,
            address,
        ),
        PreparedReplyArtifactNode::NumberInput { parameter, id } => artifact_number::control(
            view.numbers,
            view.owner,
            parameter,
            id,
            Surface::NumberInput,
            address,
        ),
        PreparedReplyArtifactNode::PreviewText { text, font_size } => artifact_number::text(
            view.numbers,
            view.owner,
            text,
            font_size,
            view.font,
            ink,
            address,
        ),
        PreparedReplyArtifactNode::Choice { parameter, id } => Box::new(artifact_choice::choice(
            view.selections,
            view.owner,
            parameter,
            id,
            address,
        )),
        PreparedReplyArtifactNode::Toggle {
            id,
            parameter,
            disabled,
        } => Box::new(artifact_choice::toggle(
            view.selections,
            view.owner,
            parameter,
            id,
            disabled,
            address,
        )),
        PreparedReplyArtifactNode::When {
            parameter,
            equals,
            content,
        } => {
            let content = node_scene(*content, view, &format!("{address}/content"), ink);
            Box::new(artifact_choice::when(
                view.selections,
                view.owner,
                parameter,
                equals,
                content,
                address,
            ))
        }
        PreparedReplyArtifactNode::TextInput {
            id,
            parameter,
            disabled,
        } => Box::new(artifact_text::input(
            view.texts, view.owner, parameter, id, disabled, address,
        )),
        PreparedReplyArtifactNode::BoundText(parameter) => Box::new(artifact_text::text(
            view.texts, view.owner, parameter, view.font, ink, address,
        )),
        PreparedReplyArtifactNode::Canvas2d { id } => {
            Box::new(artifact_canvas::scene(view.owner, id, address))
        }
        PreparedReplyArtifactNode::Canvas3d {
            id,
            view: observing,
        } => Box::new(artifact_canvas3d::scene(
            view.owner,
            id,
            observing,
            view.font.clone(),
            address,
        )),
        PreparedReplyArtifactNode::Button {
            id,
            label,
            result,
            role,
            command,
            disabled,
        } => {
            let button =
                artifact_action::button(view.owner, id, label, role, command, disabled, address);
            let feedback = result.map(|parameter| {
                artifact_text::text(
                    view.texts,
                    view.owner,
                    parameter,
                    view.font,
                    ink,
                    &format!("{address}/feedback"),
                )
            });
            Box::new(bsn! {
                Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column,
                    row_gap: px(REPLY_ARTIFACT_GAP) }
                Children [@button--@feedback]
            })
        }
    }
}

fn column_scene(
    name: &'static str,
    children: Vec<PreparedReplyArtifactNode>,
    view: &mut ArtifactView,
    address: &str,
    ink: Option<Color>,
) -> Box<dyn Scene> {
    let children = children
        .into_iter()
        .enumerate()
        .map(|(index, child)| node_scene(child, view, &format!("{address}/{index}"), ink))
        .collect::<Vec<_>>();
    Box::new(bsn! {
        Name(name)
        @address_scene(address.to_owned())
        Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column,
            row_gap: px(REPLY_ARTIFACT_GAP) }
        Children [{children}]
    })
}

#[cfg(feature = "brp")]
#[derive(Component, Clone)]
struct DebugMount {
    reference: ReplyArtifactVersion,
    error: Option<String>,
    loading: bool,
}

#[cfg(feature = "brp")]
#[derive(serde::Serialize, schemars::JsonSchema)]
struct ReplyArtifactView {
    entity: u64,
    session: String,
    artifact: String,
    version: u32,
    error: Option<String>,
    loading: bool,
}

#[cfg(feature = "brp")]
fn reply_artifacts(
    In(params): agentelier_ui_runtime::brp::Request,
    roots: Query<(Entity, &DebugMount)>,
) -> Result<Vec<ReplyArtifactView>, agentelier_ui_runtime::brp::BrpError> {
    params?;
    Ok(roots
        .iter()
        .map(|(entity, mount)| ReplyArtifactView {
            entity: entity.to_bits(),
            session: mount.reference.session.to_string(),
            artifact: mount.reference.artifact.to_string(),
            version: mount.reference.version,
            error: mount.error.clone(),
            loading: mount.loading,
        })
        .collect())
}

fn debug_mount(_reference: ReplyArtifactVersion) -> impl Scene {
    #[cfg(feature = "brp")]
    return bsn! {
        template(move |_| Ok(DebugMount { reference: _reference, error: None, loading: true }))
    };
    #[cfg(not(feature = "brp"))]
    bsn! {}
}

pub(crate) fn artifact_color(role: agentelier_bridge_connection::ArtifactColor) -> Color {
    use agentelier_bridge_connection::ArtifactColor;
    use agentelier_ui_theme as palette;
    match role {
        ArtifactColor::Primary => palette::PRIMARY,
        ArtifactColor::Secondary => palette::MUTED,
        ArtifactColor::Accent | ArtifactColor::Gold => palette::FOCUS,
        ArtifactColor::Surface => palette::CONTROL,
        ArtifactColor::Text => palette::TEXT,
        ArtifactColor::Muted => palette::MUTED,
        ArtifactColor::Grid => palette::DIVIDER,
        ArtifactColor::Lavender => Color::srgb_u8(0xCA, 0xB8, 0xFA),
        ArtifactColor::Pink => Color::srgb_u8(0xFF, 0xAD, 0xC7),
        ArtifactColor::Mint => Color::srgb_u8(0x98, 0xDF, 0xCB),
        ArtifactColor::Exact([r, g, b]) => Color::srgb_u8(r, g, b),
    }
}
