use std::{
    collections::{HashMap, VecDeque},
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::Instant,
};

use http_body_util::BodyExt;

use crate::{
    inspection_history::{History, Metadata},
    network::{FlowKey, Protocol},
    platform::IpHelperSocketOwners,
    ports::SocketOwners,
};
use hudsucker::{
    Body, HttpContext, HttpHandler, Proxy, RequestOrResponse,
    certificate_authority::RcgenAuthority,
    hyper::{Request, Response},
    rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair, KeyUsagePurpose},
    rustls::crypto::aws_lc_rs,
};
use tokio::sync::oneshot;
use windows::{
    Win32::{
        Foundation::{HLOCAL, LocalFree},
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    },
    core::PCWSTR,
};

const MAX_REQUESTS: usize = 500;
const MAX_BODY_BYTES: usize = 16 * 1024;
pub const ADDRESS: &str = "127.0.0.1:8888";

#[derive(Clone, Debug)]
pub struct Entry {
    pub id: u64,
    pub at: i64,
    pub method: String,
    pub process: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub response_headers: Vec<(String, String)>,
    pub status: Option<u16>,
    pub websocket: bool,
    pub body: Vec<u8>,
    pub body_truncated: bool,
    pub response_body: Vec<u8>,
    pub response_body_truncated: bool,
    /// Request start until the response body finished (or the exchange failed).
    pub duration_ms: Option<u64>,
    started: Instant,
    pub ja4: Option<String>,
    pub ja4_outlier: bool,
}

#[derive(Default)]
pub struct State {
    pub running: bool,
    pub message: Option<String>,
    pub history_error: Option<String>,
    pub cert_path: Option<PathBuf>,
    pub entries: VecDeque<Entry>,
    pub ja4_baselines: HashMap<String, String>,
    pub ja4_current: HashMap<SocketAddr, String>,
    next_id: u64,
}

#[derive(Clone, Default)]
pub struct Inspection {
    pub state: Arc<Mutex<State>>,
    stop: Arc<Mutex<Option<oneshot::Sender<()>>>>,
    history: Arc<Mutex<Option<History>>>,
}

impl Inspection {
    pub fn start(&self, directory: PathBuf) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.running {
            return;
        }
        if self
            .history
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_none()
        {
            match crate::config::database_path() {
                Ok(path) => {
                    let state = Arc::downgrade(&self.state);
                    let history = History::start(path, move |message| {
                        if let Some(state) = state.upgrade() {
                            state
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .history_error = Some(message);
                        }
                    });
                    *self.history.lock().unwrap_or_else(|e| e.into_inner()) = Some(history);
                }
                Err(error) => {
                    state.history_error = Some(format!("Could not open request history: {error}"))
                }
            }
        }
        state.running = true;
        state.message = None;
        let (sender, receiver) = oneshot::channel();
        *self.stop.lock().unwrap_or_else(|e| e.into_inner()) = Some(sender);
        let shared = self.clone();
        thread::spawn(move || {
            let result = run(&directory, receiver, shared.clone());
            let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            state.running = false;
            if let Err(error) = result {
                state.message = Some(error.to_string());
            }
        });
    }

    pub fn stop(&self) {
        if let Some(sender) = self.stop.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = sender.send(());
        }
    }

    fn save_metadata(&self, metadata: Metadata) {
        let history = self
            .history
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(history) = history {
            if let Err(message) = history.record(metadata) {
                self.state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .history_error = Some(message.to_owned());
            }
        }
    }
}

impl From<&Entry> for Metadata {
    fn from(entry: &Entry) -> Self {
        Self {
            id: entry.id,
            at: entry.at,
            process: entry.process.clone(),
            method: entry.method.clone(),
            url: entry.url.clone(),
            status: entry.status,
            duration_ms: entry.duration_ms,
            fingerprint: entry.ja4.clone(),
        }
    }
}

type Error = Box<dyn std::error::Error + Send + Sync>;

