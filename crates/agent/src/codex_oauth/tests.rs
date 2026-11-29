use super::*;
use crate::account::{AccountState, AccountUnavailable, Agent};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs, io,
    os::windows::fs::OpenOptionsExt,
    path::Path,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::{sleep, timeout},
};
use url::form_urlencoded;

const TEST_CODE: &str = "secret-code+&=?/%";
const TEST_SUBJECT: &str = "test-subject";
const TEST_WORKSPACE: &str = "test-workspace";
const TEST_REFRESH: &str = "secret-refresh-token";
const PROVIDER_DETAIL: &str = "secret-provider-detail";
const EXPIRES_IN: u64 = 1800;

pub(crate) static BROWSER_PORTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(crate) fn fixture_credentials() -> CodexCredentials {
    required(validated(fake_tokens(
        TEST_SUBJECT,
        TEST_WORKSPACE,
        now_seconds() + 600,
    )))
}

pub(crate) fn fixture_version(seconds: u64) -> CodexCredentials {
    required(validated(fake_tokens(
        TEST_SUBJECT,
        TEST_WORKSPACE,
        now_seconds() + seconds,
    )))
}

pub(crate) fn expire_saved_fixture(directory: &Path) -> CodexCredentials {
    let path = directory.join("codex-oauth.json");
    let mut record: Value = required(serde_json::from_slice(&required(fs::read(&path))));
    record["tokens"]["expires_at"] = json!(1);
    required(fs::write(path, record.to_string()));
    required(CredentialStore::new(directory.to_owned()).load())
        .unwrap_or_else(|| panic!("Expired fixture was not saved"))
}

#[test]
fn restore_account_including_expired_access_token() {
    let root = required(tempfile::tempdir());
    let directory = root.path().to_owned();
    let agent = Agent::default();
    assert!(agent.restore(None) == AccountState::SignedOut);
    assert!(agent.restore(Some(directory.clone())) == AccountState::SignedOut);
    assert!(
        agent.restore(Some(directory.join("missing")))
            == AccountState::Unavailable(AccountUnavailable::Restore(
                CredentialStoreError::Directory(CredentialDirectoryError::Missing)
            ))
    );
    let credentials = required(validated(fake_tokens(
        TEST_SUBJECT,
        TEST_WORKSPACE,
        now_seconds() + 600,
    )));
    required(CredentialStore::new(directory.clone()).save(&credentials));
    let expected = AccountState::SignedIn(credentials.summary().clone());
    assert!(agent.restore(Some(directory.clone())) == expected);

    let path = directory.join("codex-oauth.json");
    expire_saved_fixture(&directory);
    drop(agent);
    let restarted = Agent::default();
    assert!(restarted.restore(Some(directory.clone())) == expected);
    assert_eq!(
        required(CredentialStore::new(directory.clone()).load()).map(|record| record.expires_at()),
        Some(1)
    );
    required(fs::write(path, b"{}"));
    assert!(
        restarted.restore(Some(directory))
            == AccountState::Unavailable(AccountUnavailable::Restore(
                CredentialStoreError::Invalid
            ))
    );
}

