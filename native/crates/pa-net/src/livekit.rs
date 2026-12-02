//! D17: LiveKit's signalling over pa-net's trust. `livekit` is built without its own HTTP and
//! WebSocket stacks (so no second TLS provider is linked) and is handed these two transports; the
//! WebSocket rides the same TOFU `ClientConfig` and proxy rules as the room, the HTTP client is the
//! one reqwest factory.

use std::sync::Arc;
use std::time::Duration;

use livekit_net::{
    Header, HttpClient, HttpMethod, HttpResponse, TransportError, WsClient, WsConnectResult,
    WsConnection,
};
use tokio::sync::{Mutex, mpsc};
use yawc::frame::{Frame as WsFrame, OpCode};

use crate::session::conn::{self, ConnectError};
use crate::tls::TrustPrompt;

/// Called when a LiveKit connection fails on an untrusted certificate, so the shell can ask the
/// user (LiveKit itself cannot).
pub type OnUntrusted = Arc<dyn Fn(TrustPrompt) + Send + Sync>;

fn transport_error(e: &reqwest::Error, on_untrusted: &Option<OnUntrusted>) -> TransportError {
    if let Some(p) = crate::tls::trust_prompt_in(e) {
        let msg = format!("certificate for {} is not trusted", p.host);
        if let Some(cb) = on_untrusted {
            cb(p);
        }
        return TransportError::Connection(msg);
    }
    if e.is_timeout() {
        return TransportError::Timeout;
    }
    TransportError::Connection(crate::error::chain_text(e))
}

/// livekit-net's HTTP client over the shared TLS config.
pub struct Transports {
    tls: Arc<rustls::ClientConfig>,
    http: reqwest::Client,
    on_untrusted: Option<OnUntrusted>,
}

impl Transports {
    /// Builds both transports over `tls`.
    pub fn new(tls: Arc<rustls::ClientConfig>, on_untrusted: Option<OnUntrusted>) -> Transports {
        let http = crate::http::reqwest_client(&tls).unwrap_or_default();
        Transports {
            tls,
            http,
            on_untrusted,
        }
    }

    /// The HTTP half.
    pub fn http_client(self: &Arc<Self>) -> Arc<dyn HttpClient> {
        self.clone()
    }

    /// The WebSocket half.
    pub fn ws_client(self: &Arc<Self>) -> Arc<dyn WsClient> {
        self.clone()
    }
}

#[async_trait::async_trait]
impl HttpClient for Transports {
    async fn request(
        &self,
        method: HttpMethod,
        url: String,
        headers: Vec<Header>,
        body: Option<Vec<u8>>,
    ) -> Result<HttpResponse, TransportError> {
        let m = match method {
            HttpMethod::Get => reqwest::Method::GET,
            HttpMethod::Post => reqwest::Method::POST,
        };
        let mut rb = self.http.request(m, &url);
        for h in headers {
            rb = rb.header(h.name, h.value);
        }
        if let Some(b) = body {
            rb = rb.body(b);
        }
        let resp = rb
            .send()
            .await
            .map_err(|e| transport_error(&e, &self.on_untrusted))?;
        let status = resp.status().as_u16();
        let headers = resp
            .headers()
            .iter()
            .filter_map(|(k, v)| {
                v.to_str().ok().map(|v| Header {
                    name: k.as_str().to_owned(),
                    value: v.to_owned(),
                })
            })
            .collect();
        let body = resp
            .bytes()
            .await
            .map_err(|e| transport_error(&e, &self.on_untrusted))?
            .to_vec();
        Ok(HttpResponse {
            status,
            headers,
            body,
        })
    }
}

enum Out {
    Frame(Vec<u8>),
    Close,
}

struct Connection {
    out: mpsc::UnboundedSender<Out>,
    incoming: Mutex<mpsc::UnboundedReceiver<Vec<u8>>>,
}

#[async_trait::async_trait]
impl WsConnection for Connection {
    async fn send(&self, frame: Vec<u8>) -> Result<(), TransportError> {
        self.out
            .send(Out::Frame(frame))
            .map_err(|_| TransportError::Closed)
    }

    async fn recv(&self) -> Result<Option<Vec<u8>>, TransportError> {
        Ok(self.incoming.lock().await.recv().await)
    }

    async fn close(&self) {
        let _ = self.out.send(Out::Close);
    }
}

#[async_trait::async_trait]
impl WsClient for Transports {
    async fn connect(
        &self,
        url: String,
        headers: Vec<Header>,
        timeout_ms: u64,
    ) -> Result<WsConnectResult, TransportError> {
        let parsed =
            url::Url::parse(&url).map_err(|e| TransportError::Other(format!("bad URL: {e}")))?;
        let extra: Vec<(String, String)> = headers.into_iter().map(|h| (h.name, h.value)).collect();
        let opts = conn::WsOptions {
            deflate: false,
            max_recv: 64 * 1024 * 1024,
        };
        let tls = self.tls.clone();
        let attempt = tokio::time::timeout(
            Duration::from_millis(timeout_ms.max(1)),
            conn::open(&parsed, &tls, &opts, &crate::proxy::process_env, &extra),
        )
        .await;
        let mut ws = match attempt {
            Err(_) => return Err(TransportError::Timeout),
            Ok(Err(e)) => {
                return Err(match e {
                    ConnectError::Trust(p) => {
                        let msg = format!("certificate for {} is not trusted", p.host);
                        if let Some(cb) = &self.on_untrusted {
                            cb(p);
                        }
                        TransportError::Connection(msg)
                    }
                    ConnectError::Failed(m) => TransportError::Connection(m),
                });
            }
            Ok(Ok(ws)) => ws,
        };
        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Out>();
        let (in_tx, in_rx) = mpsc::unbounded_channel::<Vec<u8>>();
        tokio::spawn(async move {
            use futures_util::SinkExt;
            loop {
                tokio::select! {
                    cmd = out_rx.recv() => match cmd {
                        Some(Out::Frame(b)) => {
                            if ws.send(WsFrame::binary(b)).await.is_err() { break; }
                        }
                        Some(Out::Close) | None => {
                            let _ = ws.send(WsFrame::close(yawc::close::CloseCode::Normal, b"")).await;
                            break;
                        }
                    },
                    f = ws.next_frame() => match f {
                        Ok(f) => match f.opcode() {
                            OpCode::Binary | OpCode::Text => {
                                if in_tx.send(f.payload().to_vec()).is_err() { break; }
                            }
                            OpCode::Close => break,
                            _ => {}
                        },
                        Err(_) => break,
                    },
                }
            }
        });
        Ok(WsConnectResult {
            connection: Arc::new(Connection {
                out: out_tx,
                incoming: Mutex::new(in_rx),
            }),
        })
    }
}

/// Registers pa-net's WS and HTTP transports with livekit-net so signalling uses the same trust
/// (D17). Called once by pa-conference; livekit-net keeps the first registration.
pub fn livekit_transports(tls: Arc<rustls::ClientConfig>) {
    livekit_transports_with(tls, None);
}

/// As [`livekit_transports`], with a callback for an untrusted certificate.
pub fn livekit_transports_with(tls: Arc<rustls::ClientConfig>, on_untrusted: Option<OnUntrusted>) {
    let t = Arc::new(Transports::new(tls, on_untrusted));
    livekit_net::set_ws_client(t.ws_client());
    livekit_net::set_http_client(t.http_client());
}
