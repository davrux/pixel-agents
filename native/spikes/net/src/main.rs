use std::sync::Arc;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerifier, ServerCertVerified};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme, Error};

#[derive(Debug)]
struct Tofu { inner: rustls_platform_verifier::Verifier }
impl ServerCertVerifier for Tofu {
    fn verify_server_cert(&self, e: &CertificateDer<'_>, i: &[CertificateDer<'_>], n: &ServerName<'_>, o: &[u8], t: UnixTime) -> Result<ServerCertVerified, Error> {
        self.inner.verify_server_cert(e, i, n, o, t)
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> { self.inner.verify_tls12_signature(m, c, d) }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> { self.inner.verify_tls13_signature(m, c, d) }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> { self.inner.supported_verify_schemes() }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let v = rustls_platform_verifier::Verifier::new(provider.clone()).unwrap();
    let cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions().unwrap()
        .dangerous().with_custom_certificate_verifier(Arc::new(Tofu { inner: v }))
        .with_no_client_auth();
    let connector = tokio_rustls::TlsConnector::from(Arc::new(cfg));
    let url: url::Url = "wss://localhost/".parse().unwrap();
    let _b = yawc::WebSocket::connect(url).with_connector(connector);
    let f = std::fs::File::open("/dev/null").unwrap();
    let _ = { use fs4::FileExt; FileExt::try_lock(&f) };
    let _ = interprocess::local_socket::ToNsName::to_ns_name::<interprocess::local_socket::GenericNamespaced>("pa");
    let _ = self_update::backends::github::Update::configure();
}