fn run(directory: &Path, stop: oneshot::Receiver<()>, shared: Inspection) -> Result<(), Error> {
    let (issuer, cert_path) = authority(directory)?;
    shared
        .state
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .cert_path = Some(cert_path);
    let ca = RcgenAuthority::new(issuer, 512, aws_lc_rs::default_provider());
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async move {
        let address: SocketAddr = ADDRESS.parse()?;
        let listener = tokio::net::TcpListener::bind(address).await?;
        let proxy = Proxy::builder()
            .with_listener(listener)
            .with_ca(ca)
            .with_rustls_connector(aws_lc_rs::default_provider())
            .with_http_handler(Handler { shared, id: None })
            .with_graceful_shutdown(async {
                let _ = stop.await;
            })
            .build()?;
        proxy.start().await?;
        Ok(())
    })
}

fn authority(directory: &Path) -> Result<(Issuer<'static, KeyPair>, PathBuf), Error> {
    fs::create_dir_all(directory)?;
    let encrypted_path = directory.join("inspection-ca.bin");
    let cert_path = directory.join("inspection-ca.cer");
    let bundle = if encrypted_path.exists() {
        String::from_utf8(protect(&fs::read(&encrypted_path)?, false)?)?
    } else {
        let key = KeyPair::generate()?;
        let mut params = CertificateParams::default();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params
            .distinguished_name
            .push(DnType::CommonName, "AppWatch local inspection CA");
        params.key_usages = vec![
            KeyUsagePurpose::DigitalSignature,
            KeyUsagePurpose::KeyCertSign,
            KeyUsagePurpose::CrlSign,
        ];
        let cert = params.self_signed(&key)?;
        let bundle = format!("{}{}", cert.pem(), key.serialize_pem());
        let encrypted = protect(bundle.as_bytes(), true)?;
        use std::io::Write;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&encrypted_path)?;
        file.write_all(&encrypted)?;
        file.sync_all()?;
        bundle
    };
    let end_marker = "-----END CERTIFICATE-----";
    let end = bundle.find(end_marker).ok_or("Missing CA certificate")? + end_marker.len();
    let cert = &bundle[..end];
    let key = KeyPair::from_pem(&bundle[end..])?;
    let issuer = Issuer::from_ca_cert_pem(cert, key)?;
    fs::write(&cert_path, cert)?;
    Ok((issuer, cert_path))
}

fn protect(data: &[u8], encrypt: bool) -> Result<Vec<u8>, Error> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len().try_into()?,
        pbData: data.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if encrypt {
            CryptProtectData(
                &input,
                PCWSTR::null(),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )?;
        } else {
            CryptUnprotectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )?;
        }
        let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(output.pbData.cast())));
        Ok(bytes)
    }
}

/// Copies headers for display, redacting credentials and bounding size.
fn capture_headers(map: &hudsucker::hyper::header::HeaderMap) -> Vec<(String, String)> {
    map.iter()
        .take(100)
        .map(|(name, value)| {
            let value = if matches!(
                name.as_str(),
                "authorization"
                    | "proxy-authorization"
                    | "cookie"
                    | "set-cookie"
                    | "x-api-key"
                    | "x-auth-token"
                    | "x-csrf-token"
            ) {
                "[redacted]".to_owned()
            } else {
                value
                    .to_str()
                    .unwrap_or("[binary]")
                    .chars()
                    .take(512)
                    .collect()
            };
            (name.to_string(), value)
        })
        .collect()
}

/// Appends a body chunk up to `MAX_BODY_BYTES`, flagging anything dropped.
fn capture_chunk(body: &mut Vec<u8>, truncated: &mut bool, data: &[u8]) {
    let remaining = MAX_BODY_BYTES.saturating_sub(body.len());
    body.extend_from_slice(&data[..data.len().min(remaining)]);
    *truncated |= data.len() > remaining;
}

/// Dropped with the response body, so the duration covers streaming and aborts.
struct FinishGuard {
    shared: Inspection,
    id: u64,
}

impl Drop for FinishGuard {
    fn drop(&mut self) {
        finish(&self.shared, self.id);
    }
}

fn finish(shared: &Inspection, id: u64) {
    let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
    let metadata = if let Some(entry) = state.entries.iter_mut().find(|entry| entry.id == id) {
        entry.duration_ms.get_or_insert_with(|| {
            u64::try_from(entry.started.elapsed().as_millis()).unwrap_or(u64::MAX)
        });
        Some(Metadata::from(&*entry))
    } else {
        None
    };
    drop(state);
    if let Some(metadata) = metadata {
        shared.save_metadata(metadata);
    }
}

