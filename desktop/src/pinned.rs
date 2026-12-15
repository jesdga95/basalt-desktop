//! HTTPS and WebSocket to a Manager whose self-signed certificate is pinned by the SHA-256 of its DER encoding.
//! The pin is checked during the handshake, before any request byte (the Authorization header included) is
//! written to a server that is not the pinned one — the same rule `app/src/main/pinned.ts` enforced.

use std::sync::{Arc, Mutex};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified};
use rustls::crypto::WebPkiSupportedAlgorithms;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, Error, SignatureScheme};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

use crate::http1;

pub fn fingerprint_of(der: &[u8]) -> String {
    let digest = Sha256::digest(der);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// The fingerprint seen on the latest connection, and the pin to require (`None` is first contact, pairing).
#[derive(Clone, Debug)]
pub struct Pin {
    pub want: Option<String>,
    pub seen: Arc<Mutex<Option<String>>>,
}

impl Pin {
    pub fn new(want: Option<String>) -> Self {
        Pin { want, seen: Arc::new(Mutex::new(None)) }
    }

    pub fn seen(&self) -> Option<String> {
        self.seen.lock().unwrap().clone()
    }
}

#[derive(Debug)]
struct PinVerifier {
    pin: Pin,
    algs: WebPkiSupportedAlgorithms,
}

impl rustls::client::danger::ServerCertVerifier for PinVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        let fp = fingerprint_of(end_entity);
        *self.pin.seen.lock().unwrap() = Some(fp.clone());
        if let Some(want) = &self.pin.want {
            if want.to_ascii_lowercase() != fp {
                return Err(Error::General(
                    "The certificate is not the one this machine was paired with. Someone may be intercepting the connection, or the Manager's data was reset: pair the machine again.".into(),
                ));
            }
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.algs)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algs)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algs.mapping.iter().map(|(s, _)| *s).collect()
    }
}

#[allow(deprecated)] // ring::default_provider: the pinned verifier needs the ring algorithms; post-quantum groups are not offered to a self-signed Manager.
fn client_config(pin: Pin) -> Arc<rustls::ClientConfig> {
    let provider = rustls::crypto::ring::default_provider();
    let verifier = Arc::new(PinVerifier { algs: provider.signature_verification_algorithms, pin });
    Arc::new(
        rustls::ClientConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()
            .expect("rustls: supported TLS versions")
            .dangerous()
            .with_custom_certificate_verifier(verifier)
            .with_no_client_auth(),
    )
}

/// Connect over TCP and complete the pinned TLS handshake.
pub async fn connect_tls(
    host: &str,
    port: u16,
    pin: Pin,
) -> Result<tokio_rustls::client::TlsStream<TcpStream>, String> {
    let tcp = TcpStream::connect((host, port)).await.map_err(|e| format!("connect {host}:{port}: {e}"))?;
    let name = ServerName::try_from(host.to_string()).map_err(|e| e.to_string())?;
    tokio_rustls::TlsConnector::from(client_config(pin))
        .connect(name, tcp)
        .await
        .map_err(|e| format!("TLS to {host}:{port}: {e}"))
}

/// One request to a Manager, over a fresh pinned connection, read whole.
pub async fn request(
    host: &str,
    port: u16,
    pin: Pin,
    method: &str,
    path: &str,
    headers: &[(String, String)],
    body: Option<&[u8]>,
) -> Result<http1::Response, String> {
    let stream = connect_tls(host, port, pin).await?;
    http1::request(stream, method, path, &format!("{host}:{port}"), headers, body).await
}

/// A WebSocket client for `GET /m/v1/stream`: the upgrade handshake, then text messages. Client frames are
/// masked, as the protocol requires; server frames are read whole (the Manager sends whole messages).
pub struct Ws<S> {
    inner: BufReader<S>,
}

