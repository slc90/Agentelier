use super::{ToolDefinition, ToolResult};
use agentelier_agent_session_store::{
    ArtifactId, ReplyArtifactUpdate, SliderUpdate, TaskExecution, TaskOrigin, TaskResources,
};
use rhai::{Dynamic, Engine, EvalAltResult, ImmutableString, Map, Position};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::{runtime::Handle, sync::oneshot};
use tokio_util::sync::CancellationToken;

pub enum WorldOperation {
    UpdateSlider {
        artifact: ArtifactId,
        expected_version: u32,
        update: Box<SliderUpdate>,
    },
    SliderValue {
        artifact: ArtifactId,
    },
    ReplyArtifactState {
        artifact: ArtifactId,
    },
    UpdateReplyArtifact {
        artifact: ArtifactId,
        expected_version: u32,
        update: Box<ReplyArtifactUpdate>,
    },
    Entities(Value),
    Component {
        entity: u64,
        path: String,
    },
    Resource(String),
    ComponentTypes,
    ResourceTypes,
}

pub struct WorldRequest {
    pub origin: TaskOrigin,
    pub operation: WorldOperation,
    pub reply: WorldReply,
}

pub type WorldReply = oneshot::Sender<Result<Value, String>>;

pub(super) type Dispatch = Arc<dyn Fn(WorldRequest) + Send + Sync>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    script: String,
}

pub(super) fn definition(dispatch: Dispatch) -> ToolDefinition {
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": "world_execute", "async": true, "strict": false,
            "description": concat!(
                "Run a Rhai script with read-only access to the public Agentelier ECS World. Interactive artifact UI is accessed through its session-scoped functions. ",
                "component_types() and resource_types() list registered reflected types by full path. ",
                "entities(#{components: [path], with: [], without: []}) returns rows containing entity IDs and a components map. Query fields may be omitted. ",
                "component(entity, path) and resource(path) return individual values. Results are Rhai arrays, maps, scalars or (). Each read runs on the app thread at the time of the request. ",
                "When the user asks about the value of a slider already in the conversation, call slider_value(artifact_id) using the art_... ID in the original marker. ",
                "The ID must belong to this conversation. The result includes version, effective value, selected_value and source (live or saved). Saved uses the initial value before the first save. ",
                "For a composed reply artifact, call reply_artifact_state(artifact_id) with the ID from its original marker. The result includes version, current input, effective parameters and elapsed playback time from this conversation. ",
                "When asked to edit an existing composed artifact, call update_reply_artifact(artifact_id, expected_version, update). Use the version from reply_artifact_state and the update schema in artifact_catalog. Keep the existing reply marker. ",
                "Call artifact_catalog() to discover the native controls available for interactive replies and their composition rules. Keep actions close to the results they change. ",
                "Entity example: let path = \"bevy_ecs::name::Name\"; let rows = entities(#{components: [path]}); if rows.is_empty() { () } else { component(rows[0].entity, path) }"
            ),
            "parameters": {"type": "object", "required": ["script"], "additionalProperties": false,
                "properties": {"script": {"type": "string", "description": "Rhai source returning the value to include in this turn's tool result."}}}
        }),
        run: Arc::new(move |invocation, cancel, _destination| {
            let dispatch = Arc::clone(&dispatch);
            Box::pin(async move {
                tokio::task::spawn_blocking(move || {
                    let outcome = serde_json::from_str::<Arguments>(&invocation.arguments)
                        .map_err(|error| error.to_string())
                        .and_then(|args| {
                            evaluate(&args.script, invocation.task.origin, dispatch, &cancel)
                        });
                    let (execution, text) = match outcome {
                        Ok(result) => (TaskExecution::Succeeded, json!({"result": result})),
                        Err(_) if cancel.is_cancelled() => (
                            TaskExecution::Cancelled,
                            json!({"error": "World 查询已取消。"}),
                        ),
                        Err(error) => (TaskExecution::Failed, json!({"error": error})),
                    };
                    ToolResult {
                        execution,
                        text: text.to_string(),
                        resources: TaskResources::None,
                        attachments: Vec::new(),
                    }
                })
                .await
                .unwrap_or_else(|error| panic!("World script worker failed: {error}"))
            })
        }),
    }
}

