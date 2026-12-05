use agentelier_ui_assets::{
    AssistantAnimation, AssistantMotionKind as Motion, assistant_avatar,
    assistant_compaction_atlas, assistant_compaction_motion, assistant_reply_atlas,
    assistant_reply_motion,
};
use agentelier_ui_chat::{ReplyAction, ReplyAssets};
use agentelier_ui_shell::sprite_animation::{Playback, SpriteClip};
use bevy::{asset::LoadState, prelude::*};
use std::sync::Arc;

const REPLY_MOTIONS: &[(ReplyAction, Motion)] = &[
    (ReplyAction::EnterThinking, Motion::EnterThinking),
    (ReplyAction::Thinking, Motion::Thinking),
    (ReplyAction::EnterSpeaking, Motion::EnterSpeaking),
    (ReplyAction::Speaking, Motion::Speaking),
    (ReplyAction::ReturnThinking, Motion::ReturnThinking),
    (ReplyAction::Finish, Motion::Finish),
    (ReplyAction::Failure, Motion::Failure),
];

const COMPACTION_MOTIONS: &[(ReplyAction, Motion)] = &[
    (ReplyAction::Compacting, Motion::Compacting),
    (ReplyAction::CompactionSuccess, Motion::CompactionSuccess),
    (ReplyAction::CompactionScatter, Motion::CompactionScatter),
];

#[derive(Resource)]
struct AssistantSources([AtlasSource; 2]);

struct AtlasSource {
    atlas: Handle<Image>,
    manifest: Handle<AssistantAnimation>,
    motions: &'static [(ReplyAction, Motion)],
}

pub(crate) fn install(app: &mut App) {
    app.add_systems(Startup, load).add_systems(Update, prepare);
}

fn load(server: Res<AssetServer>, mut commands: Commands) {
    commands.insert_resource(ReplyAssets {
        avatar: server.load(assistant_avatar()),
        ..default()
    });
    commands.insert_resource(AssistantSources([
        AtlasSource {
            atlas: server.load(assistant_reply_atlas()),
            manifest: server.load(assistant_reply_motion()),
            motions: REPLY_MOTIONS,
        },
        AtlasSource {
            atlas: server.load(assistant_compaction_atlas()),
            manifest: server.load(assistant_compaction_motion()),
            motions: COMPACTION_MOTIONS,
        },
    ]));
}

fn prepare(
    server: Res<AssetServer>,
    animations: Res<Assets<AssistantAnimation>>,
    images: Res<Assets<Image>>,
    mut layouts: ResMut<Assets<TextureAtlasLayout>>,
    mut assets: ResMut<ReplyAssets>,
    sources: Res<AssistantSources>,
) {
    if !assets.clips.is_empty() {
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
    let ([Some(replies), Some(compaction)], Some(_)) = (loaded, images.get(&assets.avatar)) else {
        return;
    };
    for (source, spec, atlas) in [replies, compaction] {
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
