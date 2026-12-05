use agentelier_ui_assets::{
    AssistantAnimation, AssistantMotionKind as Motion, assistant_atlas, assistant_avatar,
    assistant_motion,
};
use agentelier_ui_chat::{ReplyAction, ReplyAssets};
use agentelier_ui_shell::sprite_animation::{Playback, SpriteClip};
use bevy::{asset::LoadState, prelude::*};
use std::sync::Arc;

const MOTIONS: [(ReplyAction, Motion); 10] = [
    (ReplyAction::EnterThinking, Motion::EnterThinking),
    (ReplyAction::Thinking, Motion::Thinking),
    (ReplyAction::EnterSpeaking, Motion::EnterSpeaking),
    (ReplyAction::Speaking, Motion::Speaking),
    (ReplyAction::ReturnThinking, Motion::ReturnThinking),
    (ReplyAction::Finish, Motion::Finish),
    (ReplyAction::Failure, Motion::Failure),
    (ReplyAction::Compacting, Motion::Compacting),
    (ReplyAction::CompactionSuccess, Motion::CompactionSuccess),
    (ReplyAction::CompactionFailure, Motion::CompactionFailure),
];

#[derive(Resource)]
struct AssistantSources {
    atlas: Handle<Image>,
    manifest: Handle<AssistantAnimation>,
}

pub(crate) fn install(app: &mut App) {
    app.add_systems(Startup, load).add_systems(Update, prepare);
}

fn load(server: Res<AssetServer>, mut commands: Commands) {
    commands.insert_resource(ReplyAssets {
        avatar: server.load(assistant_avatar()),
        ..default()
    });
    commands.insert_resource(AssistantSources {
        atlas: server.load(assistant_atlas()),
        manifest: server.load(assistant_motion()),
    });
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
    for id in [
        assets.avatar.id().untyped(),
        sources.atlas.id().untyped(),
        sources.manifest.id().untyped(),
    ] {
        if let Some(LoadState::Failed(error)) = server.get_load_state(id) {
            panic!("Could not load assistant asset {id:?}: {error}");
        }
    }
    let (Some(spec), Some(atlas), Some(_)) = (
        animations.get(&sources.manifest),
        images.get(&sources.atlas),
        images.get(&assets.avatar),
    ) else {
        return;
    };
    assert_eq!(
        atlas.size(),
        UVec2::new(spec.frame_size * spec.columns, spec.frame_size * spec.rows)
    );
    let layout = layouts.add(TextureAtlasLayout::from_grid(
        UVec2::splat(spec.frame_size),
        spec.columns,
        spec.rows,
        None,
        None,
    ));
    assets.clips = MOTIONS
        .into_iter()
        .map(|(action, kind)| {
            let playback = if spec.action(kind).repeat {
                Playback::Loop
            } else {
                Playback::Once
            };
            let clip = SpriteClip::new(
                sources.atlas.clone(),
                layout.clone(),
                spec.frames(kind),
                playback,
            );
            (action, Arc::new(clip))
        })
        .collect();
}
