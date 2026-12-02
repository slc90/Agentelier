mod entities;
mod file_picker;

use crate::{AgentHost, AppShutdownRequested};
use bevy::{input_focus::InputFocus, prelude::*};
use bevy_brp_extras::{AgentTool, AppAgentToolExt};
use bevy_remote::{BrpResult, RemoteMethodSystemId, RemoteMethods, error_codes};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

pub use bevy_remote::BrpError;
pub use entities::{BrpEntity, register_close_button, track_named_entities};
pub use file_picker::track_file_picker;

pub type Request<T = EmptyParams> = In<Result<T, BrpError>>;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EmptyParams {}

pub struct BrpRegistrationPlugin;

impl Plugin for BrpRegistrationPlugin {
    fn build(&self, app: &mut App) {
        entities::install(app);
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
            "ui_focus",
            "Read the Entity ID holding keyboard focus.",
            focus,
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
}

pub fn register_method<P, R, M>(
    app: &mut App,
    name: &'static str,
    description: &'static str,
    handler: impl IntoSystem<Request<P>, Result<R, BrpError>, M> + 'static,
) where
    P: DeserializeOwned + JsonSchema + 'static,
    R: Serialize + JsonSchema + 'static,
{
    if !app.world().contains_resource::<RemoteMethods>() {
        return;
    }
    let method = format!("agentelier/{name}");
    let system = decode::<P>.pipe(handler).map(encode::<R>);
    let world = app.world_mut();
    let system_id = world.register_system(system);
    let previous = world
        .resource_mut::<RemoteMethods>()
        .insert(&method, RemoteMethodSystemId::Instant(system_id));
    assert!(previous.is_none(), "Duplicate BRP method {method}");
    app.register_agent_tool(
        AgentTool::new(name, method, description)
            .params_schema_for::<P>()
            .result_schema_for::<R>(),
    );
}

pub fn invalid_params(error: impl ToString) -> BrpError {
    BrpError {
        code: error_codes::INVALID_PARAMS,
        message: error.to_string(),
        data: None,
    }
}

fn decode<P: DeserializeOwned>(In(params): In<Option<Value>>) -> Result<P, BrpError> {
    serde_json::from_value(params.unwrap_or_else(|| json!({}))).map_err(invalid_params)
}

fn encode<R: Serialize>(result: Result<R, BrpError>) -> BrpResult {
    serde_json::to_value(result?).map_err(BrpError::internal)
}

#[derive(Serialize, JsonSchema)]
struct FocusState {
    entity: Option<u64>,
}

fn focus(In(params): Request, focus: Res<InputFocus>) -> Result<FocusState, BrpError> {
    params?;
    Ok(FocusState {
        entity: focus.get().map(Entity::to_bits),
    })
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
