use crate::AgentHost;
use agentelier_bridge_connection::{
    ArtifactId, ChatEvent, ConnectionEvent, ReplyArtifactState, ReplyArtifactValues,
    ReplyArtifactVersion, SessionId, SliderUpdate, SliderVersion, WorldOperation, WorldRequest,
};
use bevy::{prelude::*, tasks::IoTaskPool};
use bevy_remote::builtin_methods::{
    process_remote_get_components_request, process_remote_get_resources_request,
    process_remote_list_components_request, process_remote_list_resources_request,
    process_remote_query_request,
};
use serde_json::{Value, json};
use std::sync::Arc;

pub(super) mod revisions;

#[derive(Component, Default, Clone, Copy)]
pub struct InteractiveArtifactRoot;

#[derive(Component, Clone, Copy)]
pub struct MountedSlider {
    pub key: SliderVersion,
    pub selected_value: f64,
    pub effective_value: f64,
}

#[derive(Component)]
pub struct MountedReplyArtifact {
    pub version: ReplyArtifactVersion,
    pub selected: ReplyArtifactValues,
    pub effective: ReplyArtifactState,
}

#[derive(Resource)]
pub struct ReplyArtifactView {
    /// Resolves the version visible in the transcript for the requesting session.
    pub version: fn(&World, SessionId, ArtifactId) -> Option<u32>,
}

pub(super) fn receive(request: WorldRequest, world: &mut World) {
    if request.reply.is_closed() {
        return;
    }
    if world.resource::<AgentHost>().is_closing() {
        drop(
            request
                .reply
                .send(Err("应用正在退出，World 查询入口已关闭".to_owned())),
        );
        return;
    }
    let session = request.origin.session;
    match request.operation {
        WorldOperation::ReplyArtifactState { artifact } => {
            if let Some(result) = mounted_reply_artifact_state(world, session, artifact) {
                drop(request.reply.send(Ok(result)));
                return;
            }
            let store = Arc::clone(world.resource::<AgentHost>().session_store());
            IoTaskPool::get()
                .spawn(async move {
                    if request.reply.is_closed() {
                        return;
                    }
                    let state = store
                        .reply_artifact_state(session, artifact)
                        .map_err(|error| format!("无法读取已保存的交互产物：{error}"))
                        .and_then(|result| {
                            result.ok_or_else(|| "所属会话没有该组合产物".to_owned())
                        })
                        .map(|(version, state)| {
                            let version = ReplyArtifactVersion {
                                session,
                                artifact,
                                version,
                            };
                            reply_state(version, &state.values, &state, "saved")
                        });
                    drop(request.reply.send(state));
                })
                .detach();
        }
        WorldOperation::UpdateReplyArtifact {
            artifact,
            expected_version,
            update,
        } => {
            let version = ReplyArtifactVersion {
                session,
                artifact,
                version: expected_version,
            };
            revisions::start(world, version, *update, request.reply);
        }
        operation => drop(request.reply.send(execute(world, session, operation))),
    }
}

fn execute(
    world: &mut World,
    origin: SessionId,
    operation: WorldOperation,
) -> Result<Value, String> {
    let result = match operation {
        WorldOperation::ReplyArtifactState { .. } | WorldOperation::UpdateReplyArtifact { .. } => {
            panic!("Reply artifact operations use the scoped artifact dispatcher");
        }
        WorldOperation::SliderValue { artifact } => {
            return slider_value(world, origin, artifact);
        }
        WorldOperation::UpdateSlider {
            artifact,
            expected_version,
            update,
        } => {
            let target = SliderVersion {
                session: origin,
                artifact,
                version: expected_version,
            };
            return revise_slider(world, target, *update);
        }
        WorldOperation::Entities(spec) => {
            let spec = spec.as_object().ok_or("实体查询需要一个参数 map")?;
            for field in spec.keys() {
                if !matches!(field.as_str(), "components" | "with" | "without") {
                    return Err(format!("未知实体查询参数 {field}"));
                }
            }
            let components = spec.get("components").cloned().unwrap_or_else(|| json!([]));
            let with = spec.get("with").cloned().unwrap_or_else(|| json!([]));
            let without = spec.get("without").cloned().unwrap_or_else(|| json!([]));
            let mut result = process_remote_query_request(
                In(Some(json!({
                    "data": {"components": components}, "filter": {"with": with, "without": without}, "strict": true
                }))),
                world,
            )
            .map_err(|error| error.message)?;
            let rows = result
                .as_array_mut()
                .unwrap_or_else(|| panic!("World query must return rows"));
            rows.retain(|row| {
                let entity = row["entity"]
                    .as_u64()
                    .and_then(Entity::try_from_bits)
                    .unwrap_or_else(|| panic!("World query row must contain an entity"));
                !is_artifact_entity(world, entity)
            });
            return Ok(result);
        }
        WorldOperation::Component { entity, path } => {
            if Entity::try_from_bits(entity).is_some_and(|entity| is_artifact_entity(world, entity))
            {
                return Err("交互产物的状态只能通过所属会话的产物查询读取".to_owned());
            }
            process_remote_get_components_request(
                In(Some(
                    json!({"entity": entity, "components": [&path], "strict": true}),
                )),
                world,
            )
            .map(|mut result| {
                result
                    .as_object_mut()
                    .and_then(|map| map.remove(&path))
                    .unwrap_or_else(|| panic!("World component response omitted {path}"))
            })
        }
        WorldOperation::Resource(path) => {
            process_remote_get_resources_request(In(Some(json!({"resource": path}))), world).map(
                |mut result| {
                    result
                        .as_object_mut()
                        .and_then(|map| map.remove("value"))
                        .unwrap_or_else(|| panic!("World resource response omitted value"))
                },
            )
        }
        WorldOperation::ComponentTypes => process_remote_list_components_request(In(None), world),
        WorldOperation::ResourceTypes => process_remote_list_resources_request(In(None), world),
    };
    result.map_err(|error| error.message)
}

