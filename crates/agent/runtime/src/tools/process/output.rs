use serde_json::{Value, json};
use std::collections::VecDeque;

const PROCESS_BUFFER_BYTES: usize = 1024 * 1024;
const STREAM_HALF_BYTES: usize = PROCESS_BUFFER_BYTES / 4;
const MAX_RESULT_TOKENS: usize = 10_000;

#[derive(Default)]
pub(super) struct OutputBuffer {
    head: Vec<u8>,
    tail: VecDeque<u8>,
    received: usize,
}

impl OutputBuffer {
    pub(super) fn is_empty(&self) -> bool {
        self.received == 0
    }

    pub(super) fn push(&mut self, bytes: &[u8]) {
        self.received = self.received.saturating_add(bytes.len());
        let head_bytes = (STREAM_HALF_BYTES - self.head.len()).min(bytes.len());
        self.head.extend_from_slice(&bytes[..head_bytes]);
        let remainder = &bytes[head_bytes..];
        let recent = &remainder[remainder.len().saturating_sub(STREAM_HALF_BYTES)..];
        let evict = (self.tail.len() + recent.len()).saturating_sub(STREAM_HALF_BYTES);
        self.tail.drain(..evict);
        self.tail.extend(recent);
    }

    fn snapshot(self) -> Output {
        let mut bytes = self.head;
        bytes.extend(self.tail);
        Output {
            received: self.received,
            bytes,
        }
    }
}

struct Output {
    received: usize,
    bytes: Vec<u8>,
}

impl Output {
    fn render(&self, limit: usize) -> (String, usize) {
        let bytes = &self.bytes;
        if bytes.len() <= limit {
            return (
                String::from_utf8_lossy(bytes).into_owned(),
                self.received - bytes.len(),
            );
        }
        let head = limit.div_ceil(2);
        let tail = limit / 2;
        let mut visible = String::from_utf8_lossy(&bytes[..head]).into_owned();
        visible.push_str("\n…\n");
        visible.push_str(&String::from_utf8_lossy(&bytes[bytes.len() - tail..]));
        (visible, self.received - limit)
    }
}

pub(super) fn encode(mut output: Value, stdout: OutputBuffer, stderr: OutputBuffer) -> String {
    let stdout = stdout.snapshot();
    let stderr = stderr.snapshot();
    // Checking serialized UTF-8 bytes also bounds byte-pair tokens and includes escapes.
    let mut budget = MAX_RESULT_TOKENS;
    loop {
        let stdout_limit = stdout
            .bytes
            .len()
            .min(budget - stderr.bytes.len().min(budget / 2));
        let (out, out_omitted) = stdout.render(stdout_limit);
        let (err, err_omitted) = stderr.render(budget - stdout_limit);
        output["stdout"] = json!(out);
        output["stderr"] = json!(err);
        let omitted = out_omitted.saturating_add(err_omitted);
        if omitted != 0 {
            output["omitted_bytes"] = json!(omitted);
        }
        let text = output.to_string();
        if text.len() <= MAX_RESULT_TOKENS {
            return text;
        }
        if budget == 0 {
            return json!({"error": "进程返回数据超过限制", "omitted_bytes": omitted}).to_string();
        }
        budget /= 2;
    }
}
