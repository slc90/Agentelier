use crate::manifest::{
    AssistantAnimation, AssistantAnimationLoader, AssistantMotionKind as Motion,
};
use agentelier_ui_sprite_animation::{Playback, SpriteClip};
use bevy::{
    asset::{AssetEventSystems, AssetPath, LoadState, RenderAssetUsages},
    color::ColorToPacked,
    image::{ImageLoaderSettings, ImageSampler},
    prelude::*,
    render::render_resource::TextureFormat,
};
use image::{Rgba32FImage, imageops};
use std::{collections::HashMap, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AssistantAction {
    EnterThinking,
    Thinking,
    EnterSpeaking,
    Speaking,
    UsingTools,
    Reconnecting,
    ReconnectSignal,
    ReturnThinking,
    Finish,
    Failure,
    Compacting,
    CompactionSuccess,
    CompactionScatter,
}

#[derive(Resource, Default)]
pub struct AssistantAssets {
    avatar: Handle<Image>,
    clips: HashMap<AssistantAction, Arc<SpriteClip>>,
}

impl AssistantAssets {
    pub fn avatar(&self) -> Handle<Image> {
        self.avatar.clone()
    }

    pub fn ready(&self) -> bool {
        !self.clips.is_empty()
    }

    pub fn clip(&self, action: AssistantAction) -> Arc<SpriteClip> {
        Arc::clone(&self.clips[&action])
    }
}

const REPLY_MOTIONS: &[(AssistantAction, Motion)] = &[
    (AssistantAction::EnterThinking, Motion::EnterThinking),
    (AssistantAction::Thinking, Motion::Thinking),
    (AssistantAction::EnterSpeaking, Motion::EnterSpeaking),
    (AssistantAction::Speaking, Motion::Speaking),
    (AssistantAction::Reconnecting, Motion::Reconnecting),
    (AssistantAction::ReturnThinking, Motion::ReturnThinking),
    (AssistantAction::Finish, Motion::Finish),
];

const FAILURE_MOTIONS: &[(AssistantAction, Motion)] =
    &[(AssistantAction::Failure, Motion::Failure)];
const TOOL_MOTIONS: &[(AssistantAction, Motion)] =
    &[(AssistantAction::UsingTools, Motion::UsingTools)];
const RECONNECT_MOTIONS: &[(AssistantAction, Motion)] =
    &[(AssistantAction::ReconnectSignal, Motion::ReconnectSignal)];

const COMPACTION_MOTIONS: &[(AssistantAction, Motion)] = &[
    (AssistantAction::Compacting, Motion::Compacting),
    (
        AssistantAction::CompactionSuccess,
        Motion::CompactionSuccess,
    ),
    (
        AssistantAction::CompactionScatter,
        Motion::CompactionScatter,
    ),
];

#[derive(Resource)]
struct AssistantSources([AtlasSource; 5]);

struct AtlasSource {
    atlas: Handle<Image>,
    manifest: Handle<AssistantAnimation>,
    motions: &'static [(AssistantAction, Motion)],
}

type AtlasPaths = (AssetPath<'static>, AssetPath<'static>);

pub struct AssistantAnimationPlugin {
    avatar: AssetPath<'static>,
    atlases: [AtlasPaths; 5],
}

impl AssistantAnimationPlugin {
    pub fn new(
        avatar: AssetPath<'static>,
        reply: AtlasPaths,
        failure: AtlasPaths,
        compaction: AtlasPaths,
        tools: AtlasPaths,
        reconnect: AtlasPaths,
    ) -> Self {
        Self {
            avatar,
            atlases: [reply, failure, compaction, tools, reconnect],
        }
    }
}

impl Plugin for AssistantAnimationPlugin {
    fn build(&self, app: &mut App) {
        let avatar = self.avatar.clone();
        let atlases = self.atlases.clone();
        app.init_asset::<AssistantAnimation>()
            .init_asset_loader::<AssistantAnimationLoader>()
            .init_resource::<AssistantAssets>()
            .add_systems(
                Startup,
                move |server: Res<AssetServer>,
                      mut assets: ResMut<AssistantAssets>,
                      mut commands: Commands| {
                    assets.avatar = server.load(avatar.clone());
                    let [reply, failure, compaction, tools, reconnect] = &atlases;
                    let source = |(atlas, manifest): &AtlasPaths, motions| AtlasSource {
                        atlas: server
                            .load_builder()
                            .with_settings(|settings: &mut ImageLoaderSettings| {
                                settings.asset_usage = RenderAssetUsages::RENDER_WORLD;
                            })
                            .load(atlas.clone()),
                        manifest: server.load(manifest.clone()),
                        motions,
                    };
                    commands.insert_resource(AssistantSources([
                        source(reply, REPLY_MOTIONS),
                        source(failure, FAILURE_MOTIONS),
                        source(compaction, COMPACTION_MOTIONS),
                        source(tools, TOOL_MOTIONS),
                        source(reconnect, RECONNECT_MOTIONS),
                    ]));
                },
            )
            .add_systems(PostUpdate, prepare_avatar.after(AssetEventSystems))
            .add_systems(Update, prepare);
    }
}

fn prepare_avatar(
    assets: Res<AssistantAssets>,
    mut images: ResMut<Assets<Image>>,
    mut events: MessageReader<AssetEvent<Image>>,
) {
    let avatar = assets.avatar.id();
    if !events
        .read()
        .any(|event| event.is_added(avatar) || event.is_modified(avatar))
    {
        return;
    }
    // Render extraction reads the prepared image from the asset change already emitted this frame.
    if let Some(image) = images.get_mut_untracked(avatar)
        && image.texture_descriptor.mip_level_count == 1
    {
        add_avatar_mipmaps(image);
    }
}

fn add_avatar_mipmaps(image: &mut Image) {
    let size = image.size();
    assert_eq!(
        image.texture_descriptor.format,
        TextureFormat::Rgba8UnormSrgb
    );
    let data = image
        .data
        .as_mut()
        .unwrap_or_else(|| panic!("Assistant avatar has no pixel data"));
    // Filter in linear light with premultiplied alpha to preserve the transparent silhouette.
    let pixels = data
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|&[r, g, b, a]| {
            let color = LinearRgba::from(Srgba::rgba_u8(r, g, b, a));
            let alpha = color.alpha;
            [
                color.red * alpha,
                color.green * alpha,
                color.blue * alpha,
                alpha,
            ]
        })
        .collect();
    let source = Rgba32FImage::from_raw(size.x, size.y, pixels)
        .unwrap_or_else(|| panic!("Invalid assistant avatar pixel buffer"));
    let mut size = size;
    while size != UVec2::ONE {
        size = (size / 2).max(UVec2::ONE);
        let level = imageops::resize(&source, size.x, size.y, imageops::FilterType::Lanczos3);
        data.extend(level.pixels().flat_map(|pixel| {
            let [red, green, blue, alpha] = pixel.0;
            if alpha <= 0.0 {
                [0; 4]
            } else {
                Srgba::from(LinearRgba::new(
                    red / alpha,
                    green / alpha,
                    blue / alpha,
                    alpha,
                ))
                .to_u8_array()
            }
        }));
        image.texture_descriptor.mip_level_count += 1;
    }
    image.sampler = ImageSampler::linear();
    image.asset_usage = RenderAssetUsages::RENDER_WORLD;
}