#[tokio::test]
async fn renew_tokens_against_controlled_endpoint() {
    let old = fixture_credentials();
    let replacement = fake_tokens(TEST_SUBJECT, TEST_WORKSPACE, now_seconds() + 1200);
    let server = bind(0).await;
    let endpoint = token_endpoint(&server);
    let body = json!({"access_token": replacement["access_token"], "refresh_token": "rotated"});
    let (result, ()) = tokio::join!(
        old.renew_at(&endpoint, token_client(TOKEN_TIMEOUT).no_proxy()),
        async {
            let (mut stream, form) = read_token_request(&server).await;
            assert_eq!(
                form.get("grant_type").map(String::as_str),
                Some("refresh_token")
            );
            assert_eq!(
                form.get("refresh_token").map(String::as_str),
                Some(TEST_REFRESH)
            );
            assert_eq!(form.get("client_id").map(String::as_str), Some(CLIENT_ID));
            token_reply(&mut stream, "200 OK", "", &body.to_string()).await;
        }
    );
    let renewed = required(result);
    assert!(renewed.summary() == old.summary());
    assert!(Some(renewed.access_token()) == replacement["access_token"].as_str());

    let changed = fake_tokens(TEST_SUBJECT, "another-workspace", now_seconds() + 1200);
    for (status, body, expected) in [
        (
            "401 Unauthorized",
            json!({"error":{"code":"refresh_token_reused"}}),
            RefreshError::Reauthorize,
        ),
        (
            "429 Too Many Requests",
            json!({"error":"temporarily_unavailable"}),
            RefreshError::Rejected(StatusCode::TOO_MANY_REQUESTS),
        ),
        ("200 OK", changed, RefreshError::IdentityChanged),
    ] {
        let (result, ()) = tokio::join!(
            renewed.renew_at(&endpoint, token_client(TOKEN_TIMEOUT).no_proxy()),
            async {
                let (mut stream, form) = read_token_request(&server).await;
                assert_eq!(
                    form.get("refresh_token").map(String::as_str),
                    Some("rotated")
                );
                token_reply(&mut stream, status, "", &body.to_string()).await;
            }
        );
        assert_eq!(result, Err(expected));
    }
}

#[test]
fn credential_directory_and_atomic_replacement() {
    let root = required(tempfile::tempdir());
    let directory = root.path().join("凭据 验证");
    let missing = root.path().join("missing");
    assert_eq!(
        CredentialStore::check_directory(Path::new("relative")),
        Err(CredentialDirectoryError::Relative)
    );
    assert_eq!(
        CredentialStore::check_directory(&missing),
        Err(CredentialDirectoryError::Missing)
    );
    let ordinary_file = root.path().join("file");
    required(fs::write(&ordinary_file, b""));
    assert_eq!(
        CredentialStore::check_directory(&ordinary_file),
        Err(CredentialDirectoryError::NotDirectory)
    );
    required(fs::create_dir(&directory));
    required(CredentialStore::check_directory(&directory));
    assert_eq!(required(fs::read_dir(&directory)).count(), 0);
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    let directory_guard = required(
        fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(&directory),
    );
    assert_eq!(
        CredentialStore::check_directory(&directory),
        Err(CredentialDirectoryError::Inaccessible)
    );
    drop(directory_guard);

    let store = CredentialStore::new(directory.clone());
    let other_writer = CredentialStore::new(directory.clone());
    assert!(required(store.load()).is_none());
    let original = required(validated(fake_tokens(
        TEST_SUBJECT,
        TEST_WORKSPACE,
        now_seconds() + 3600,
    )));
    let next = required(validated(fake_tokens(
        TEST_SUBJECT,
        TEST_WORKSPACE,
        now_seconds() + 7200,
    )));
    let file = directory.join("codex-oauth.json");
    required(store.save(&original));
    assert_eq!(required(other_writer.load()).as_ref(), Some(&original));

    let guard = required(fs::OpenOptions::new().read(true).share_mode(0).open(&file));
    assert_eq!(store.load(), Err(CredentialStoreError::Read));
    assert_eq!(store.save(&next), Err(CredentialStoreError::Write));
    drop(guard);
    assert_eq!(required(store.load()).as_ref(), Some(&original));
    assert!(required(other_writer.replace_if_current(&original, &next)));
    assert!(!required(store.replace_if_current(&original, &original)));
    assert_eq!(required(store.load()).as_ref(), Some(&next));
    let entries: Vec<_> = required(fs::read_dir(&directory))
        .map(|entry| required(entry).file_name())
        .collect();
    assert_eq!(entries, ["codex-oauth.json"]);

    let mut record: Value = required(serde_json::from_slice(&required(fs::read(&file))));
    record["summary"]["identity"]["workspace_id"] = json!("unrelated-workspace");
    required(fs::write(&file, record.to_string()));
    assert_eq!(store.load(), Err(CredentialStoreError::Invalid));
    required(fs::write(&file, b"{"));
    assert_eq!(store.load(), Err(CredentialStoreError::Invalid));
}

