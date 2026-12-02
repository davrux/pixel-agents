//! Opening the socket (MUMBLE-03): TCP with a small happy-eyeballs race, TLS that accepts any chain
//! and hands the leaf certificate back for fingerprint pinning, an optional PKCS#12 client
//! identity, and the error texts a person can act on.
//!
//! Chain validation is off on purpose: Murmur is self-signed by default, so a chain check is
//! meaningless, and the safety comes from pinning the leaf (see [`crate::trust`]). The handshake
//! SIGNATURES are still verified, so a pinned certificate proves nothing to someone who holds the
//! certificate but not its key.

use futures_util::future::BoxFuture;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

/// What a session dials.
#[derive(Debug, Clone)]
pub struct Target {
    /// Host name or address literal.
    pub host: String,
    /// Port.
    pub port: u16,
    /// PKCS#12 identity bytes, when the user has one.
    pub pfx: Option<Vec<u8>>,
    /// PKCS#12 passphrase.
    pub passphrase: Option<String>,
}

/// A byte stream the protocol runs over.
pub trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

/// An opened connection and the server's leaf certificate (DER), when it presented one.
pub struct Dialed {
    /// The stream.
    pub stream: Box<dyn Io>,
    /// The leaf certificate, for pinning.
    pub leaf_der: Option<Vec<u8>>,
}

/// Opens connections. The real one is [`TlsDialer`]; a test supplies an in-memory pipe. The error
/// is already the text to show.
pub trait Dialer: Send + Sync {
    /// Connects.
    fn dial(&self, target: &Target) -> BoxFuture<'static, Result<Dialed, String>>;
}

/// TCP + TLS.
#[derive(Debug, Default, Clone)]
pub struct TlsDialer;

/// Staggering between connection attempts to successive addresses (as Node's autoSelectFamily).
const ATTEMPT_DELAY: Duration = Duration::from_millis(250);

impl Dialer for TlsDialer {
    fn dial(&self, target: &Target) -> BoxFuture<'static, Result<Dialed, String>> {
        let target = target.clone();
        Box::pin(async move { dial_tls(&target).await })
    }
}

async fn dial_tls(t: &Target) -> Result<Dialed, String> {
    // A bad PKCS#12 surfaces first and synchronously, as it does from `tls.connect`.
    let config = client_config(t.pfx.as_deref(), t.passphrase.as_deref())?;
    let name = server_name(&t.host)?;
    let tcp = connect_tcp(&t.host, t.port)
        .await
        .map_err(|e| describe_io_error(&e))?;
    let _ = tcp.set_nodelay(true);
    let tls = TlsConnector::from(Arc::new(config))
        .connect(name, tcp)
        .await
        .map_err(|e| describe_io_error(&e))?;
    let leaf_der = tls
        .get_ref()
        .1
        .peer_certificates()
        .and_then(|c| c.first())
        .map(|c| c.as_ref().to_vec());
    Ok(Dialed {
        stream: Box::new(tls),
        leaf_der,
    })
}

/// SNI is sent only for a name; an address literal gets none (rustls omits it for an IP).
fn server_name(host: &str) -> Result<ServerName<'static>, String> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(ServerName::IpAddress(ip.into()));
    }
    // A bracketed IPv6 literal as people type it.
    if let Some(inner) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']'))
        && let Ok(ip) = inner.parse::<IpAddr>()
    {
        return Ok(ServerName::IpAddress(ip.into()));
    }
    ServerName::try_from(host.to_owned()).map_err(|_| format!("invalid host name: {host}"))
}

async fn connect_tcp(host: &str, port: u16) -> std::io::Result<TcpStream> {
    let bare = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((bare, port)).await?.collect();
    if addrs.is_empty() {
        return Err(std::io::Error::other(
            "failed to lookup address information: no addresses",
        ));
    }
    // Interleave the families, first family first: one broken family must not cost the timeout.
    let (mut v6, mut v4): (Vec<SocketAddr>, Vec<SocketAddr>) =
        addrs.iter().partition(|a| a.is_ipv6());
    let first_is_v6 = addrs[0].is_ipv6();
    let mut order = Vec::with_capacity(addrs.len());
    loop {
        let (a, b) = if first_is_v6 {
            (&mut v6, &mut v4)
        } else {
            (&mut v4, &mut v6)
        };
        if a.is_empty() && b.is_empty() {
            break;
        }
        if !a.is_empty() {
            order.push(a.remove(0));
        }
        if !b.is_empty() {
            order.push(b.remove(0));
        }
    }
    race_connect(order).await
}

