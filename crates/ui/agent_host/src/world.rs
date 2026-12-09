use crate::AgentHost;
use agentelier_bridge_connection::{WorldQuery, WorldRequest};
use bevy::prelude::*;
use bevy_remote::builtin_methods::{
    process_remote_get_components_request, process_remote_get_resources_request,
    process_remote_list_components_request, process_remote_list_resources_request,
    process_remote_query_request,
};
use serde_json::{Value, json};

pub(super) fn receive(request: WorldRequest, world: &mut World) {
    if request.reply.is_closed() {
        return;
    }
    let result = if world.resource::<AgentHost>().is_closing() {
        Err("应用正在退出，World 查询入口已关闭".to_owned())
    } else {
        read(world, request.query)
    };
    drop(request.reply.send(result));
}

fn read(world: &mut World, query: WorldQuery) -> Result<Value, String> {
    let result = match query {
        WorldQuery::Entities(spec) => {
            let spec = spec.as_object().ok_or("实体查询需要一个参数 map")?;
            for field in spec.keys() {
                if !matches!(field.as_str(), "components" | "with" | "without") {
                    return Err(format!("未知实体查询参数 {field}"));
                }
            }
            let components = spec.get("components").cloned().unwrap_or_else(|| json!([]));
            let with = spec.get("with").cloned().unwrap_or_else(|| json!([]));
            let without = spec.get("without").cloned().unwrap_or_else(|| json!([]));
            process_remote_query_request(
                In(Some(json!({
                    "data": {"components": components}, "filter": {"with": with, "without": without}, "strict": true
                }))),
                world,
            )
        }
        WorldQuery::Component { entity, path } => process_remote_get_components_request(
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
        }),
        WorldQuery::Resource(path) => {
            process_remote_get_resources_request(In(Some(json!({"resource": path}))), world).map(
                |mut result| {
                    result
                        .as_object_mut()
                        .and_then(|map| map.remove("value"))
                        .unwrap_or_else(|| panic!("World resource response omitted value"))
                },
            )
        }
        WorldQuery::ComponentTypes => process_remote_list_components_request(In(None), world),
        WorldQuery::ResourceTypes => process_remote_list_resources_request(In(None), world),
    };
    result.map_err(|error| error.message)
}
