use crate::{
    artifact_animation::DecodedImage,
    artifact_image::decode,
    image_window::{ImageEntry, preview_click},
    projection::EntryKey,
    transcript,
};
use agentelier_bridge_connection::{
    AttachmentCopy, SessionId, SessionImage, SessionImageSource, SessionStore,
};
use agentelier_markdown::ImageReference;
use agentelier_ui_chat_session::{Chat, Records, SessionSystems};
use bevy::{
    prelude::*,
    tasks::{IoTaskPool, Task, futures::check_ready},
    window::RequestRedraw,
};
use bevy_widgetry::scene::WidgetrySceneCommandsExt;
use reqwest::blocking::Client;
use std::{
    fs::File,
    io::{BufReader, Cursor, Read},
    path::{Component as PathComponent, Path, PathBuf, Prefix},
    sync::{Arc, OnceLock},
    time::Duration,
};
use url::Url;

const MAX_IMAGE_BYTES: u64 = 16 * 1024 * 1024;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(15);
static REMOTE_IMAGES: OnceLock<Option<Client>> = OnceLock::new();

#[derive(Component)]
struct AttachmentSource(SessionImage);

#[derive(Component)]
pub(super) enum AttachmentLoad {
    Loading(Task<Option<(image::ImageFormat, DecodedImage)>>),
    Ready,
    Missing,
}

pub(super) fn install(app: &mut App) {
    app.add_systems(
        Update,
        (start, finish)
            .chain()
            .after(SessionSystems)
            .after(transcript::render),
    );
}

fn start(
    added: Query<(Entity, &ImageReference), Added<ImageReference>>,
    parents: Query<&ChildOf>,
    entries: Query<&EntryKey>,
    chat: Res<Chat>,
    records: Res<Records>,
    mut commands: Commands,
) {
    for (entity, reference) in &added {
        let session = parents
            .iter_ancestors(entity)
            .find_map(|ancestor| {
                if let Ok(EntryKey::Assistant(session, _)) = entries.get(ancestor) {
                    Some(*session)
                } else {
                    None
                }
            })
            .unwrap_or_else(|| panic!("Markdown image has no owning reply"));
        let current = chat
            .session()
            .filter(|current| current.id == session)
            .unwrap_or_else(|| panic!("Markdown image belongs to a different session"));
        let directory = current.directory.clone();
        let source = SessionImage {
            session,
            source: SessionImageSource::Attachment {
                key: reference.target.clone(),
            },
        };
        let target = reference.target.clone();
        let store = Arc::clone(records.sessions());
        let task = IoTaskPool::get()
            .spawn(async move { load_image(&store, session, &target, directory.as_deref()) });
        commands
            .entity(entity)
            .insert((AttachmentLoad::Loading(task), AttachmentSource(source)));
    }
}

fn finish(
    mut requests: Query<(
        Entity,
        &ImageReference,
        &AttachmentSource,
        &Children,
        &mut Node,
        &mut AttachmentLoad,
    )>,
    mut labels: Query<&mut Text>,
    mut images: ResMut<Assets<Image>>,
    time: Res<Time<Real>>,
    mut commands: Commands,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    for (entity, reference, source, children, mut node, mut request) in &mut requests {
        let AttachmentLoad::Loading(task) = &mut *request else {
            continue;
        };
        redraw.write(RequestRedraw);
        let Some(result) = check_ready(task) else {
            continue;
        };
        if let Some((format, decoded)) = result {
            let (image, size, animation) = decoded.mount(&mut images, time.elapsed());
            node.width = Val::Px(size.x);
            node.max_width = Val::Percent(100.0);
            node.aspect_ratio = Some(size.x / size.y);
            commands.entity(children[0]).despawn();
            let feedback = commands
                .spawn_scene_with_error_handler(crate::artifact_export::status())
                .id();
            let mut entry = commands.entity(entity);
            entry.add_child(feedback);
            entry
                .insert((
                    image,
                    ImageEntry {
                        source: source.0.clone(),
                        surface: entity,
                        animated: animation.is_some(),
                        format,
                    },
                ))
                .observe(preview_click)
                .observe(crate::artifact_export::context_menu);
            if let Some(animation) = animation {
                entry.insert(animation);
            }
            *request = AttachmentLoad::Ready;
        } else {
            let label = if reference.description.trim().is_empty() {
                "图片无法显示".to_owned()
            } else {
                format!("图片无法显示 · {}", reference.description)
            };
            labels
                .get_mut(children[0])
                .unwrap_or_else(|error| panic!("Missing image placeholder text: {error}"))
                .0 = label;
            *request = AttachmentLoad::Missing;
        }
    }
}

fn load_image(
    store: &SessionStore,
    session: SessionId,
    target: &str,
    directory: Option<&Path>,
) -> Option<(image::ImageFormat, DecodedImage)> {
    if let Some(attachment) = store.open_attachment(session, target).ok()? {
        return decode(BufReader::new(Cursor::new(read_capped(attachment)?))).ok();
    }
    let bytes = source_bytes(target, directory)?;
    let image = decode(BufReader::new(Cursor::new(&bytes))).ok()?;
    match store.save_attachment(session, target, &bytes).ok()? {
        AttachmentCopy::Stored => Some(image),
        AttachmentCopy::Existing(attachment) => {
            decode(BufReader::new(Cursor::new(read_capped(attachment)?))).ok()
        }
    }
}

fn source_bytes(target: &str, directory: Option<&Path>) -> Option<Vec<u8>> {
    if let Ok(url) = Url::parse(target)
        && matches!(url.scheme(), "http" | "https")
    {
        return remote_bytes(url);
    }
    let path = local_path(target, directory)?;
    if !path.metadata().ok()?.is_file() {
        return None;
    }
    read_capped(File::open(path).ok()?)
}

fn remote_bytes(url: Url) -> Option<Vec<u8>> {
    let client = REMOTE_IMAGES
        .get_or_init(|| Client::builder().timeout(DOWNLOAD_TIMEOUT).build().ok())
        .as_ref()?;
    let response = client.get(url).send().ok()?;
    if !response.status().is_success()
        || response
            .content_length()
            .is_some_and(|length| length > MAX_IMAGE_BYTES)
    {
        return None;
    }
    read_capped(response)
}

fn local_path(target: &str, directory: Option<&Path>) -> Option<PathBuf> {
    let direct = Path::new(target);
    let path = if direct.is_absolute() {
        direct.to_owned()
    } else {
        let url = match Url::parse(target) {
            Ok(url) => url,
            Err(_) => Url::from_directory_path(directory?)
                .ok()?
                .join(target)
                .ok()?,
        };
        if url.scheme() != "file" || url.query().is_some() || url.fragment().is_some() {
            return None;
        }
        url.to_file_path().ok()?
    };
    matches!(
        path.components().next(),
        Some(PathComponent::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
    ).then_some(path)
}

fn read_capped(reader: impl Read) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_IMAGE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_IMAGE_BYTES).then_some(bytes)
}
