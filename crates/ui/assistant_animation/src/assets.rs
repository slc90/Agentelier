use crate::manifest::{
    AssistantAnimation, AssistantAnimationLoader, AssistantMotionKind as Motion,
};
use agentelier_ui_sprite_animation::{Playback, SpriteClip};
use bevy::{
    asset::{AssetPath, LoadState},
    prelude::*,
};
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
                        atlas: server.load(atlas.clone()),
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
            .add_systems(Update, prepare);
    }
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
