use crate::AgentHost;
use agentelier_bridge_connection::{
    ArtifactId, ChatEvent, ConnectionEvent, SessionId, SliderUpdate, SliderVersion, WorldOperation,
    WorldRequest,
};
use bevy::prelude::*;
use bevy_remote::builtin_methods::{
    process_remote_get_components_request, process_remote_get_resources_request,
    process_remote_list_components_request, process_remote_list_resources_request,
    process_remote_query_request,
};
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Component, Default, Clone, Copy)]
pub struct InteractiveArtifactRoot;

#[derive(Component, Clone, Copy)]
pub struct MountedSlider {
    pub key: SliderVersion,
    pub selected_value: f64,
    pub effective_value: f64,
}

pub(super) fn receive(request: WorldRequest, world: &mut World) {
    if request.reply.is_closed() {
        return;
    }
    let result = if world.resource::<AgentHost>().is_closing() {
        Err("应用正在退出，World 查询入口已关闭".to_owned())
    } else {
        execute(world, request.origin.session, request.operation)
    };
    drop(request.reply.send(result));
}

fn execute(
    world: &mut World,
    origin: SessionId,
    operation: WorldOperation,
) -> Result<Value, String> {
    let result = match operation {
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
