#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

use std::{
    env,
    io::{self, Write},
    thread,
    time::{Duration, Instant},
};

use agentelier_agent_companion::{Feed, Inbox};
use serde::Serialize;

const DEFAULT_SECONDS: u64 = 60;
const INTERVAL: Duration = Duration::from_millis(400);

fn usage() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "用法：companion-listen <source> [seconds] [--batches]，秒数为正整数，默认 60 秒",
    )
}

fn emit(out: &mut impl Write, record: &impl Serialize) -> io::Result<()> {
    serde_json::to_writer(&mut *out, record)?;
    out.write_all(b"\n")?;
    out.flush()
}

fn main() -> io::Result<()> {
    let mut args = env::args_os().skip(1).peekable();
    let source = args.next().ok_or_else(usage)?;
    let source = source.to_str().ok_or_else(usage)?;
    let seconds = match args.next_if(|value| value != "--batches") {
        Some(value) => value
            .to_str()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|v| *v > 0)
            .ok_or_else(usage)?,
        None => DEFAULT_SECONDS,
    };
    let mut preview = args
        .next_if(|value| value == "--batches")
        .map(|_| Feed::default());
    if args.next().is_some() {
        return Err(usage());
    }

    let mut inbox = Inbox::open(source)?;
    let mut out = io::stdout().lock();
    let duration = Duration::from_secs(seconds);
    let start = Instant::now();
    loop {
        let events = inbox.poll()?;
        if let Some(feed) = &mut preview {
            feed.receive(events);
            if let Some(signal) = feed.take_local(|_| true) {
                emit(&mut out, &serde_json::json!({"local": signal}))?;
            }
            if let Some(batch) = feed.take_ready() {
                emit(&mut out, &batch)?;
            }
        } else {
            for event in events {
                emit(&mut out, &event)?;
            }
        }
        let remaining = duration.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            return Ok(());
        }
        thread::sleep(INTERVAL.min(remaining));
    }
}
