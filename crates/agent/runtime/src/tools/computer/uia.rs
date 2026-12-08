use super::{
    Execution,
    native::{ScriptResult, window_id, with_run},
};
use agentelier_agent_desktop::{DesktopError, DesktopResult, TreeOptions};
use rhai::{Dynamic, Engine, ImmutableString, Map, NativeCallContext};
use serde::Serialize;
use serde_json::json;
use std::time::Instant;
use uuid::Uuid;

pub(super) fn register(engine: &mut Engine) {
    engine
        .register_fn("uia_desktop_root", desktop_root)
        .register_fn("uia_window_root", window_root)
        .register_fn("uia_tree", tree_default)
        .register_fn("uia_tree", tree_options);
}

fn desktop_root(ctx: NativeCallContext<'_>) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        Ok(live(
            run.automation(|automation, _| automation.desktop_root()),
        ))
    })
}

fn window_root(ctx: NativeCallContext<'_>, id: ImmutableString) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        Ok(live(run.automation(|automation, windows| {
            automation.window_root(windows.identity(window_id(&id)?)?)
        })))
    })
}

fn tree_default(ctx: NativeCallContext<'_>, reference: ImmutableString) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        Ok(live(tree(run, &reference, TreeOptions::default())))
    })
}

fn tree_options(
    ctx: NativeCallContext<'_>,
    reference: ImmutableString,
    options: Map,
) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        let parsed = rhai::serde::from_dynamic(&Dynamic::from_map(options))
            .map_err(|error| DesktopError::new("invalid_uia_query", error.to_string()));
        Ok(live(
            parsed.and_then(|options| tree(run, &reference, options)),
        ))
    })
}

fn tree(run: &Execution, reference: &str, options: TreeOptions) -> DesktopResult<impl Serialize> {
    let reference = reference_id(reference)?;
    let cancel = run.cancel.clone();
    let deadline = run.deadline;
    run.automation(|automation, _| {
        automation.tree(reference, options, move || {
            cancel.is_cancelled() || Instant::now() >= deadline
        })
    })
}

fn reference_id(reference: &str) -> DesktopResult<Uuid> {
    Uuid::parse_str(reference).map_err(|_| {
        DesktopError::new(
            "uia_reference_unavailable",
            "Use a UI Automation reference from this session.",
        )
    })
}

fn live<T: Serialize>(outcome: DesktopResult<T>) -> Map {
    let value = match outcome {
        Ok(data) => json!({"ok": true, "data": data, "source": "live"}),
        Err(error) => json!({"ok": false, "error": {"code": error.code, "message": error.message}}),
    };
    rhai::serde::to_dynamic(value)
        .unwrap_or_else(|error| panic!("Unable to serialize the UI Automation result: {error}"))
        .cast::<Map>()
}
