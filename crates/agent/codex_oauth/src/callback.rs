use super::{AuthorizationError, CALLBACK_PATH};
use std::{io, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::timeout,
};
use url::form_urlencoded;

const CALLBACK_IO_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_REQUEST_BYTES: usize = 8 * 1024;
const MAX_REQUEST_HEADERS: usize = 64;

pub(super) async fn wait_for_code(
    listener: &TcpListener,
    state: &str,
) -> Result<String, AuthorizationError> {
    loop {
        let (mut stream, _) = listener
            .accept()
            .await
            .map_err(|_| AuthorizationError::Listen)?;
        let Ok(Some(target)) = timeout(CALLBACK_IO_TIMEOUT, request_target(&mut stream)).await
        else {
            continue;
        };
        let (path, query) = target.split_once('?').unwrap_or((&target, ""));
        let result = if path == CALLBACK_PATH {
            callback_result(query, state)
        } else {
            Callback::OtherPath
        };
        let (status, body) = match &result {
            Callback::Current(Ok(_)) => (
                "200 OK",
                "Authorization received. Return to Agentelier to see the result.",
            ),
            Callback::Current(Err(_)) | Callback::Unmatched => (
                "400 Bad Request",
                "Authorization could not be accepted. Return to Agentelier to see the result.",
            ),
            Callback::OtherPath => ("404 Not Found", "Not found."),
        };
        // A browser disconnect does not invalidate a callback that has already been accepted.
        drop(timeout(CALLBACK_IO_TIMEOUT, reply(&mut stream, status, body)).await);
        if let Callback::Current(result) = result {
            return result;
        }
    }
}

enum Callback {
    Current(Result<String, AuthorizationError>),
    Unmatched,
    OtherPath,
}

fn callback_result(query: &str, expected_state: &str) -> Callback {
    let params = || form_urlencoded::parse(query.as_bytes());
    let mut states = params()
        .filter(|(key, _)| key == "state")
        .map(|(_, value)| value);
    if states.next().as_deref() != Some(expected_state) || states.next().is_some() {
        return Callback::Unmatched;
    }

    let mut outcome = None;
    for (key, value) in params() {
        let result = match key.as_ref() {
            "code" if !value.is_empty() => Ok(value.into_owned()),
            "error" if value == "access_denied" => Err(AuthorizationError::Denied),
            "error" if !value.is_empty() => Err(AuthorizationError::Provider),
            "code" | "error" => Err(AuthorizationError::InvalidCallback),
            _ => continue,
        };
        if outcome.replace(result).is_some() {
            return Callback::Current(Err(AuthorizationError::InvalidCallback));
        }
    }
    Callback::Current(outcome.unwrap_or(Err(AuthorizationError::InvalidCallback)))
}

async fn request_target(stream: &mut TcpStream) -> Option<String> {
    let mut bytes = [0; MAX_REQUEST_BYTES];
    let mut used = 0;
    loop {
        let read = stream.read(&mut bytes[used..]).await.ok()?;
        if read == 0 {
            return None;
        }
        used += read;
        let mut headers = [httparse::EMPTY_HEADER; MAX_REQUEST_HEADERS];
        let mut request = httparse::Request::new(&mut headers);
        match request.parse(&bytes[..used]) {
            Ok(httparse::Status::Complete(_)) if request.method == Some("GET") => {
                return request.path.map(str::to_owned);
            }
            Ok(httparse::Status::Partial) if used < bytes.len() => {}
            _ => return None,
        }
    }
}

async fn reply(stream: &mut TcpStream, status: &str, body: &str) -> io::Result<()> {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).await
}
