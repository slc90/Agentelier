use agentelier_ui_sprite_animation::SpriteClip;
use bevy::prelude::*;
use std::{collections::HashMap, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AssistantAction {
    EnterThinking,
    Thinking,
    EnterSpeaking,
    Speaking,
    ReturnThinking,
    Finish,
    Failure,
    Compacting,
    CompactionSuccess,
    CompactionScatter,
}

#[derive(Resource, Default)]
pub struct AssistantAssets {
    pub avatar: Handle<Image>,
    pub clips: HashMap<AssistantAction, Arc<SpriteClip>>,
}
