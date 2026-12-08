use super::{
    Execution,
    native::{ScriptResult, with_run},
};
use agentelier_agent_desktop::{DesktopError, DesktopResult, Key};
use rhai::{Array, Engine, ImmutableString, NativeCallContext};

pub(super) fn register(engine: &mut Engine) {
    engine
        .register_fn("key_down", key_down)
        .register_fn("key_up", key_up)
        .register_fn("key_press", key_press)
        .register_fn("key_combo", key_combo)
        .register_fn("type_text", type_text);
}

fn key_down(ctx: NativeCallContext<'_>, name: ImmutableString) -> ScriptResult<bool> {
    with_run(ctx, |run| run.access.inputs().press_key(Key::named(&name)?))
}

fn key_up(ctx: NativeCallContext<'_>, name: ImmutableString) -> ScriptResult<bool> {
    with_run(ctx, |run| {
        run.access.inputs().release_key(Key::named(&name)?)
    })
}

fn key_press(ctx: NativeCallContext<'_>, name: ImmutableString) -> ScriptResult<()> {
    with_run(ctx, |run| {
        let key = Key::named(&name)?;
        let mut input = run.access.inputs();
        if !input.press_key(key)? {
            return Err(DesktopError::new(
                "input_already_held",
                "The key is already held.",
            ));
        }
        input.release_key(key)?;
        Ok(())
    })
}

fn key_combo(ctx: NativeCallContext<'_>, keys: Array) -> ScriptResult<()> {
    with_run(ctx, |run| {
        let keys = keys
            .into_iter()
            .map(|key| {
                let label = key.try_cast::<ImmutableString>().ok_or_else(|| {
                    DesktopError::new("invalid_key", "Combination keys must be names.")
                })?;
                Key::named(&label)
            })
            .collect::<DesktopResult<Vec<_>>>()?;
        if keys.is_empty() {
            return Err(DesktopError::new(
                "invalid_key_combo",
                "Specify at least one key.",
            ));
        }
        send_combo(run, keys)
    })
}

fn send_combo(run: &Execution, keys: Vec<Key>) -> DesktopResult<()> {
    let mut input = run.access.inputs();
    let mut pressed = Vec::new();
    let result = (|| {
        for key in keys {
            run.ensure_running()?;
            if input.press_key(key)? {
                pressed.push(key);
            }
        }
        Ok(())
    })();
    let mut release_error = None;
    for key in pressed.into_iter().rev() {
        if let Err(error) = input.release_key(key) {
            release_error.get_or_insert(error);
        }
    }
    match release_error {
        Some(error) => Err(error),
        None => result,
    }
}

fn type_text(ctx: NativeCallContext<'_>, text: ImmutableString) -> ScriptResult<()> {
    with_run(ctx, |run| {
        let mut input = run.access.inputs();
        for unit in text.encode_utf16() {
            run.ensure_running()?;
            input.type_unit(unit)?;
        }
        Ok(())
    })
}