async fn race_connect(addrs: Vec<SocketAddr>) -> std::io::Result<TcpStream> {
    use futures_util::stream::{FuturesUnordered, StreamExt};
    let mut attempts = FuturesUnordered::new();
    let mut pending = addrs.into_iter().peekable();
    let mut last_err: Option<std::io::Error> = None;
    loop {
        // Nothing in flight: start the next address at once (a failure does not wait out the delay).
        if attempts.is_empty() {
            match pending.next() {
                Some(addr) => attempts.push(TcpStream::connect(addr)),
                None => {
                    return Err(
                        last_err.unwrap_or_else(|| std::io::Error::other("connection failed"))
                    );
                }
            }
        }
        let more = pending.peek().is_some();
        tokio::select! {
            done = attempts.next() => match done {
                Some(Ok(s)) => return Ok(s),
                Some(Err(e)) => last_err = Some(e),
                None => {}
            },
            () = tokio::time::sleep(ATTEMPT_DELAY), if more => {
                if let Some(addr) = pending.next() {
                    attempts.push(TcpStream::connect(addr));
                }
            }
        }
    }
}

/// `describeSocketError`: the texts a person can act on.
pub fn describe_io_error(e: &std::io::Error) -> String {
    use std::io::ErrorKind;
    let msg = e.to_string();
    let lower = msg.to_ascii_lowercase();
    if lower.contains("failed to lookup address")
        || lower.contains("name or service not known")
        || lower.contains("nodename nor servname")
        || lower.contains("no address associated")
        || lower.contains("temporary failure in name resolution")
    {
        return "server not found — check the address".to_owned();
    }
    match e.kind() {
        ErrorKind::ConnectionRefused => {
            return "connection refused — check the address and port".to_owned();
        }
        ErrorKind::TimedOut => return "connection timed out".to_owned(),
        _ => {}
    }
    if msg.is_empty() {
        "connection failed".to_owned()
    } else {
        msg
    }
}

// ---- TLS configuration -------------------------------------------------------------------------------

fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

/// Accepts any certificate chain (the leaf is pinned afterwards) but verifies the handshake's
/// signatures.
#[derive(Debug)]
struct AcceptAnyChain {
    algs: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for AcceptAnyChain {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.algs)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algs)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algs.supported_schemes()
    }
}

/// The client config: any chain, and the user's PKCS#12 identity when there is one.
pub fn client_config(
    pfx: Option<&[u8]>,
    passphrase: Option<&str>,
) -> Result<rustls::ClientConfig, String> {
    let provider = provider();
    let builder = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AcceptAnyChain {
            algs: provider.signature_verification_algorithms,
        }));
    match pfx {
        None => Ok(builder.with_no_client_auth()),
        Some(bytes) => {
            let (chain, key) = load_identity(bytes, passphrase.unwrap_or(""))?;
            builder
                .with_client_auth_cert(chain, key)
                .map_err(|e| e.to_string())
        }
    }
}

/// The certificate chain and key of a PKCS#12 file. A passphrase that does not open it reads as
/// "wrong certificate passphrase", as OpenSSL's MAC and padding failures do.
pub fn load_identity(
    pfx: &[u8],
    passphrase: &str,
) -> Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>), String> {
    use p12_keystore::error::Error as P12;
    let ks = p12_keystore::KeyStore::from_pkcs12(
        pfx,
        passphrase,
        p12_keystore::Pkcs12ImportPolicy::Relaxed,
    )
    .map_err(|e| match e {
        P12::MacError(_) | P12::UnpadError => "wrong certificate passphrase".to_owned(),
        other => other.to_string(),
    })?;
    let (_, chain) = ks
        .private_key_chain()
        .ok_or_else(|| "the certificate file holds no private key".to_owned())?;
    let certs: Vec<CertificateDer<'static>> = chain
        .certs()
        .iter()
        .map(|c| CertificateDer::from(c.as_der().to_vec()))
        .collect();
    if certs.is_empty() {
        return Err("the certificate file holds no certificate".to_owned());
    }
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(chain.key().as_der().to_vec()));
    Ok((certs, key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mumble_03_sni_only_for_names() {
        assert!(matches!(
            server_name("192.168.1.10"),
            Ok(ServerName::IpAddress(_))
        ));
        assert!(matches!(server_name("::1"), Ok(ServerName::IpAddress(_))));
        assert!(matches!(server_name("[::1]"), Ok(ServerName::IpAddress(_))));
        assert!(matches!(
            server_name("mumble.example.com"),
            Ok(ServerName::DnsName(_))
        ));
        assert!(server_name("not a name").is_err());
    }

    #[test]
    fn mumble_11_error_texts() {
        use std::io::{Error, ErrorKind};
        assert_eq!(
            describe_io_error(&Error::from(ErrorKind::ConnectionRefused)),
            "connection refused — check the address and port"
        );
        assert_eq!(
            describe_io_error(&Error::from(ErrorKind::TimedOut)),
            "connection timed out"
        );
        assert_eq!(
            describe_io_error(&Error::other(
                "failed to lookup address information: Name or service not known"
            )),
            "server not found — check the address"
        );
        assert_eq!(describe_io_error(&Error::other("boom")), "boom");
    }

    #[test]
    fn mumble_03_a_garbage_identity_is_a_reported_error() {
        assert!(client_config(Some(b"not a pkcs12"), None).is_err());
    }
}
