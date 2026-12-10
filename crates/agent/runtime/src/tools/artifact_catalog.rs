use schemars::{JsonSchema, generate::SchemaSettings};
use serde_json::{Value, json};

pub(super) fn controls() -> Value {
    json!({ "controls": [
        super::sliders::catalog_entry(),
        super::reply_artifacts::catalog_entry(),
    ] })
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
