use crate::{AgentHost, AppShutdownRequested};
use agentelier_ui_runtime::brp::{BrpError, Request, register_method};
use bevy::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub(crate) fn install(app: &mut App) {
    register_method(
        app,
        "model_defaults",
        "Read the effective model, reasoning effort and Fast setting.",
        model_defaults,
    );
    register_method(
        app,
        "model_directory",
        "Read the shared model directory in service order.",
        model_directory,
    );
    register_method(
        app,
        "agent_state",
        "Read the background Agent's lifecycle state.",
        agent_state,
    );
    register_method(
        app,
        "app_close",
        "Request normal application shutdown, including background cleanup.",
        close_app,
    );
}

fn agent_state(In(params): Request, host: Res<AgentHost>) -> Result<&'static str, BrpError> {
    params?;
    Ok(host.brp_lifecycle())
}

#[derive(Serialize, JsonSchema)]
pub struct SelectionView {
    model: String,
    effort: String,
    fast: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SelectionChange {
    Model(String),
    Effort(String),
    Fast(bool),
}

impl SelectionChange {
    pub fn edit(&self) -> crate::ModelEdit<'_> {
        match self {
            Self::Model(id) => crate::ModelEdit::Model(id),
            Self::Effort(effort) => crate::ModelEdit::Effort(effort),
            Self::Fast(value) => crate::ModelEdit::Fast(*value),
        }
    }
}

impl From<&crate::ModelSelection> for SelectionView {
    fn from(selection: &crate::ModelSelection) -> Self {
        Self {
            model: selection.model.clone(),
            effort: selection.effort.clone(),
            fast: selection.fast,
        }
    }
}

fn model_defaults(
    In(params): Request,
    defaults: Res<crate::ModelDefaults>,
) -> Result<Option<SelectionView>, BrpError> {
    params?;
    Ok(defaults.0.as_ref().map(SelectionView::from))
}

#[derive(Serialize, JsonSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
enum CatalogView {
    WaitingForAccount,
    Loading,
    Ready { models: Vec<ModelView> },
    Failed { reason: String },
}

#[derive(Serialize, JsonSchema)]
struct ModelView {
    id: String,
    efforts: Vec<String>,
    fast: bool,
}

fn model_directory(
    In(params): Request,
    directory: Res<crate::ModelDirectory>,
) -> Result<CatalogView, BrpError> {
    params?;
    Ok(match &*directory {
        crate::ModelDirectory::WaitingForAccount => CatalogView::WaitingForAccount,
        crate::ModelDirectory::Loading => CatalogView::Loading,
        crate::ModelDirectory::Ready(models) => CatalogView::Ready {
            models: models
                .iter()
                .map(|model| ModelView {
                    id: model.id.clone(),
                    efforts: model.efforts.clone(),
                    fast: model.fast,
                })
                .collect(),
        },
        crate::ModelDirectory::Failed(reason) => CatalogView::Failed {
            reason: reason.clone(),
        },
    })
}

fn close_app(
    In(params): Request,
    host: Res<AgentHost>,
    mut requests: MessageWriter<AppShutdownRequested>,
) -> Result<bool, BrpError> {
    params?;
    if host.is_closing() {
        return Ok(false);
    }
    requests.write(AppShutdownRequested::Brp);
    Ok(true)
}
