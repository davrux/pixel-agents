//! WIRE-04, WIRE-39, HTTP-42: one WebSocket to the room, over our TCP (direct or through a
//! proxy), our TLS config (the TOFU verifier) and yawc's handshake with permessage-deflate.

use std::sync::Arc;

use tokio::net::TcpStream;
use yawc::{MaybeTlsStream, Options, WebSocket};

use crate::proxy;
use crate::tls::{TrustPrompt, trust_prompt_in};

/// The socket type the session runs on.
pub(crate) type Ws = WebSocket<MaybeTlsStream<TcpStream>>;

/// What the socket is opened with.
#[derive(Debug, Clone, Copy)]
pub(crate) struct WsOptions {
    /// Offer permessage-deflate.
    pub deflate: bool,
    /// Largest incoming message (wire AND inflated), in bytes.
    pub max_recv: usize,
}

/// Why a socket did not open.
#[derive(Debug)]
pub(crate) enum ConnectError {
    /// The certificate needs the user's decision.
    Trust(TrustPrompt),
    /// Anything else, as text.
    Failed(String),
}

fn failed(e: &(dyn std::error::Error + 'static)) -> ConnectError {
    if let Some(p) = trust_prompt_in(e) {
        return ConnectError::Trust(p);
    }
    ConnectError::Failed(crate::error::chain_text(e))
}

/// The options yawc is given.
pub(crate) fn yawc_options(o: &WsOptions) -> Options {
    let base = Options::default().with_limits(o.max_recv, o.max_recv.saturating_mul(2));
    if o.deflate {
        base.with_balanced_compression()
    } else {
        base.without_compression()
    }
}

/// Opens the socket: TCP (through the environment's proxy when it names one), TLS for `wss`,
/// then the upgrade. No timeout of its own: the caller bounds it (DEV-22).
pub(crate) async fn open(
    url: &url::Url,
    tls: &Arc<rustls::ClientConfig>,
    o: &WsOptions,
    env: &(dyn Fn(&str) -> Option<String> + Sync),
    headers: &[(String, String)],
) -> Result<Ws, ConnectError> {
    let secure = url.scheme() == "wss";
    let host = url
        .host_str()
        .unwrap_or_default()
        .trim_matches(['[', ']'])
        .to_owned();
    let prox = proxy::from_env(env, secure, &host).map_err(ConnectError::Failed)?;
    let tcp = proxy::connect(prox.as_ref(), url)
        .await
        .map_err(|e| failed(&e))?;
    tcp.set_nodelay(true).map_err(|e| failed(&e))?;
    let stream = if secure {
        let name = rustls::pki_types::ServerName::try_from(host.clone())
            .map_err(|e| ConnectError::Failed(format!("bad server name {host}: {e}")))?;
        let connector = tokio_rustls::TlsConnector::from(tls.clone());
        let tls_stream = connector.connect(name, tcp).await.map_err(|e| failed(&e))?;
        MaybeTlsStream::Tls(tls_stream)
    } else {
        MaybeTlsStream::Plain(tcp)
    };
    let mut request = yawc::HttpRequest::builder();
    for (k, v) in headers {
        request = request.header(k.as_str(), v.as_str());
    }
    WebSocket::handshake_with_request(url.clone(), stream, yawc_options(o), request)
        .await
        .map_err(|e| failed(&e))
}
