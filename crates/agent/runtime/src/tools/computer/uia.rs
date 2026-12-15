use super::{
    Execution,
    native::{ScriptResult, window_id, with_run},
};
use agentelier_agent_desktop::Target;
use agentelier_agent_desktop::{DesktopError, DesktopResult, TreeOptions};
use rhai::{Dynamic, Engine, ImmutableString, Map, NativeCallContext};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::json;
use std::time::{Duration, Instant};
use uuid::Uuid;

pub(super) fn register(engine: &mut Engine) {
    engine
        .register_fn("uia_desktop_root", desktop_root)
        .register_fn("uia_window_root", window_root)
        .register_fn("uia_control", control)
        .register_fn("uia_focused", focused)
        .register_fn("uia_at", at)
        .register_fn("uia_navigate", navigate)
        .register_fn("uia_clickable", clickable)
        .register_fn("uia_find_all", query)
        .register_fn("uia_batch", batch)
        .register_fn("uia_diff", diff)
        .register_fn("uia_tree", tree_default)
        .register_fn("uia_tree", tree_options)
        .register_fn("uia_find", find)
        .register_fn("uia_properties", properties)
        .register_fn("uia_list", list)
        .register_fn("uia_value", value)
        .register_fn("uia_text", text)
        .register_fn("uia_table", table)
        .register_fn("uia_window", window)
        .register_fn("uia_subscribe", subscribe)
        .register_fn("uia_events", events)
        .register_fn("uia_unsubscribe", unsubscribe)
        .register_fn("uia_wait", wait)
        .register_fn("uia_snapshot", snapshot)
        .register_fn("uia_snapshot_page", snapshot_page);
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
        Ok(live(
            parse(options).and_then(|options| tree(run, &reference, options)),
        ))
    })
}

fn tree(run: &Execution, reference: &str, options: TreeOptions) -> DesktopResult<impl Serialize> {
    let reference = reference_id(reference)?;
    run.automation(|automation, _| automation.tree(reference, options, interrupted(run)))
}

fn find(ctx: NativeCallContext<'_>, scope: ImmutableString, query: Map) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        Ok(live(run.automation(|automation, _| {
            automation.find(reference_id(&scope)?, parse(query)?, interrupted(run))
        })))
    })
}

fn properties(ctx: NativeCallContext<'_>, reference: ImmutableString) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        Ok(live(run.automation(|automation, _| {
            automation.properties(reference_id(&reference)?, interrupted(run))
        })))
    })
}

fn list(ctx: NativeCallContext<'_>, reference: ImmutableString, action: Map) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        Ok(live(run.automation(|automation, _| {
            automation.list(reference_id(&reference)?, parse(action)?, interrupted(run))
        })))
    })
}

fn value(ctx: NativeCallContext<'_>, reference: ImmutableString, action: Map) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        Ok(live(run.automation(|automation, _| {
            automation.value(reference_id(&reference)?, parse(action)?, interrupted(run))
        })))
    })
}

fn text(ctx: NativeCallContext<'_>, reference: ImmutableString, action: Map) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        Ok(live(run.automation(|automation, _| {
            automation.text(reference_id(&reference)?, parse(action)?, interrupted(run))
        })))
    })
}

fn table(ctx: NativeCallContext<'_>, reference: ImmutableString, action: Map) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        Ok(live(run.automation(|automation, _| {
            automation.table(reference_id(&reference)?, parse(action)?, interrupted(run))
        })))
    })
}

fn window(
    ctx: NativeCallContext<'_>,
    reference: ImmutableString,
    action: Map,
) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        Ok(live(run.automation(|automation, _| {
            automation.window(reference_id(&reference)?, parse(action)?, interrupted(run))
        })))
    })
}

fn subscribe(
    ctx: NativeCallContext<'_>,
    scope: ImmutableString,
    options: Map,
) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        Ok(live(run.automation(|automation, _| {
            automation.subscribe(reference_id(&scope)?, parse(options)?, interrupted(run))
        })))
    })
}

fn events(ctx: NativeCallContext<'_>, id: ImmutableString) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        Ok(reported(
            run.automation(|automation, _| automation.events(subscription_id(&id)?)),
            "event",
        ))
    })
}

fn unsubscribe(ctx: NativeCallContext<'_>, id: ImmutableString) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        Ok(live(run.automation(|automation, _| {
            automation.unsubscribe(subscription_id(&id)?)?;
            Ok(json!({"removed": true}))
        })))
    })
}

fn wait(ctx: NativeCallContext<'_>, scope: ImmutableString, mut options: Map) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        let cancel = run.cancel.clone();
        let result = run.automation(|automation, _| {
            let timeout = positive_option(&mut options, "timeout_ms")?;
            let attempts = positive_option(&mut options, "attempts")?;
            let now = Instant::now();
            let deadline = timeout.map_or(run.deadline, |ms| {
                now + Duration::from_millis(ms as u64)
                    .min(run.deadline.saturating_duration_since(now))
            });
            automation.wait(
                reference_id(&scope)?,
                parse(options)?,
                deadline,
                attempts,
                move || cancel.is_cancelled(),
            )
        });
        if let Err(error) = &result
            && matches!(error.code, "uia_wait_timeout" | "uia_wait_cancelled")
        {
            run.print(&error.message);
        }
        Ok(live(result))
    })
}

