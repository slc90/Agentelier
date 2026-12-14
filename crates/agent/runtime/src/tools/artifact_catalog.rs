use schemars::{JsonSchema, generate::SchemaSettings};
use serde_json::{Value, json};
use std::sync::LazyLock;

static COMPOSITION: LazyLock<Value> = LazyLock::new(super::reply_artifacts::catalog_entry);

pub(super) fn controls() -> Value {
    json!({ "controls": [
        super::sliders::catalog_entry(),
        &*COMPOSITION,
    ] })
}

pub(super) fn section(topic: &str) -> Result<Value, String> {
    if topic == "slider" {
        return Ok(super::sliders::catalog_entry());
    }
    let sections = COMPOSITION
        .as_object()
        .unwrap_or_else(|| panic!("Invalid artifact catalog entry"));
    if topic == "index" {
        return Ok(json!(
            std::iter::once("slider")
                .chain(sections.keys().map(String::as_str))
                .collect::<Vec<_>>()
        ));
    }
    sections
        .get(topic)
        .cloned()
        .ok_or_else(|| "未知控件主题，请用 artifact_catalog(\"index\") 查询。".to_owned())
}

pub(super) fn parameters<T: JsonSchema>() -> Value {
    let settings = SchemaSettings::default().with(|settings| {
        settings.inline_subschemas = true;
        settings.meta_schema = None;
    });
    let mut schema = settings.into_generator().into_root_schema_for::<T>();
    schema.remove("title");
    schema.to_value()
}