#[tokio::test]
async fn browser_authorization_lifecycle() {
    let _ports = BROWSER_PORTS.lock().await;
    let log = Arc::new(Mutex::new(Vec::new()));
    let writer = Arc::clone(&log);
    let _log_guard = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_writer(move || LogWriter(Arc::clone(&writer)))
            .with_max_level(tracing::Level::DEBUG)
            .with_target(false)
            .with_ansi(false)
            .without_time()
            .finish(),
    );

    let normal = required(BrowserAuthorization::start(1).await);
    verify_authorization_url(&normal, PREFERRED_PORT);
    let cancel = CancellationToken::new();
    cancel.cancel();
    assert_eq!(
        normal.complete(&cancel).await,
        Err(AuthorizationError::Cancelled)
    );
    let preferred_port_guard = bind(PREFERRED_PORT).await;
    let old = required(BrowserAuthorization::start(2).await);
    verify_authorization_url(&old, FALLBACK_PORT);
    assert!(matches!(
        BrowserAuthorization::start(3).await,
        Err(AuthorizationError::Listen)
    ));
    let old_state = old.state.clone();
    let old_verifier = old.verifier.clone();
    assert_eq!(
        old.complete(&cancel).await,
        Err(AuthorizationError::Cancelled)
    );
    let current = required(BrowserAuthorization::start(4).await);
    verify_authorization_url(&current, FALLBACK_PORT);
    assert!(current.state != old_state && current.verifier != old_verifier);

    let cancel = CancellationToken::new();
    let server = bind(0).await;
    let token_url = token_endpoint(&server);
    let redirect_uri = current.redirect_uri.clone();
    let current_state = current.state.clone();
    let current_verifier = current.verifier.clone();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(current.verifier.as_bytes()));
    let now = now_seconds();
    let tokens = fake_tokens(TEST_SUBJECT, TEST_WORKSPACE, now + 3600);
    let secrets = [
        tokens["id_token"].as_str().unwrap_or_default().to_owned(),
        tokens["access_token"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        tokens["refresh_token"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
    ];
    let (credentials, (), ()) = tokio::join!(
        current.complete_with(&cancel, &token_url, token_client(TOKEN_TIMEOUT).no_proxy()),
        async {
            assert_reply(FALLBACK_PORT, "/favicon.ico", "404").await;
            let mut stalled =
                required(TcpStream::connect((Ipv4Addr::LOCALHOST, FALLBACK_PORT)).await);
            required(stalled.write_all(b"GET /auth/callback HTTP/1.1\r\n").await);
            let stale = target(&old_state, &[("code", "old-code")]);
            assert_reply(FALLBACK_PORT, &stale, "400").await;
            let ambiguous = target(
                &current_state,
                &[("state", &old_state), ("code", TEST_CODE)],
            );
            assert_reply(FALLBACK_PORT, &ambiguous, "400").await;
            let success = target(&current_state, &[("code", TEST_CODE)]);
            assert_reply(FALLBACK_PORT, &success, "200").await;
        },
        async {
            let (mut stream, form) = read_token_request(&server).await;
            assert!(
                form.get("grant_type")
                    .is_some_and(|value| value == "authorization_code")
            );
            assert!(
                form.get("client_id")
                    .is_some_and(|value| value == CLIENT_ID)
            );
            assert!(form.get("code").is_some_and(|value| value == TEST_CODE));
            assert!(form.get("redirect_uri") == Some(&redirect_uri));
            let verifier = form.get("code_verifier").map_or("", String::as_str);
            assert!(verifier == current_verifier && verifier.len() == 43);
            assert!(URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())) == challenge);
            token_reply(&mut stream, "200 OK", "", &tokens.to_string()).await;
            assert_no_second_request(&server).await;
        },
    );
    let credentials = required(credentials);
    assert!(credentials.summary().identity.subject == TEST_SUBJECT);
    assert!(credentials.summary().identity.workspace_id == TEST_WORKSPACE);
    assert!(credentials.summary().email.as_deref() == Some("test@example.com"));
    assert!((now + EXPIRES_IN..=now_seconds() + EXPIRES_IN).contains(&credentials.expires_at()));
    assert_eq!(format!("{credentials:?}"), "CodexCredentials { .. }");
    drop(bind(FALLBACK_PORT).await);
    drop(preferred_port_guard);

    for (operation_id, fields, expected) in [
        (
            5,
            vec![
                ("error", "access_denied"),
                ("error_description", PROVIDER_DETAIL),
            ],
            AuthorizationError::Denied,
        ),
        (
            6,
            vec![("error", PROVIDER_DETAIL)],
            AuthorizationError::Provider,
        ),
        (
            7,
            vec![("code", TEST_CODE), ("code", TEST_CODE)],
            AuthorizationError::InvalidCallback,
        ),
        (8, vec![], AuthorizationError::InvalidCallback),
    ] {
        let auth = required(BrowserAuthorization::start(operation_id).await);
        let callback = target(&auth.state, &fields);
        let (result, ()) = tokio::join!(
            auth.complete(&cancel),
            assert_reply(PREFERRED_PORT, &callback, "400"),
        );
        assert_eq!(result, Err(expected));
        drop(bind(PREFERRED_PORT).await);
    }

    let mut auth = required(BrowserAuthorization::start(9).await);
    auth.deadline = Instant::now() + Duration::from_millis(20);
    assert_eq!(
        auth.complete(&cancel).await,
        Err(AuthorizationError::TimedOut)
    );
    drop(bind(PREFERRED_PORT).await);

    let auth = required(BrowserAuthorization::start(10).await);
    let (result, ()) = tokio::join!(auth.complete(&cancel), async {
        sleep(Duration::from_millis(20)).await;
        cancel.cancel();
    });
    assert_eq!(result, Err(AuthorizationError::Cancelled));
    drop(bind(PREFERRED_PORT).await);

    let cancel = CancellationToken::new();
    for (operation_id, status, headers, body, expected) in [
        (
            11,
            "503 Service Unavailable",
            "",
            PROVIDER_DETAIL,
            AuthorizationError::ExchangeRejected(StatusCode::SERVICE_UNAVAILABLE),
        ),
        (
            12,
            "307 Temporary Redirect",
            "Location: /oauth/token\r\n",
            "",
            AuthorizationError::ExchangeRejected(StatusCode::TEMPORARY_REDIRECT),
        ),
        (
            13,
            "200 OK",
            "",
            PROVIDER_DETAIL,
            AuthorizationError::InvalidTokenResponse,
        ),
    ] {
        let auth = required(BrowserAuthorization::start(operation_id).await);
        let target = target(&auth.state, &[("code", TEST_CODE)]);
        let (result, (), ()) = tokio::join!(
            auth.complete_with(&cancel, &token_url, token_client(TOKEN_TIMEOUT).no_proxy()),
            assert_reply(PREFERRED_PORT, &target, "200"),
            async {
                let (mut stream, _) = read_token_request(&server).await;
                token_reply(&mut stream, status, headers, body).await;
                assert_no_second_request(&server).await;
            }
        );
        assert_eq!(result, Err(expected));
        drop(bind(PREFERRED_PORT).await);
    }

    for should_cancel in [true, false] {
        let auth = required(BrowserAuthorization::start(if should_cancel { 14 } else { 15 }).await);
        let cancellation = CancellationToken::new();
        let target = target(&auth.state, &[("code", TEST_CODE)]);
        let exchange_timeout = if should_cancel {
            TOKEN_TIMEOUT
        } else {
            Duration::from_millis(250)
        };
        let (result, (), ()) = tokio::join!(
            auth.complete_with(
                &cancellation,
                &token_url,
                token_client(exchange_timeout).no_proxy()
            ),
            assert_reply(PREFERRED_PORT, &target, "200"),
            async {
                let (mut stream, _) = read_token_request(&server).await;
                if should_cancel {
                    cancellation.cancel();
                }
                let mut remaining = Vec::new();
                let close = required(
                    timeout(Duration::from_secs(5), stream.read_to_end(&mut remaining)).await,
                );
                assert!(
                    close.is_ok()
                        || close.is_err_and(|e| e.kind() == std::io::ErrorKind::ConnectionReset)
                );
            }
        );
        assert_eq!(
            result,
            Err(if should_cancel {
                AuthorizationError::Cancelled
            } else {
                AuthorizationError::ExchangeTimedOut
            })
        );
        drop(bind(PREFERRED_PORT).await);
    }

    let log = log
        .lock()
        .unwrap_or_else(|_| panic!("Authorization log was poisoned"));
    let logs = String::from_utf8_lossy(&log);
    assert!(logs.contains("operation_id=4"));
    assert!(logs.contains("Codex 浏览器授权完成"));
    assert!(logs.contains(&AuthorizationError::Denied.to_string()));
    assert!(logs.contains(&AuthorizationError::ExchangeTimedOut.to_string()));
    for forbidden in [
        TEST_CODE,
        PROVIDER_DETAIL,
        TEST_SUBJECT,
        TEST_WORKSPACE,
        "test@example.com",
        AUTHORIZE_URL,
        &old_state,
        &old_verifier,
        &current_state,
        &current_verifier,
        &secrets[0],
        &secrets[1],
        &secrets[2],
    ] {
        assert!(
            !logs.contains(forbidden),
            "Authorization diagnostics exposed private data"
        );
    }
}

