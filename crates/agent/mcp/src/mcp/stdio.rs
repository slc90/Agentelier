use super::response::{ResponseFailure, ResponseGuard};
use process_wrap::tokio::{ChildWrapper, CommandWrap, CreationFlags, JobObject, KillOnDrop};
use rmcp::{
    RoleClient,
    model::{ClientJsonRpcMessage, ServerJsonRpcMessage},
    transport::{
        Transport,
        async_rw::{AsyncRwTransport, DEFAULT_MAX_LINE_LENGTH},
    },
};
use std::{io, path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, BufReader, Empty},
    process::{ChildStdin, ChildStdout},
};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

const EXIT_TIMEOUT: Duration = Duration::from_secs(3);

pub(super) struct StdioTransport {
    process: Box<dyn ChildWrapper>,
    writer: AsyncRwTransport<RoleClient, Empty, ChildStdin>,
    reader: BufReader<ChildStdout>,
    line: Vec<u8>,
    guard: ResponseGuard,
}

impl StdioTransport {
    pub(super) fn spawn(command: &Path, args: &[String], guard: ResponseGuard) -> io::Result<Self> {
        let mut process = CommandWrap::with_new(command, |process| {
            process
                .args(args)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
        });
        process
            .wrap(KillOnDrop)
            .wrap(CreationFlags(CREATE_NO_WINDOW.0))
            .wrap(JobObject);
        let mut process = process.spawn()?;
        let stdin = process
            .inner_mut()
            .stdin()
            .take()
            .unwrap_or_else(|| panic!("MCP child must have piped stdin"));
        let stdout = process
            .inner_mut()
            .stdout()
            .take()
            .unwrap_or_else(|| panic!("MCP child must have piped stdout"));
        Ok(Self {
            process,
            writer: AsyncRwTransport::new_client(tokio::io::empty(), stdin),
            reader: BufReader::new(stdout),
            line: Vec::new(),
            guard,
        })
    }
}

impl Transport<RoleClient> for StdioTransport {
    type Error = io::Error;

    fn send(
        &mut self,
        message: ClientJsonRpcMessage,
    ) -> impl Future<Output = io::Result<()>> + Send + 'static {
        self.writer.send(message)
    }

    async fn receive(&mut self) -> Option<ServerJsonRpcMessage> {
        loop {
            // rmcp may drop the receive future mid-line. Retain the partial bytes and
            // charge them to the same limit the next time the future is polled.
            let remaining = DEFAULT_MAX_LINE_LENGTH + 1 - self.line.len();
            let mut reader = (&mut self.reader).take(remaining as u64);
            if let Err(error) = reader.read_until(b'\n', &mut self.line).await {
                tracing::error!(%error, "读取 MCP 子进程输出失败");
                return None;
            }
            if self.line.is_empty() {
                return None;
            }
            if self.line.pop() != Some(b'\n') {
                self.guard
                    .reject(if self.line.len() >= DEFAULT_MAX_LINE_LENGTH {
                        ResponseFailure::TooLarge
                    } else {
                        ResponseFailure::Malformed
                    });
                return None;
            }
            let line = self
                .line
                .strip_prefix("\u{feff}".as_bytes())
                .unwrap_or(&self.line);
            if line.is_empty() || line == b"\r" {
                self.line.clear();
                continue;
            }
            let message = serde_json::from_slice(line);
            self.line.clear();
            match message {
                Ok(message) => return Some(message),
                Err(_) => {
                    self.guard.reject(ResponseFailure::Malformed);
                    return None;
                }
            }
        }
    }

    async fn close(&mut self) -> io::Result<()> {
        self.writer.close().await?;
        match tokio::time::timeout(EXIT_TIMEOUT, self.process.wait()).await {
            Ok(status) => status.map(|_| ()),
            Err(_) => Box::into_pin(self.process.kill()).await,
        }
    }
}
