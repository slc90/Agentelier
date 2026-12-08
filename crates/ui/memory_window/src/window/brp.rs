use super::{Browser, MemoryWindow, close, open, root, select};
use agentelier_ui_runtime::brp::{
    BrpEntity, BrpError, Request, register_close_button, register_method, track_named_entities,
};
use bevy::prelude::*;
use bevy_widgetry::window::widgetry_window_target;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const SCOPE: &str = "memory";

pub(super) fn install(app: &mut App) {
    if !app.is_plugin_added::<agentelier_ui_runtime::brp::BrpRegistrationPlugin>() {
        return;
    }
    track_named_entities(
        app,
        SCOPE,
        &[
            ("MemoryWindow", "window.root"),
            ("MemoryBrowser", "browser"),
            ("MemoryTopics", "topics"),
            ("MemoryArticle", "article"),
            ("MemoryNavigationScroll", "topics.scroll"),
            ("MemoryArticleScroll", "article.scroll"),
            ("MemoryTopicTitle", "topic.title"),
            ("MemoryTopicSummary", "topic.summary"),
            ("MemoryEntries", "entries"),
            ("MemoryEmpty", "empty"),
            ("MemoryError", "error"),
        ],
    );
    app.add_systems(Last, track_window);
    register_method(
        app,
        "memory_window_open",
        "Open or focus the read-only long-term memory window.",
        open_view,
    );
    register_method(
        app,
        "memory_window_close",
        "Close the long-term memory window.",
        close_view,
    );
    register_method(
        app,
        "memory_window_select_topic",
        "Select a visible topic by its stable ID.",
        select_view,
    );
    register_method(
        app,
        "memory_window_state",
        "Read the current memory window selection and available topic IDs.",
        state,
    );
}

pub(super) fn topic_address(id: &str) -> BrpEntity {
    BrpEntity::new(SCOPE, format!("topic/{id}"))
}

pub(super) fn entry_address(id: String) -> BrpEntity {
    BrpEntity::new(SCOPE, format!("entry/{id}"))
}

fn track_window(roots: Query<Entity, Added<MemoryWindow>>, mut commands: Commands) {
    for root in &roots {
        commands.queue(move |world: &mut World| {
            let native = widgetry_window_target(world, root)
                .unwrap_or_else(|| panic!("Long-term memory window has no native target"));
            world
                .entity_mut(native)
                .insert(BrpEntity::new(SCOPE, "window.native"));
            register_close_button(world, root, SCOPE);
        });
    }
}

fn open_view(In(params): Request, world: &mut World) -> Result<bool, BrpError> {
    params?;
    Ok(open(world))
}

fn close_view(In(params): Request, world: &mut World) -> Result<bool, BrpError> {
    params?;
    Ok(root(world).is_some_and(|root| close(world, root)))
}

#[derive(Deserialize, JsonSchema)]
struct SelectTopic {
    id: String,
}

fn select_view(In(params): Request<SelectTopic>, world: &mut World) -> Result<bool, BrpError> {
    Ok(select(world, &params?.id))
}

#[derive(Serialize, JsonSchema)]
struct View {
    selected: Option<String>,
    topics: Vec<String>,
}

fn state(In(params): Request, browser: Query<&Browser>) -> Result<Option<View>, BrpError> {
    params?;
    Ok(browser.single().ok().map(|browser| {
        let topics = browser
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.as_ref().ok())
            .map(|wiki| wiki.topics.keys().cloned().collect())
            .unwrap_or_default();
        View {
            selected: browser.selected.clone(),
            topics,
        }
    }))
}