#[test]
fn credential_claims_and_expiry() {
    let now = now_seconds();
    let claim_expiry = now + 600;
    let mut tokens = fake_tokens(TEST_SUBJECT, TEST_WORKSPACE, claim_expiry);
    assert_eq!(
        validated(tokens.clone()).map(|value| value.expires_at()),
        Ok(claim_expiry)
    );
    tokens["expires_in"] = Value::Null;
    assert_eq!(
        validated(tokens.clone()).map(|value| value.expires_at()),
        Ok(claim_expiry)
    );
    tokens["expires_in"] = json!(0);
    assert_eq!(validated(tokens), Err(AuthorizationError::ExpiredTokens));
    for (subject, workspace) in [
        ("other-subject", TEST_WORKSPACE),
        (TEST_SUBJECT, "other-workspace"),
    ] {
        let mut tokens = fake_tokens(TEST_SUBJECT, TEST_WORKSPACE, claim_expiry);
        tokens["access_token"] =
            fake_tokens(subject, workspace, claim_expiry)["access_token"].clone();
        assert_eq!(validated(tokens), Err(AuthorizationError::IdentityMismatch));
    }
    let mut tokens = fake_tokens(TEST_SUBJECT, TEST_WORKSPACE, claim_expiry);
    tokens["id_token"] = json!(jwt(json!({
        "iss": ISSUER, "sub": TEST_SUBJECT, "exp": claim_expiry, "aud": "different-client",
        "https://api.openai.com/auth": { "chatgpt_account_id": TEST_WORKSPACE }
    })));
    assert_eq!(validated(tokens), Err(AuthorizationError::InvalidClaims));
    let mut tokens = fake_tokens(TEST_SUBJECT, TEST_WORKSPACE, claim_expiry);
    tokens["refresh_token"] = json!("");
    assert_eq!(validated(tokens), Err(AuthorizationError::MissingTokens));
}