fn snapshot(ctx: NativeCallContext<'_>, scope: ImmutableString, options: Map) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        Ok(reported(
            run.automation(|automation, _| {
                automation.snapshot(reference_id(&scope)?, parse(options)?, interrupted(run))
            }),
            "snapshot",
        ))
    })
}

fn snapshot_page(
    ctx: NativeCallContext<'_>,
    id: ImmutableString,
    options: Map,
) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        let outcome = run.automation(|automation, _| {
            let id = Uuid::parse_str(&id).map_err(|_| {
                DesktopError::new(
                    "uia_snapshot_unavailable",
                    "Use a snapshot ID from this session.",
                )
            })?;
            automation.snapshot_page(id, parse(options)?, interrupted(run))
        });
        Ok(reported(outcome, "snapshot"))
    })
}

fn subscription_id(id: &str) -> DesktopResult<Uuid> {
    Uuid::parse_str(id).map_err(|_| {
        DesktopError::new(
            "uia_subscription_unavailable",
            "Use a UI Automation subscription ID from this session.",
        )
    })
}

pub(super) fn parse<T: DeserializeOwned>(options: Map) -> DesktopResult<T> {
    rhai::serde::from_dynamic(&Dynamic::from_map(options))
        .map_err(|error| DesktopError::new("invalid_uia_query", error.to_string()))
}

pub(super) fn interrupted(run: &Execution) -> impl Fn() -> bool + Send + 'static {
    let cancel = run.cancel.clone();
    let deadline = run.deadline;
    move || cancel.is_cancelled() || Instant::now() >= deadline
}

pub(super) fn reference_id(reference: &str) -> DesktopResult<Uuid> {
    Uuid::parse_str(reference).map_err(|_| {
        DesktopError::new(
            "uia_reference_unavailable",
            "Use a UI Automation reference from this session.",
        )
    })
}

pub(super) fn live<T: Serialize>(outcome: DesktopResult<T>) -> Map {
    reported(outcome, "live")
}

fn reported<T: Serialize>(outcome: DesktopResult<T>, source: &str) -> Map {
    let value = match outcome {
        Ok(data) => json!({"ok": true, "data": data, "source": source}),
        Err(error) => json!({"ok": false, "error": {"code": error.code, "message": error.message}}),
    };
    rhai::serde::to_dynamic(value)
        .unwrap_or_else(|error| panic!("Unable to serialize the UI Automation result: {error}"))
        .cast::<Map>()
}

fn positive_option(map: &mut Map, key: &str) -> DesktopResult<Option<usize>> {
    map.remove(key)
        .map(|v| {
            v.as_int()
                .ok()
                .filter(|v| *v > 0)
                .map(|v| v as usize)
                .ok_or_else(|| {
                    DesktopError::new(
                        "invalid_uia_query",
                        format!("{key} must be a positive integer."),
                    )
                })
        })
        .transpose()
}

fn control(ctx: NativeCallContext<'_>, id: ImmutableString, options: Map) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        Ok(live(run.automation(|a, _| {
            a.control(reference_id(&id)?, parse(options)?, interrupted(run))
        })))
    })
}

fn target(ctx: NativeCallContext<'_>, t: DesktopResult<Target>) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        Ok(live(run.automation(|a, _| a.target(t?, interrupted(run)))))
    })
}

fn focused(ctx: NativeCallContext<'_>) -> ScriptResult<Map> {
    target(ctx, Ok(Target::Focus))
}

fn at(ctx: NativeCallContext<'_>, x: i64, y: i64) -> ScriptResult<Map> {
    let t = super::mouse::coordinate(x)
        .and_then(|x| Ok(Target::Point(x, super::mouse::coordinate(y)?)));
    target(ctx, t)
}

fn navigate(
    ctx: NativeCallContext<'_>,
    id: ImmutableString,
    direction: ImmutableString,
) -> ScriptResult<Map> {
    target(
        ctx,
        reference_id(&id).map(|id| Target::Relative(id, direction.to_string())),
    )
}

pub(super) fn hit_point(run: &Execution, id: &str) -> DesktopResult<(i32, i32)> {
    run.automation(|a, _| a.clickable(reference_id(id)?, interrupted(run)))
}

fn clickable(ctx: NativeCallContext<'_>, id: ImmutableString) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        Ok(live(hit_point(run, &id).map(|(x, y)| json!({"x":x,"y":y}))))
    })
}

fn query(ctx: NativeCallContext<'_>, id: ImmutableString, options: Map) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        Ok(live(run.automation(|a, _| {
            a.query(reference_id(&id)?, parse(options)?, interrupted(run))
        })))
    })
}

fn batch(ctx: NativeCallContext<'_>, ids: rhai::Array) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        Ok(live(run.automation(|a, _| {
            let ids = ids
                .into_iter()
                .map(|i| {
                    reference_id(
                        i.as_immutable_string_ref()
                            .map_err(|_| {
                                DesktopError::new(
                                    "invalid_uia_query",
                                    "Use an array of control references.",
                                )
                            })?
                            .as_str(),
                    )
                })
                .collect::<DesktopResult<Vec<_>>>()?;
            a.batch(ids, interrupted(run))
        })))
    })
}

fn diff(
    ctx: NativeCallContext<'_>,
    before: ImmutableString,
    after: ImmutableString,
) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        Ok(reported(
            run.automation(|a, _| a.diff(reference_id(&before)?, reference_id(&after)?)),
            "snapshot",
        ))
    })
}