fn evaluate(
    source: &str,
    origin: TaskOrigin,
    dispatch: Dispatch,
    cancel: &CancellationToken,
) -> Result<Value, String> {
    let handle = Handle::current();
    let cancellation = cancel.clone();
    let request = Arc::new(move |query| {
        let result = handle
            .block_on(send_request(
                &dispatch,
                origin.clone(),
                query,
                &cancellation,
            ))
            .map_err(script_error)?;
        rhai::serde::to_dynamic(result).map_err(|error| script_error(error.to_string()))
    });
    let mut engine = Engine::new();
    let max_operations = 100_000;
    let cancellation = cancel.clone();
    engine
        .set_max_operations(max_operations)
        .on_progress(move |_| {
            cancellation
                .is_cancelled()
                .then(|| "World 查询已取消".into())
        });

    let entities = Arc::clone(&request);
    engine.register_fn("entities", move |spec: Map| {
        let spec = rhai::serde::from_dynamic(&Dynamic::from(spec))
            .map_err(|error| script_error(error.to_string()))?;
        entities(WorldOperation::Entities(spec))
    });
    let component = Arc::clone(&request);
    engine.register_fn(
        "component",
        move |entity: rhai::INT, path: ImmutableString| {
            let entity = u64::try_from(entity).map_err(|error| script_error(error.to_string()))?;
            component(WorldOperation::Component {
                entity,
                path: path.into_owned(),
            })
        },
    );
    let resource = Arc::clone(&request);
    engine.register_fn("resource", move |path: ImmutableString| {
        resource(WorldOperation::Resource(path.into_owned()))
    });
    let component_types = Arc::clone(&request);
    engine.register_fn("component_types", move || {
        component_types(WorldOperation::ComponentTypes)
    });
    let resource_types = Arc::clone(&request);
    engine.register_fn("resource_types", move || {
        resource_types(WorldOperation::ResourceTypes)
    });
    engine.register_fn("artifact_catalog", || {
        let catalog = super::artifact_catalog::controls();
        rhai::serde::to_dynamic(catalog).map_err(|error| script_error(error.to_string()))
    });
    let slider_value = Arc::clone(&request);
    engine.register_fn("slider_value", move |id: ImmutableString| {
        let artifact = id.parse().map_err(script_error)?;
        slider_value(WorldOperation::SliderValue { artifact })
    });
    engine.register_fn(
        "slider_value",
        |_: ImmutableString, _: ImmutableString| -> Result<Dynamic, Box<EvalAltResult>> {
            Err(script_error(
                "slider_value 只接受产物 ID，查询范围由当前轮次所属会话决定",
            ))
        },
    );
    let reply_artifact_state = Arc::clone(&request);
    engine.register_fn("reply_artifact_state", move |id: ImmutableString| {
        let artifact = id.parse().map_err(script_error)?;
        reply_artifact_state(WorldOperation::ReplyArtifactState { artifact })
    });
    engine.register_fn(
        "reply_artifact_state",
        |_: ImmutableString, _: ImmutableString| -> Result<Dynamic, Box<EvalAltResult>> {
            Err(script_error(
                "reply_artifact_state 只接受产物 ID，查询范围由当前轮次所属会话决定",
            ))
        },
    );
    engine.register_fn(
        "update_reply_artifact",
        move |id: ImmutableString, version: rhai::INT, update: Map| {
            let artifact = id.parse().map_err(script_error)?;
            let expected_version = u32::try_from(version)
                .ok()
                .filter(|version| *version != 0)
                .ok_or_else(|| script_error("交互产物的预期版本必须是有效的正整数"))?;
            let update = rhai::serde::from_dynamic(&Dynamic::from(update))
                .map_err(|error| script_error(error.to_string()))?;
            request(WorldOperation::UpdateReplyArtifact {
                artifact,
                expected_version,
                update: Box::new(update),
            })
        },
    );

    let ast = engine
        .compile(source)
        .map_err(|error| format!("Rhai 语法错误：{error}"))?;
    let output = engine
        .eval_ast::<Dynamic>(&ast)
        .map_err(|error| format!("Rhai World 脚本执行失败：{error}"))?;
    rhai::serde::from_dynamic(&output)
        .map_err(|error| format!("脚本结果无法转换为工具数据：{error}"))
}

pub(super) async fn send_request(
    dispatch: &Dispatch,
    origin: TaskOrigin,
    operation: WorldOperation,
    cancel: &CancellationToken,
) -> Result<Value, String> {
    if cancel.is_cancelled() {
        return Err("World 请求已取消".to_owned());
    }
    let (reply, result) = oneshot::channel();
    dispatch(WorldRequest {
        origin,
        operation,
        reply,
    });
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err("World 请求已取消".to_owned()),
        result = result => result.map_err(|_| "应用已关闭 World 请求入口".to_owned())?,
    }
}

fn script_error(reason: impl Into<String>) -> Box<EvalAltResult> {
    Box::new(EvalAltResult::ErrorRuntime(
        reason.into().into(),
        Position::NONE,
    ))
}