fn required<T, E: std::fmt::Display>(result: Result<T, E>) -> T {
    result.unwrap_or_else(|reason| panic!("Authorization test failed: {reason}"))
}

struct LogWriter(Arc<Mutex<Vec<u8>>>);

impl io::Write for LogWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .map_err(|_| io::Error::other("Authorization log was poisoned"))?
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn validated(tokens: Value) -> Result<CodexCredentials, AuthorizationError> {
    CodexCredentials::from_response(required(serde_json::from_value(tokens)))
}

fn now_seconds() -> u64 {
    required(SystemTime::now().duration_since(UNIX_EPOCH)).as_secs()
}

fn fake_tokens(subject: &str, workspace: &str, expires_at: u64) -> Value {
    let access = json!({
        "iss": ISSUER, "sub": subject, "exp": expires_at,
        "https://api.openai.com/auth": { "chatgpt_account_id": workspace, "chatgpt_user_id": "test-user" }
    });
    let mut id = access.clone();
    id["aud"] = json!([CLIENT_ID]);
    id["email"] = json!("test@example.com");
    json!({
        "id_token": jwt(id), "access_token": jwt(access),
        "refresh_token": TEST_REFRESH, "expires_in": EXPIRES_IN
    })
}

fn jwt(claims: Value) -> String {
    let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"RS256"}"#);
    let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
    let signature = URL_SAFE_NO_PAD.encode(b"test signature");
    format!("{header}.{payload}.{signature}")
}