impl<S: AsyncRead + AsyncWrite + Unpin> Ws<S> {
    /// The next whole text message, skipping pings (answered with pongs); `None` when the stream ends.
    pub async fn next_text(&mut self) -> Option<String> {
        loop {
            let (opcode, payload) = self.read_frame().await?;
            match opcode {
                1 | 2 => return Some(String::from_utf8_lossy(&payload).to_string()),
                9 => {
                    let _ = write_frame(&mut self.inner, 10, &payload).await;
                }
                8 => return None,
                _ => {}
            }
        }
    }

    async fn read_frame(&mut self) -> Option<(u8, Vec<u8>)> {
        let mut h = [0u8; 2];
        self.inner.read_exact(&mut h).await.ok()?;
        let opcode = h[0] & 0x0f;
        let masked = h[1] & 0x80 != 0;
        let mut len = (h[1] & 0x7f) as u64;
        if len == 126 {
            let mut b = [0u8; 2];
            self.inner.read_exact(&mut b).await.ok()?;
            len = u16::from_be_bytes(b) as u64;
        } else if len == 127 {
            let mut b = [0u8; 8];
            self.inner.read_exact(&mut b).await.ok()?;
            len = u64::from_be_bytes(b);
        }
        let mut mask = [0u8; 4];
        if masked {
            self.inner.read_exact(&mut mask).await.ok()?;
        }
        let mut payload = vec![0u8; len as usize];
        self.inner.read_exact(&mut payload).await.ok()?;
        if masked {
            for (i, by) in payload.iter_mut().enumerate() {
                *by ^= mask[i % 4];
            }
        }
        Some((opcode, payload))
    }
}

async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, opcode: u8, payload: &[u8]) -> Result<(), String> {
    let mut head = vec![0x80 | opcode];
    let len = payload.len();
    if len < 126 {
        head.push(0x80 | len as u8);
    } else if len <= 0xffff {
        head.push(0x80 | 126);
        head.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        head.push(0x80 | 127);
        head.extend_from_slice(&(len as u64).to_be_bytes());
    }
    let mut mask = [0u8; 4];
    fill_random(&mut mask);
    head.extend_from_slice(&mask);
    w.write_all(&head).await.map_err(|e| e.to_string())?;
    let masked: Vec<u8> = payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]).collect();
    w.write_all(&masked).await.map_err(|e| e.to_string())?;
    w.flush().await.map_err(|e| e.to_string())
}

pub fn fill_random_pub(buf: &mut [u8]) {
    fill_random(buf);
}

fn fill_random(buf: &mut [u8]) {
    use std::io::Read;
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(buf);
    }
}

/// Connect the Manager's stream WebSocket over pinned TLS. The returned socket yields text messages.
pub async fn connect_ws(
    host: &str,
    port: u16,
    pin: Pin,
    path: &str,
    headers: &[(String, String)],
) -> Result<Ws<tokio_rustls::client::TlsStream<TcpStream>>, String> {
    let stream = connect_tls(host, port, pin).await?;
    let mut stream = BufReader::new(stream);
    let mut key = [0u8; 16];
    fill_random(&mut key);
    use base64::{engine::general_purpose::STANDARD, Engine};
    let mut head = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {}\r\nSec-WebSocket-Version: 13\r\n",
        STANDARD.encode(key)
    );
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await.map_err(|e| e.to_string())?;
    stream.flush().await.map_err(|e| e.to_string())?;
    let mut status = String::new();
    stream.read_line(&mut status).await.map_err(|e| e.to_string())?;
    if !status.contains("101") {
        return Err(format!("the Manager refused the stream: {}", status.trim()));
    }
    loop {
        let mut l = String::new();
        let n = stream.read_line(&mut l).await.map_err(|e| e.to_string())?;
        if n == 0 || l == "\r\n" {
            break;
        }
    }
    Ok(Ws { inner: stream })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_is_sha256_hex() {
        // SHA-256 of the empty input, a known value.
        assert_eq!(fingerprint_of(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    }
}