#[derive(Clone)]
struct Handler {
    shared: Inspection,
    id: Option<u64>,
}

/// Builds the JA4 a_b_c shape from the ClientHello fields exposed by rustls.
/// Hudsucker provides the parsed hello rather than the original record bytes.
fn ja4_fingerprint(hello: &hudsucker::rustls::server::ClientHello<'_>) -> String {
    let mut ciphers: Vec<u16> = hello
        .cipher_suites()
        .iter()
        .map(|value| u16::from(*value))
        .collect();
    ciphers.sort_unstable();
    let mut signatures: Vec<u16> = hello
        .signature_schemes()
        .iter()
        .map(|value| u16::from(*value))
        .collect();
    signatures.sort_unstable();
    let mut groups = hello
        .named_groups()
        .unwrap_or_default()
        .iter()
        .map(|value| u16::from(*value))
        .collect::<Vec<_>>();
    groups.sort_unstable();
    let alpn = hello
        .alpn()
        .and_then(|values| values.into_iter().next())
        .map_or("00", |value| if value == b"h2" { "h2" } else { "01" });
    let extension_count = 2
        + usize::from(hello.server_name().is_some())
        + usize::from(hello.alpn().is_some())
        + usize::from(hello.named_groups().is_some());
    format!(
        "t13{}{:02}{:02}{}_{}_{}",
        if hello.server_name().is_some() {
            'd'
        } else {
            'i'
        },
        ciphers.len().min(99),
        extension_count.min(99),
        alpn,
        short_hash(&ciphers),
        short_hash(
            &signatures
                .iter()
                .chain(groups.iter())
                .copied()
                .collect::<Vec<_>>()
        ),
    )
}

fn short_hash(values: &[u16]) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    values.hash(&mut hasher);
    format!("{:012x}", hasher.finish() & 0x000f_ffff_ffff_ffff)
}

fn process_for_client(client: SocketAddr) -> String {
    let flow = FlowKey {
        protocol: Protocol::Tcp,
        local: client,
        remote: ADDRESS.parse().expect("proxy address is valid"),
    };
    IpHelperSocketOwners::default()
        .owner(&flow)
        .map(|app| app.to_string())
        .unwrap_or_else(|| format!("socket:{}", client.port()))
}

impl HttpHandler for Handler {
    async fn should_intercept_tls(
        &mut self,
        ctx: &HttpContext,
        hello: hudsucker::rustls::server::ClientHello<'_>,
    ) -> bool {
        let fingerprint = ja4_fingerprint(&hello);
        let process = process_for_client(ctx.client_addr);
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        state
            .ja4_baselines
            .entry(process)
            .or_insert_with(|| fingerprint.clone());
        state.ja4_current.insert(ctx.client_addr, fingerprint);
        true
    }