fn verify_authorization_url(auth: &BrowserAuthorization, port: u16) {
    let url = required(Url::parse(auth.authorization_url()));
    assert_eq!(url.origin().ascii_serialization(), ISSUER);
    assert_eq!(url.path(), "/oauth/authorize");
    let redirect = format!("http://127.0.0.1:{port}{CALLBACK_PATH}");
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(auth.verifier.as_bytes()));
    let params: HashMap<_, _> = url.query_pairs().collect();
    for (key, expected) in [
        ("response_type", "code"),
        ("client_id", CLIENT_ID),
        ("redirect_uri", &redirect),
        ("scope", SCOPE),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
        ("state", &auth.state),
        ("prompt", "select_account"),
        ("codex_cli_simplified_flow", "true"),
        ("id_token_add_organizations", "true"),
        ("originator", "agentelier"),
    ] {
        assert!(
            params.get(key).is_some_and(|value| value == expected),
            "Unexpected authorization parameter {key}"
        );
    }
    assert!(!auth.authorization_url().contains(&auth.verifier));
}

async fn bind(port: u16) -> TcpListener {
    required(TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await)
}

fn target(state: &str, additional: &[(&str, &str)]) -> String {
    let query = form_urlencoded::Serializer::new(String::new())
        .append_pair("state", state)
        .extend_pairs(additional)
        .finish();
    format!("{CALLBACK_PATH}?{query}")
}

async fn assert_reply(port: u16, target: &str, status: &str) {
    let mut stream = required(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await);
    let request = format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
    required(stream.write_all(request.as_bytes()).await);
    let mut reply = String::new();
    required(required(
        timeout(Duration::from_secs(6), stream.read_to_string(&mut reply)).await,
    ));
    assert!(
        reply.starts_with(&format!("HTTP/1.1 {status}")),
        "Unexpected callback status"
    );
    assert!(reply.contains("Cache-Control: no-store"));
    if status != "404" {
        assert!(reply.contains("Return to Agentelier to see the result."));
    }
    assert!(!reply.contains(TEST_CODE) && !reply.contains(PROVIDER_DETAIL));
}

fn token_endpoint(server: &TcpListener) -> String {
    format!("http://{}/oauth/token", required(server.local_addr()))
}

async fn read_token_request(server: &TcpListener) -> (TcpStream, HashMap<String, String>) {
    required(
        timeout(Duration::from_secs(8), async {
            let (mut stream, _) = required(server.accept().await);
            let mut bytes = Vec::new();
            loop {
                assert_ne!(required(stream.read_buf(&mut bytes).await), 0);
                let mut headers = [httparse::EMPTY_HEADER; 16];
                let mut request = httparse::Request::new(&mut headers);
                let httparse::Status::Complete(offset) = required(request.parse(&bytes)) else {
                    continue;
                };
                assert!(request.method == Some("POST") && request.path == Some("/oauth/token"));
                let length = request
                    .headers
                    .iter()
                    .find(|header| header.name.eq_ignore_ascii_case("content-length"))
                    .and_then(|header| std::str::from_utf8(header.value).ok())
                    .and_then(|value| value.parse::<usize>().ok())
                    .unwrap_or_else(|| panic!("Token request has no content length"));
                if bytes.len() >= offset + length {
                    let form = form_urlencoded::parse(&bytes[offset..offset + length])
                        .into_owned()
                        .collect();
                    return (stream, form);
                }
            }
        })
        .await,
    )
}

async fn token_reply(stream: &mut TcpStream, status: &str, headers: &str, body: &str) {
    let reply = format!(
        "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: application/json\r\n{headers}Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    required(stream.write_all(reply.as_bytes()).await);
    required(stream.shutdown().await);
}

async fn assert_no_second_request(server: &TcpListener) {
    assert!(
        timeout(Duration::from_millis(50), server.accept())
            .await
            .is_err()
    );
}