fn prepare(
    server: Res<AssetServer>,
    animations: Res<Assets<AssistantAnimation>>,
    images: Res<Assets<Image>>,
    mut layouts: ResMut<Assets<TextureAtlasLayout>>,
    mut assets: ResMut<AssistantAssets>,
    sources: Res<AssistantSources>,
) {
    if assets.ready() {
        return;
    }
    let ids = std::iter::once(assets.avatar.id().untyped()).chain(
        sources
            .0
            .iter()
            .flat_map(|source| [source.atlas.id().untyped(), source.manifest.id().untyped()]),
    );
    for id in ids {
        if let Some(LoadState::Failed(error)) = server.get_load_state(id) {
            panic!("Could not load assistant asset {id:?}: {error}");
        }
    }
    let loaded = sources.0.each_ref().map(|source| {
        Some((
            source,
            animations.get(&source.manifest)?,
            images.get(&source.atlas)?,
        ))
    });
    let (
        [
            Some(replies),
            Some(failure),
            Some(compaction),
            Some(tools),
            Some(reconnect),
        ],
        Some(_),
    ) = (loaded, images.get(&assets.avatar))
    else {
        return;
    };
    for (source, spec, atlas) in [replies, failure, compaction, tools, reconnect] {
        assert_eq!(
            atlas.size(),
            UVec2::new(spec.frame_size * spec.columns, spec.frame_size * spec.rows),
            "Assistant atlas dimensions do not match {:?}",
            source.manifest.id()
        );
        let layout = layouts.add(TextureAtlasLayout::from_grid(
            UVec2::splat(spec.frame_size),
            spec.columns,
            spec.rows,
            None,
            None,
        ));
        assets
            .clips
            .extend(source.motions.iter().map(|&(action, kind)| {
                let playback = if spec.action(kind).repeat {
                    Playback::Loop
                } else {
                    Playback::Once
                };
                let clip = SpriteClip::new(
                    source.atlas.clone(),
                    layout.clone(),
                    spec.frames(kind),
                    playback,
                );
                (action, Arc::new(clip))
            }));
    }
}
