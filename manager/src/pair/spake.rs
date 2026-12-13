//! SPAKE2 on ristretto255 with key confirmation bound to the Manager's certificate fingerprint (docs/pairing.md).
use curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT as G;
use curve25519_dalek::ristretto::{CompressedRistretto, RistrettoPoint};
use curve25519_dalek::scalar::Scalar;
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256, Sha512};

const LABEL: &str = "basalt-pair-v1";
pub const ALPHABET: &str = "23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
pub const CODE_LEN: usize = 9;

fn wide(parts: &[&[u8]]) -> [u8; 64] {
    let mut h = Sha512::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

pub fn point_m() -> RistrettoPoint {
    RistrettoPoint::from_uniform_bytes(&wide(&[format!("{LABEL} M").as_bytes()]))
}

pub fn point_n() -> RistrettoPoint {
    RistrettoPoint::from_uniform_bytes(&wide(&[format!("{LABEL} N").as_bytes()]))
}

/// The code as the user may type it: upper case, separators dropped. None when it is not a code.
#[cfg(test)]
pub fn normalize(code: &str) -> Option<String> {
    let c: String = code.chars().filter(|c| !matches!(c, ' ' | '-' | '.')).flat_map(|c| c.to_uppercase()).collect();
    (c.len() == CODE_LEN && c.chars().all(|ch| ALPHABET.contains(ch))).then_some(c)
}

/// A new random code.
pub fn new_code() -> String {
    let bytes: [u8; CODE_LEN] = rand::random();
    let a = ALPHABET.as_bytes();
    bytes.iter().map(|b| a[(*b as usize) % a.len()] as char).collect()
}

/// `KX49TMR2Q` as `KX4 9TM R2Q`.
pub fn display(code: &str) -> String {
    code.as_bytes().chunks(3).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join(" ")
}

pub fn password_scalar(code: &str) -> Scalar {
    Scalar::from_bytes_mod_order_wide(&wide(&[format!("{LABEL} w").as_bytes(), code.as_bytes()]))
}

pub fn random_scalar() -> Scalar {
    let b: [u8; 64] = rand::random();
    Scalar::from_bytes_mod_order_wide(&b)
}

pub fn decode_point(bytes: &[u8]) -> Option<RistrettoPoint> {
    CompressedRistretto::from_slice(bytes).ok()?.decompress()
}

/// The Manager's side of one exchange.
pub struct Server {
    pub y_msg: [u8; 32],
    pub ke: [u8; 32],
}

/// Answer the app's X for the normalized `code` with the secret scalar `y`. None when X is not a valid point.
pub fn server_respond(code: &str, x_msg: &[u8], y: Scalar) -> Option<Server> {
    let w = password_scalar(code);
    let x_point = decode_point(x_msg)?;
    let y_point = G * y + point_n() * w;
    let k = (x_point - point_m() * w) * y;
    let y_msg = y_point.compress().to_bytes();
    let x_bytes: [u8; 32] = x_msg.try_into().ok()?;
    Some(Server { y_msg, ke: session_key(&x_bytes, &y_msg, &k.compress().to_bytes(), &w) })
}

/// The app's side: X for `code` and secret `x`.
#[cfg(test)]
pub fn client_message(code: &str, x: Scalar) -> [u8; 32] {
    (G * x + point_m() * password_scalar(code)).compress().to_bytes()
}

/// The app's Ke from the Manager's Y. None when Y is not a valid point.
#[cfg(test)]
pub fn client_key(code: &str, x: Scalar, y_msg: &[u8]) -> Option<[u8; 32]> {
    let w = password_scalar(code);
    let y_point = decode_point(y_msg)?;
    let k = (y_point - point_n() * w) * x;
    let x_msg = client_message(code, x);
    let y_bytes: [u8; 32] = y_msg.try_into().ok()?;
    Some(session_key(&x_msg, &y_bytes, &k.compress().to_bytes(), &w))
}

fn session_key(x: &[u8; 32], y: &[u8; 32], k: &[u8; 32], w: &Scalar) -> [u8; 32] {
    let full = wide(&[format!("{LABEL} key").as_bytes(), x, y, k, w.as_bytes()]);
    full[..32].try_into().expect("32 of 64 bytes")
}

/// HMAC-SHA256(Ke, role || fingerprint): `role` is "server" or "client".
pub fn confirm(ke: &[u8; 32], role: &str, fingerprint: &[u8; 32]) -> [u8; 32] {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(ke).expect("any key length");
    mac.update(role.as_bytes());
    mac.update(fingerprint);
    mac.finalize().into_bytes().into()
}

/// Constant-time check of a confirmation the other side sent.
pub fn confirm_matches(ke: &[u8; 32], role: &str, fingerprint: &[u8; 32], got: &[u8]) -> bool {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(ke).expect("any key length");
    mac.update(role.as_bytes());
    mac.update(fingerprint);
    mac.verify_slice(got).is_ok()
}

/// SHA-256 of a certificate's DER encoding.
#[cfg(test)]
pub fn fingerprint(der: &[u8]) -> [u8; 32] {
    Sha256::digest(der).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scalar_hex(h: &str) -> Scalar {
        let b: [u8; 32] = hex::decode(h).unwrap().try_into().unwrap();
        Scalar::from_canonical_bytes(b).unwrap()
    }

    #[test]
    fn both_sides_agree_and_confirm() {
        let code = normalize("kx4 9tm-r2q").unwrap();
        let fp = fingerprint(b"cert");
        let (x, y) = (random_scalar(), random_scalar());
        let x_msg = client_message(&code, x);
        let server = server_respond(&code, &x_msg, y).unwrap();
        let ke = client_key(&code, x, &server.y_msg).unwrap();
        assert_eq!(ke, server.ke);
        assert!(confirm_matches(&ke, "server", &fp, &confirm(&server.ke, "server", &fp)));
        assert!(confirm_matches(&server.ke, "client", &fp, &confirm(&ke, "client", &fp)));
    }

    #[test]
    fn wrong_code_or_relayed_certificate_fails() {
        let fp = fingerprint(b"cert");
        let (x, y) = (random_scalar(), random_scalar());
        let server = server_respond("KX49TMR2Q", &client_message("KX49TMR2R", x), y).unwrap();
        let ke = client_key("KX49TMR2R", x, &server.y_msg).unwrap();
        assert_ne!(ke, server.ke);
        assert!(!confirm_matches(&ke, "server", &fp, &confirm(&server.ke, "server", &fp)));
        let other = fingerprint(b"relay cert");
        let server = server_respond("KX49TMR2Q", &client_message("KX49TMR2Q", x), y).unwrap();
        assert!(!confirm_matches(&server.ke, "server", &other, &confirm(&server.ke, "server", &fp)));
    }

    #[test]
    fn codes_normalize_and_display() {
        assert_eq!(normalize("kx4.9tm r2q").as_deref(), Some("KX49TMR2Q"));
        assert_eq!(normalize("KX49TMR2"), None);
        assert_eq!(normalize("KX49TMR2O"), None);
        assert_eq!(display("KX49TMR2Q"), "KX4 9TM R2Q");
        assert!(normalize(&new_code()).is_some());
    }

    #[test]
    fn invalid_points_are_refused() {
        assert!(server_respond("KX49TMR2Q", &[0xff; 32], random_scalar()).is_none());
        assert!(client_key("KX49TMR2Q", random_scalar(), &[1u8; 5]).is_none());
    }

    #[test]
    fn matches_the_shared_vector() {
        let v: serde_json::Value = serde_json::from_str(include_str!("vector.json")).unwrap();
        let s = |k: &str| v[k].as_str().unwrap().to_string();
        let code = s("code");
        let (x, y) = (scalar_hex(&s("x")), scalar_hex(&s("y")));
        let fp: [u8; 32] = hex::decode(s("fp")).unwrap().try_into().unwrap();
        let x_msg = client_message(&code, x);
        assert_eq!(hex::encode(x_msg), s("X"));
        let server = server_respond(&code, &x_msg, y).unwrap();
        assert_eq!(hex::encode(server.y_msg), s("Y"));
        assert_eq!(hex::encode(server.ke), s("Ke"));
        assert_eq!(hex::encode(confirm(&server.ke, "server", &fp)), s("server_confirm"));
        assert_eq!(hex::encode(confirm(&server.ke, "client", &fp)), s("client_confirm"));
        let w = password_scalar(&code);
        let k = (decode_point(&x_msg).unwrap() - point_m() * w) * y;
        assert_eq!(hex::encode(k.compress().to_bytes()), s("K"));
    }
}
