mod entities;
mod file_picker;
mod slider;

use bevy::{input_focus::InputFocus, prelude::*};
use bevy_brp_extras::{AgentTool, AppAgentToolExt};
use bevy_remote::{BrpResult, RemoteMethodSystemId, RemoteMethods, error_codes};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

pub use bevy_remote::BrpError;
pub use entities::{
    BrpEntity, register_close_button, register_close_button_at, track_named_entities,
};
pub use file_picker::track_file_picker;

pub type Request<T = EmptyParams> = In<Result<T, BrpError>>;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EmptyParams {}

#[derive(Resource)]
pub struct BackgroundWindows;

#[derive(Component)]
pub struct PendingBackgroundShow;

pub struct BrpRegistrationPlugin;

impl Plugin for BrpRegistrationPlugin {
    fn build(&self, app: &mut App) {
        entities::install(app);
        slider::install(app);
        register_method(
            app,
            "ui_focus",
            "Read the Entity ID holding keyboard focus.",
            focus,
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
