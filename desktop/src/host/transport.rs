use super::*;
use futures_util::StreamExt;
use reqwest::{Client, Response};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{WebPkiSupportedAlgorithms, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, SignatureScheme};
use sha2::{Digest, Sha256};
use std::sync::OnceLock;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

#[derive(Debug)]
struct Pin {
    expected: Option<String>,
    seen: Arc<OnceLock<String>>,
    algs: WebPkiSupportedAlgorithms,
}
impl ServerCertVerifier for Pin {
    fn verify_server_cert(
        &self,
        cert: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let actual = hex::encode(Sha256::digest(cert.as_ref()));
        let pin = self.expected.as_ref().unwrap_or_else(|| self.seen.get_or_init(|| actual.clone()));
        if !pin.eq_ignore_ascii_case(&actual) {
            return Err(rustls::Error::General("The Manager certificate does not match the paired machine.".into()));
        }
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(m, c, d, &self.algs)
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(m, c, d, &self.algs)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algs.supported_schemes()
    }
}
pub struct Remote {
    pub ep: V,
    tls: Arc<ClientConfig>,
    seen: Arc<OnceLock<String>>,
    client: Client,
    authority: String,
}
pub fn http() -> reqwest::ClientBuilder {
    Client::builder()
        .http1_only()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
}
pub async fn decode(response: Response) -> Result<V> {
    let status = response.status();
    let raw = response.bytes().await?;
    if raw.is_empty() && status.is_success() {
        return Ok(V::Null);
    }
    let value = serde_json::from_slice::<V>(&raw);
    if !status.is_success() {
        if let Ok(doc) = &value
            && let Some(msg) = doc["error"].as_str().or_else(|| doc["error"]["message"].as_str())
        {
            bail!("{msg}")
        }
        bail!("HTTP {status}: {}", String::from_utf8_lossy(&raw[..raw.len().min(300)]))
    }
    Ok(value?)
}
impl Remote {
    pub fn new(ep: V) -> Result<Self> {
        let host = text(&ep["host"]);
        ensure!(
            !host.is_empty()
                && !host.contains(['@', '/', '?', '#', '\\', '[', ']'])
                && !host.chars().any(char::is_whitespace),
            "Invalid Manager host."
        );
        let port = port(&ep["port"])?;
        let authority = if host.contains(':') {
            host.parse::<std::net::Ipv6Addr>()?;
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        };
        let expected = ep["fingerprint"].as_str().map(str::to_owned);
        ensure!(expected.is_some() || ep["token"].is_null(), "A paired machine needs its certificate fingerprint.");
        let seen = Arc::new(OnceLock::new());
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let algs = provider.signature_verification_algorithms;
        let tls = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Pin { expected, seen: seen.clone(), algs }))
            .with_no_client_auth();
        let client = http().tls_backend_preconfigured(tls.clone()).build()?;
        Ok(Self { ep, tls: Arc::new(tls), client, seen, authority })
    }
    pub fn fingerprint(&self) -> Result<&str> {
        self.seen.get().map(String::as_str).context("No Manager certificate.")
    }
    pub async fn call(&self, method: &str, path: &str, body: &V) -> Result<V> {
        ensure!(path.starts_with("/m/") || path.starts_with("/v1/"), "Invalid Manager route.");
        let response = self.send(method, path, body).await?;
        // The engine can answer 401 too, through the Manager, so ask the Manager itself.
        if self.refused(response.status()) && self.refused(self.send("GET", "/m/v1/devices", &V::Null).await?.status())
        {
            bail!(Keychain::Gone);
        }
        decode(response).await
    }
    async fn send(&self, method: &str, path: &str, body: &V) -> Result<Response> {
        let mut req = self.client.request(method.parse()?, format!("https://{}{path}", self.authority));
        if let Some(t) = self.ep["token"].as_str() {
            req = req.bearer_auth(t);
        }
        if !body.is_null() {
            req = req.json(body);
        }
        Ok(req.send().await?)
    }
    fn refused(&self, status: reqwest::StatusCode) -> bool {
        status == reqwest::StatusCode::UNAUTHORIZED && self.ep["token"].is_string()
    }
    pub async fn stream(&self, out: &Events) -> Result<()> {
        let host = text(&self.ep["host"]);
        let sock = tokio::net::TcpStream::connect((host, port(&self.ep["port"])?)).await?;
        let tls = tokio_rustls::TlsConnector::from(self.tls.clone())
            .connect(ServerName::try_from(host.to_owned())?, sock)
            .await?;
        let mut req = format!("wss://{}/m/v1/stream", self.authority).into_client_request()?;
        req.headers_mut().insert("Authorization", format!("Bearer {}", text(&self.ep["token"])).parse()?);
        let (mut ws, _) = match tokio_tungstenite::client_async(req, tls).await {
            Err(tokio_tungstenite::tungstenite::Error::Http(r)) if self.refused(r.status()) => bail!(Keychain::Gone),
            opened => opened?,
        };
        push(out, "stream:status", json!({"state":"open"})).await?;
        while let Some(packet) = ws.next().await {
            // a Manager that ends without closing the connection, as when its computer shuts down
            let Ok(packet) = packet.inspect_err(|e| eprintln!("Manager stream: {e}")) else { break };
            if packet.is_text() || packet.is_binary() {
                push(out, "stream:message", serde_json::from_slice(&packet.into_data())?).await?;
            }
        }
        bail!("The Manager disconnected.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paired_connections_cannot_send_a_token_without_a_pin() {
        assert!(Remote::new(json!({"host":"box","port":7443,"token":"test"})).is_err());
        assert!(Remote::new(json!({"host":"box/path","port":7443})).is_err());
    }
    #[test]
    fn first_contact_and_paired_connections_reject_certificate_changes() {
        let cert = CertificateDer::from(b"fixture".as_slice());
        let other = CertificateDer::from(b"changed".as_slice());
        let name = ServerName::try_from("localhost").unwrap();
        for expected in [None, Some(hex::encode(Sha256::digest(cert.as_ref())))] {
            #[allow(deprecated)]
            let algs = rustls::crypto::ring::default_provider().signature_verification_algorithms;
            let pin = Pin { expected, seen: Arc::default(), algs };
            assert!(pin.verify_server_cert(&cert, &[], &name, &[], UnixTime::now()).is_ok());
            assert!(pin.verify_server_cert(&other, &[], &name, &[], UnixTime::now()).is_err());
        }
    }
}
