use bevy_app::App;
use bevy_asset::{
    Asset, AssetApp, AssetLoader, AssetPath, LoadContext, embedded_asset, embedded_path, io::Reader,
};
use bevy_reflect::TypePath;
use serde::Deserialize;
use std::{collections::HashMap, io, time::Duration};

#[derive(Asset, TypePath, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssistantAnimation {
    pub frame_size: u32,
    pub columns: u32,
    pub rows: u32,
    fps: u32,
    actions: HashMap<AssistantMotionKind, AssistantMotion>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssistantMotionKind {
    EnterThinking,
    Thinking,
    EnterSpeaking,
    Speaking,
    ReturnThinking,
    Finish,
    Failure,
    Compacting,
    CompactionSuccess,
    CompactionFailure,
}

impl AssistantMotionKind {
    const ALL: [Self; 10] = [
        Self::EnterThinking,
        Self::Thinking,
        Self::EnterSpeaking,
        Self::Speaking,
        Self::ReturnThinking,
        Self::Finish,
        Self::Failure,
        Self::Compacting,
        Self::CompactionSuccess,
        Self::CompactionFailure,
    ];
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssistantMotion {
    pub repeat: bool,
    frames: Vec<(usize, u32)>,
}

impl AssistantAnimation {
    pub fn action(&self, kind: AssistantMotionKind) -> &AssistantMotion {
        &self.actions[&kind]
    }

    pub fn frames(
        &self,
        kind: AssistantMotionKind,
    ) -> impl Iterator<Item = (usize, Duration)> + '_ {
        self.action(kind).frames.iter().map(|&(frame, ticks)| {
            (
                frame,
                Duration::from_secs_f64(f64::from(ticks) / f64::from(self.fps)),
            )
        })
    }

    fn validate(&self) -> io::Result<()> {
        let cells = self
            .columns
            .checked_mul(self.rows)
            .filter(|&size| size > 0 && self.frame_size > 0 && self.fps > 0)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "无效的助手动画图集布局"))?;
        for kind in AssistantMotionKind::ALL {
            let valid = self.actions.get(&kind).is_some_and(|action| {
                !action.frames.is_empty()
                    && action
                        .frames
                        .iter()
                        .all(|&(frame, ticks)| frame < cells as usize && ticks > 0)
            });
            if !valid {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("无效的助手动画动作 {kind:?}"),
                ));
            }
        }
        Ok(())
    }
}

#[derive(Default, TypePath)]
struct AssistantAnimationLoader;

impl AssetLoader for AssistantAnimationLoader {
    type Asset = AssistantAnimation;
    type Settings = ();
    type Error = io::Error;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        _: &mut LoadContext<'_>,
    ) -> io::Result<Self::Asset> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        let asset: AssistantAnimation = serde_json::from_slice(&bytes)?;
        asset.validate()?;
        Ok(asset)
    }

    fn extensions(&self) -> &[&str] {
        &["assistant-animation"]
    }
}

pub(super) fn install(app: &mut App) {
    app.init_asset::<AssistantAnimation>()
        .init_asset_loader::<AssistantAnimationLoader>();
    embedded_asset!(app, "assets/avatars/assistant.png");
    embedded_asset!(app, "assets/assistant/reply-motion.png");
    embedded_asset!(app, "assets/assistant/reply-motion.assistant-animation");
}

pub fn assistant_avatar() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/avatars/assistant.png")).with_source("embedded")
}

pub fn assistant_atlas() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/assistant/reply-motion.png"))
        .with_source("embedded")
}

pub fn assistant_motion() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!(
        "assets/assistant/reply-motion.assistant-animation"
    ))
    .with_source("embedded")
}