    async fn handle_request(&mut self, ctx: &HttpContext, req: Request<Body>) -> RequestOrResponse {
        if req.method() == hudsucker::hyper::Method::CONNECT {
            return req.into();
        }
        let websocket = req
            .headers()
            .get("upgrade")
            .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"websocket"));
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        state.next_id += 1;
        let id = state.next_id;
        self.id = Some(id);
        let headers = capture_headers(req.headers());
        if state.entries.len() >= MAX_REQUESTS {
            state.entries.pop_front();
        }
        let ja4 = state.ja4_current.get(&ctx.client_addr).cloned();
        let process = process_for_client(ctx.client_addr);
        let ja4_outlier = ja4
            .as_ref()
            .zip(state.ja4_baselines.get(&process))
            .is_some_and(|(current, baseline)| current != baseline);
        state.entries.push_back(Entry {
            id,
            at: chrono::Utc::now().timestamp(),
            method: req.method().to_string(),
            process,
            url: req.uri().to_string().chars().take(2048).collect(),
            headers,
            response_headers: Vec::new(),
            status: None,
            websocket,
            body: Vec::new(),
            body_truncated: false,
            response_body: Vec::new(),
            response_body_truncated: false,
            duration_ms: None,
            started: Instant::now(),
            ja4,
            ja4_outlier,
        });
        let metadata = state.entries.back().map(Metadata::from);
        drop(state);
        if let Some(metadata) = metadata {
            self.shared.save_metadata(metadata);
        }
        let shared = self.shared.clone();
        let (parts, body) = req.into_parts();
        let body = body
            .map_frame(move |frame| {
                if let Some(data) = frame.data_ref() {
                    let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(entry) = state.entries.iter_mut().find(|entry| entry.id == id) {
                        capture_chunk(&mut entry.body, &mut entry.body_truncated, data);
                    }
                }
                frame
            })
            .boxed();
        Request::from_parts(parts, Body::from(body)).into()
    }

    async fn handle_error(
        &mut self,
        _: &HttpContext,
        _: hudsucker::hyper_util::client::legacy::Error,
    ) -> Response<Body> {
        if let Some(id) = self.id {
            let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(entry) = state.entries.iter_mut().find(|entry| entry.id == id) {
                entry.status = Some(502);
            }
            drop(state);
            finish(&self.shared, id);
        }
        let mut response = Response::new(Body::from("Proxy could not reach the upstream server"));
        *response.status_mut() = hudsucker::hyper::StatusCode::BAD_GATEWAY;
        response
    }

    async fn handle_response(
        &mut self,
        _: &HttpContext,
        response: Response<Body>,
    ) -> Response<Body> {
        let Some(id) = self.id else { return response };
        let (parts, body) = response.into_parts();
        {
            let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(entry) = state.entries.iter_mut().find(|entry| entry.id == id) {
                entry.status = Some(parts.status.as_u16());
                entry.response_headers = capture_headers(&parts.headers);
            }
        }
        let shared = self.shared.clone();
        let guard = FinishGuard {
            shared: shared.clone(),
            id,
        };
        let body = body
            .map_frame(move |frame| {
                let _ = &guard; // owned by the body so it drops when streaming ends
                if let Some(data) = frame.data_ref() {
                    let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(entry) = state.entries.iter_mut().find(|entry| entry.id == id) {
                        capture_chunk(
                            &mut entry.response_body,
                            &mut entry.response_body_truncated,
                            data,
                        );
                    }
                }
                frame
            })
            .boxed();
        Response::from_parts(parts, Body::from(body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hudsucker::{
        futures::{SinkExt, StreamExt},
        tokio_tungstenite::{accept_async, client_async, tungstenite::Message},
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn local_authority_is_persistent_and_key_is_protected() {
        let dir = std::env::temp_dir().join(format!("appwatch-ca-test-{}", std::process::id()));
        let (_, cert_path) = authority(&dir).unwrap();
        let first = fs::read(&cert_path).unwrap();
        let encrypted = fs::read(dir.join("inspection-ca.bin")).unwrap();
        assert!(!String::from_utf8_lossy(&encrypted).contains("PRIVATE KEY"));
        authority(&dir).unwrap();
        assert_eq!(fs::read(&cert_path).unwrap(), first);
        fs::remove_file(cert_path).unwrap();
        fs::remove_file(dir.join("inspection-ca.bin")).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    async fn wait_for_duration(shared: &Inspection, url: &str) {
        for _ in 0..100 {
            let done = shared
                .state
                .lock()
                .unwrap()
                .entries
                .iter()
                .any(|entry| entry.url.contains(url) && entry.duration_ms.is_some());
            if done {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("duration was never recorded for {url}");
    }

    #[test]
    fn captured_headers_redact_credentials() {
        use hudsucker::hyper::header::{HeaderMap, HeaderValue};
        let mut map = HeaderMap::new();
        for name in ["authorization", "cookie", "set-cookie", "x-api-key"] {
            map.insert(name, HeaderValue::from_static("secret"));
        }
        map.insert("content-type", HeaderValue::from_static("text/plain"));
        let headers = capture_headers(&map);
        assert_eq!(headers.len(), 5);
        for (name, value) in headers {
            assert_eq!(value == "[redacted]", name != "content-type", "{name}");
        }
    }

    #[test]
    fn chunk_capture_stops_at_the_limit_and_flags_truncation() {
        let (mut body, mut truncated) = (Vec::new(), false);
        capture_chunk(&mut body, &mut truncated, &vec![1; MAX_BODY_BYTES - 1]);
        assert!(!truncated);
        capture_chunk(&mut body, &mut truncated, &[2, 3]);
        assert_eq!(body.len(), MAX_BODY_BYTES);
        assert_eq!(body.last(), Some(&2));
        assert!(truncated);
        capture_chunk(&mut body, &mut truncated, &[4]);
        assert_eq!(body.len(), MAX_BODY_BYTES);
    }

    #[tokio::test]
    async fn streamed_response_is_forwarded_live_while_capture_is_bounded() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_address = listener.local_addr().unwrap();
        let dir = std::env::temp_dir().join(format!("appwatch-stream-test-{}", std::process::id()));
        let (issuer, cert) = authority(&dir).unwrap();
        let shared = Inspection::default();
        let proxy = Proxy::builder()
            .with_listener(listener)
            .with_ca(RcgenAuthority::new(
                issuer,
                8,
                aws_lc_rs::default_provider(),
            ))
            .with_rustls_connector(aws_lc_rs::default_provider())
            .with_http_handler(Handler {
                shared: shared.clone(),
                id: None,
            })
            .build()
            .unwrap();
        let proxy_task = tokio::spawn(proxy.start());

        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server_address = server.local_addr().unwrap();
        let (seen, seen_receiver) = oneshot::channel::<()>();
        let upstream = tokio::spawn(async move {
            let (mut socket, _) = server.accept().await.unwrap();
            let mut request = [0; 1024];
            let _ = socket.read(&mut request).await.unwrap();
            socket
                .write_all(
                    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
                )
                .await
                .unwrap();
            let first = vec![b'Z'; MAX_BODY_BYTES + 100];
            socket
                .write_all(format!("{:x}\r\n", first.len()).as_bytes())
                .await
                .unwrap();
            socket.write_all(&first).await.unwrap();
            socket.write_all(b"\r\n").await.unwrap();
            // Only continues once the client holds the first chunk: a buffering proxy deadlocks here.
            seen_receiver.await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(60)).await;
            socket.write_all(b"4\r\ntail\r\n0\r\n\r\n").await.unwrap();
        });

        let mut client = tokio::net::TcpStream::connect(proxy_address).await.unwrap();
        client
            .write_all(format!("GET http://{server_address}/stream HTTP/1.1\r\nHost: {server_address}\r\nConnection: close\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let mut response = Vec::new();
        let mut chunk = [0; 8192];
        let early = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while response.iter().filter(|byte| **byte == b'Z').count() < MAX_BODY_BYTES + 100 {
                let size = client.read(&mut chunk).await.unwrap();
                assert!(size > 0, "proxy closed before streaming the first chunk");
                response.extend_from_slice(&chunk[..size]);
            }
        })
        .await;
        assert!(
            early.is_ok(),
            "first chunk was not streamed before the response finished"
        );
        assert!(!response.ends_with(b"tail\r\n0\r\n\r\n"));
        seen.send(()).unwrap();
        client.read_to_end(&mut response).await.unwrap();
        assert!(response.windows(4).any(|window| window == b"tail"));
        upstream.await.unwrap();
        wait_for_duration(&shared, "/stream").await;

        let state = shared.state.lock().unwrap();
        let entry = state
            .entries
            .iter()
            .find(|entry| entry.url.contains("/stream"))
            .unwrap();
        assert_eq!(entry.response_body.len(), MAX_BODY_BYTES);
        assert!(entry.response_body_truncated);
        assert!(
            entry.duration_ms.unwrap() >= 50,
            "duration must include body streaming"
        );
        drop(state);
        proxy_task.abort();
        fs::remove_file(cert).unwrap();
        fs::remove_file(dir.join("inspection-ca.bin")).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[tokio::test]
    async fn proxy_forwards_http_and_websocket_connections() {
        let dir = std::env::temp_dir().join(format!("appwatch-proxy-test-{}", std::process::id()));
        let (issuer, cert) = authority(&dir).unwrap();
        let ca = RcgenAuthority::new(issuer, 8, aws_lc_rs::default_provider());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_address = listener.local_addr().unwrap();
        let shared = Inspection::default();
        let proxy = Proxy::builder()
            .with_listener(listener)
            .with_ca(ca)
            .with_rustls_connector(aws_lc_rs::default_provider())
            .with_http_handler(Handler {
                shared: shared.clone(),
                id: None,
            })
            .build()
            .unwrap();
        let proxy_task = tokio::spawn(proxy.start());

        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server_address = server.local_addr().unwrap();
        let http_task = tokio::spawn(async move {
            let (mut socket, _) = server.accept().await.unwrap();
            let mut request = Vec::new();
            let mut chunk = [0; 1024];
            while !request.ends_with(b"hello=world") {
                let size = socket.read(&mut chunk).await.unwrap();
                assert!(size > 0);
                request.extend_from_slice(&chunk[..size]);
            }
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nSet-Cookie: session=secret\r\nX-Reply: yes\r\nConnection: close\r\n\r\nOK")
                .await
                .unwrap();
        });
        let mut client = tokio::net::TcpStream::connect(proxy_address).await.unwrap();
        client.write_all(format!("POST http://{server_address}/hello HTTP/1.1\r\nHost: {server_address}\r\nAuthorization: secret\r\nContent-Length: 11\r\nConnection: close\r\n\r\nhello=world").as_bytes()).await.unwrap();
        let mut response = Vec::new();
        client.read_to_end(&mut response).await.unwrap();
        assert!(String::from_utf8_lossy(&response).contains("200 OK"));
        http_task.await.unwrap();
        wait_for_duration(&shared, "/hello").await;
        let state = shared.state.lock().unwrap();
        let entry = state
            .entries
            .iter()
            .find(|entry| entry.url.contains("/hello"))
            .unwrap();
        assert_eq!(entry.status, Some(200));
        assert_eq!(entry.body, b"hello=world");
        assert_eq!(entry.response_body, b"OK");
        assert!(!entry.response_body_truncated);
        assert!(entry.duration_ms.is_some());
        assert!(
            entry
                .response_headers
                .iter()
                .any(|(name, value)| name == "x-reply" && value == "yes")
        );
        assert!(
            entry
                .response_headers
                .iter()
                .any(|(name, value)| name == "set-cookie" && value == "[redacted]")
        );
        assert!(
            entry
                .headers
                .iter()
                .any(|(name, value)| name == "authorization" && value == "[redacted]")
        );
        drop(state);

        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server_address = server.local_addr().unwrap();
        let ws_task = tokio::spawn(async move {
            let (socket, _) = server.accept().await.unwrap();
            let mut ws = accept_async(socket).await.unwrap();
            let message = ws.next().await.unwrap().unwrap();
            ws.send(message).await.unwrap();
        });
        let mut socket = tokio::net::TcpStream::connect(proxy_address).await.unwrap();
        socket
            .write_all(
                format!("CONNECT {server_address} HTTP/1.1\r\nHost: {server_address}\r\n\r\n")
                    .as_bytes(),
            )
            .await
            .unwrap();
        let mut header = Vec::new();
        while !header.ends_with(b"\r\n\r\n") {
            header.push(socket.read_u8().await.unwrap());
        }
        assert!(String::from_utf8_lossy(&header).contains("200"));
        let (mut ws, _) = client_async(format!("ws://{server_address}/socket"), socket)
            .await
            .unwrap();
        ws.send(Message::Text("hello".into())).await.unwrap();
        assert_eq!(
            ws.next().await.unwrap().unwrap().into_text().unwrap(),
            "hello"
        );
        ws_task.await.unwrap();
        proxy_task.abort();
        fs::remove_file(cert).unwrap();
        fs::remove_file(dir.join("inspection-ca.bin")).unwrap();
        fs::remove_dir(dir).unwrap();
    }
    #[tokio::test]
    async fn proxy_intercepts_https_with_trusted_local_authority() {
        use hudsucker::rustls::{
            self,
            pki_types::{CertificateDer, ServerName, pem::PemObject},
        };
        use std::sync::Arc;
        use tokio_rustls::{TlsAcceptor, TlsConnector};

        let dir = std::env::temp_dir().join(format!("appwatch-tls-test-{}", std::process::id()));
        let (issuer, cert_path) = authority(&dir).unwrap();
        let proxy_ca = RcgenAuthority::new(issuer, 8, aws_lc_rs::default_provider());
        let generated =
            hudsucker::rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
        let server_cert = generated.cert.der().clone();
        let server_key = generated.signing_key.serialize_der();
        let server_config =
            rustls::ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(
                    vec![server_cert.clone()],
                    rustls::pki_types::PrivatePkcs8KeyDer::from(server_key).into(),
                )
                .unwrap();
        let mut server_roots = rustls::RootCertStore::empty();
        server_roots.add(server_cert).unwrap();
        let upstream_config =
            rustls::ClientConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_root_certificates(server_roots)
                .with_no_client_auth();
        let upstream = hyper_rustls::HttpsConnectorBuilder::new()
            .with_tls_config(upstream_config.clone())
            .https_or_http()
            .enable_http1()
            .build();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_address = listener.local_addr().unwrap();
        let shared = Inspection::default();
        let proxy = Proxy::builder()
            .with_listener(listener)
            .with_ca(proxy_ca)
            .with_http_connector(upstream)
            .with_websocket_connector(hudsucker::tokio_tungstenite::Connector::Rustls(Arc::new(
                upstream_config,
            )))
            .with_http_handler(Handler {
                shared: shared.clone(),
                id: None,
            })
            .build()
            .unwrap();
        let proxy_task = tokio::spawn(proxy.start());
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = server.local_addr().unwrap().port();
        let ws_server_config = server_config.clone();
        let server_task = tokio::spawn(async move {
            let (socket, _) = server.accept().await.unwrap();
            let mut socket = TlsAcceptor::from(Arc::new(server_config))
                .accept(socket)
                .await
                .unwrap();
            let mut request = vec![0; 4096];
            let _ = socket.read(&mut request).await.unwrap();
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK")
                .await
                .unwrap();
        });
        let mut socket = tokio::net::TcpStream::connect(proxy_address).await.unwrap();
        socket
            .write_all(
                format!("CONNECT localhost:{port} HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n")
                    .as_bytes(),
            )
            .await
            .unwrap();
        let mut header = Vec::new();
        while !header.ends_with(b"\r\n\r\n") {
            header.push(socket.read_u8().await.unwrap());
        }
        assert!(String::from_utf8_lossy(&header).contains("200"));
        let mut roots = rustls::RootCertStore::empty();
        roots
            .add(CertificateDer::from_pem_slice(&fs::read(&cert_path).unwrap()).unwrap())
            .unwrap();
        let client_config =
            rustls::ClientConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_root_certificates(roots)
                .with_no_client_auth();
        let mut tls = TlsConnector::from(Arc::new(client_config.clone()))
            .connect(ServerName::try_from("localhost").unwrap(), socket)
            .await
            .unwrap();
        tls.write_all(
            format!("GET /secure HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .await
        .unwrap();
        let mut response = Vec::new();
        let _ = tls.read_to_end(&mut response).await;
        assert!(String::from_utf8_lossy(&response).contains("200 OK"));
        server_task.await.unwrap();
        assert!(
            shared
                .state
                .lock()
                .unwrap()
                .entries
                .iter()
                .any(|entry| entry.url.contains("/secure") && entry.status == Some(200))
        );
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = server.local_addr().unwrap().port();
        let ws_server = tokio::spawn(async move {
            let (socket, _) = server.accept().await.unwrap();
            let tls = TlsAcceptor::from(Arc::new(ws_server_config))
                .accept(socket)
                .await
                .unwrap();
            let mut ws = accept_async(tls).await.unwrap();
            let message = ws.next().await.unwrap().unwrap();
            ws.send(message).await.unwrap();
        });
        let mut socket = tokio::net::TcpStream::connect(proxy_address).await.unwrap();
        socket
            .write_all(
                format!("CONNECT localhost:{port} HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n")
                    .as_bytes(),
            )
            .await
            .unwrap();
        let mut header = Vec::new();
        while !header.ends_with(b"\r\n\r\n") {
            header.push(socket.read_u8().await.unwrap());
        }
        assert!(String::from_utf8_lossy(&header).contains("200"));
        let tls = TlsConnector::from(Arc::new(client_config))
            .connect(ServerName::try_from("localhost").unwrap(), socket)
            .await
            .unwrap();
        let (mut ws, _) = client_async(format!("wss://localhost:{port}/socket"), tls)
            .await
            .unwrap();
        ws.send(Message::Text("secure hello".into())).await.unwrap();
        assert_eq!(
            ws.next().await.unwrap().unwrap().into_text().unwrap(),
            "secure hello"
        );
        ws_server.await.unwrap();
        proxy_task.abort();
        fs::remove_file(cert_path).unwrap();
        fs::remove_file(dir.join("inspection-ca.bin")).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
