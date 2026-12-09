use bevy::{
    asset::{AssetLoader, LoadContext, io::Reader},
    prelude::*,
};
use serde::Deserialize;
use std::{collections::HashMap, io, time::Duration};

#[derive(Asset, TypePath, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AssistantAnimation {
    pub frame_size: u32,
    pub columns: u32,
    pub rows: u32,
    fps: u32,
    actions: HashMap<AssistantMotionKind, AssistantMotion>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum AssistantMotionKind {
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AssistantMotion {
    pub repeat: bool,
    frames: Vec<(usize, u32)>,
}

impl AssistantAnimation {
    pub fn action(&self, kind: AssistantMotionKind) -> &AssistantMotion {
        self.actions
            .get(&kind)
            .unwrap_or_else(|| panic!("Assistant animation manifest is missing {kind:?}"))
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
        if self.actions.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "助手动画描述没有动作",
            ));
        }
        for (kind, action) in &self.actions {
            if action.frames.is_empty()
                || action
                    .frames
                    .iter()
                    .any(|&(frame, ticks)| frame >= cells as usize || ticks == 0)
            {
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
pub(super) struct AssistantAnimationLoader;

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