fn mounted_reply_artifact_state(
    world: &mut World,
    session: SessionId,
    artifact: ArtifactId,
) -> Option<Value> {
    let entity = mounted_reply_artifact(world, session, artifact)?;
    let mount = world.get::<MountedReplyArtifact>(entity)?;
    Some(reply_state(
        mount.version,
        &mount.selected,
        &mount.effective,
        "live",
    ))
}

fn visible_version(world: &World, session: SessionId, artifact: ArtifactId) -> Option<u32> {
    (world.get_resource::<ReplyArtifactView>()?.version)(world, session, artifact)
}

fn mounted_reply_artifact(
    world: &mut World,
    session: SessionId,
    artifact: ArtifactId,
) -> Option<Entity> {
    let version = ReplyArtifactVersion {
        session,
        artifact,
        version: visible_version(world, session, artifact)?,
    };
    world
        .query::<(Entity, &MountedReplyArtifact)>()
        .iter(world)
        .find_map(|(entity, mount)| (mount.version == version).then_some(entity))
}

fn reply_state(
    version: ReplyArtifactVersion,
    selected: &ReplyArtifactValues,
    effective: &ReplyArtifactState,
    source: &str,
) -> Value {
    json!({
        "session": version.session,
        "artifact_id": version.artifact.to_string(),
        "version": version.version,
        "source": source,
        "selected_values": selected,
        "effective_values": effective.values,
        "elapsed_ms": effective.elapsed_ms,
        "camera_views": effective.camera_views,
    })
}

fn is_artifact_entity(world: &World, mut entity: Entity) -> bool {
    loop {
        if world.get::<InteractiveArtifactRoot>(entity).is_some() {
            return true;
        }
        let Some(parent) = world.get::<ChildOf>(entity) else {
            return false;
        };
        entity = parent.parent();
    }
}

fn revise_slider(
    world: &mut World,
    target: SliderVersion,
    update: SliderUpdate,
) -> Result<Value, String> {
    let mounted = mounted_slider(world, target.session, target.artifact)
        .map(|slider| (slider.key.version, slider.effective_value));
    let revision = world
        .resource::<AgentHost>()
        .session_store()
        .revise_slider(target, update, mounted)
        .map_err(|error| error.to_string())?;
    world.write_message(crate::AgentMessage(ConnectionEvent::Chat(
        ChatEvent::SessionUpdated {
            session: Arc::new(revision.session),
        },
    )));
    Ok(json!({
        "session": target.session, "artifact_id": target.artifact.to_string(), "version": revision.version,
        "value": revision.value, "result": revision.result,
    }))
}

fn mounted_slider(
    world: &mut World,
    session: SessionId,
    artifact: ArtifactId,
) -> Option<MountedSlider> {
    world
        .query::<&MountedSlider>()
        .iter(world)
        .find(|slider| slider.key.session == session && slider.key.artifact == artifact)
        .copied()
}

fn slider_value(
    world: &mut World,
    session: SessionId,
    artifact: ArtifactId,
) -> Result<Value, String> {
    let reading = mounted_slider(world, session, artifact);
    let (version, value, selected_value, source) = if let Some(slider) = reading {
        (
            slider.key.version,
            slider.effective_value,
            slider.selected_value,
            "live",
        )
    } else {
        let (version, value) = world
            .resource::<AgentHost>()
            .session_store()
            .slider_value(session, artifact)
            .map_err(|error| format!("无法读取已保存的滑块值：{error}"))?
            .ok_or("所属会话没有该滑块产物")?;
        (version, value, value, "saved")
    };
    Ok(json!({
        "session": session, "artifact_id": artifact.to_string(), "version": version,
        "source": source, "value": value, "selected_value": selected_value,
    }))
}
