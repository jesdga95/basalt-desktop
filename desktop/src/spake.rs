//! The app's side of SPAKE2 pairing (docs/pairing.md): ristretto255, key confirmation bound to the Manager's
//! certificate fingerprint. The math mirrors `manager/src/pair/spake.rs` so both sides agree; the shared test
//! vector in `manager/src/pair/vector.json` pins it.

use curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT as G;
use curve25519_dalek::ristretto::{CompressedRistretto, RistrettoPoint};
use curve25519_dalek::scalar::Scalar;
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha512};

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

fn point_m() -> RistrettoPoint {
    RistrettoPoint::from_uniform_bytes(&wide(&[format!("{LABEL} M").as_bytes()]))
}

fn point_n() -> RistrettoPoint {
    RistrettoPoint::from_uniform_bytes(&wide(&[format!("{LABEL} N").as_bytes()]))
}

/// The code as the user may type it: upper case, separators dropped. None when it is not a code.
pub fn normalize(code: &str) -> Option<String> {
    let c: String = code.chars().filter(|c| !matches!(c, ' ' | '-' | '.')).flat_map(|c| c.to_uppercase()).collect();
    (c.len() == CODE_LEN && c.chars().all(|ch| ALPHABET.contains(ch))).then_some(c)
}

pub fn password_scalar(code: &str) -> Scalar {
    Scalar::from_bytes_mod_order_wide(&wide(&[format!("{LABEL} w").as_bytes(), code.as_bytes()]))
}

pub fn random_scalar() -> Scalar {
    let mut b = [0u8; 64];
    crate::pinned::fill_random_pub(&mut b);
    Scalar::from_bytes_mod_order_wide(&b)
}

pub fn decode_point(bytes: &[u8]) -> Option<RistrettoPoint> {
    CompressedRistretto::from_slice(bytes).ok()?.decompress()
}

/// The app's first message: `X = x·G + w·M` for `code` and secret `x`.
pub fn client_message(code: &str, x: Scalar) -> [u8; 32] {
    (G * x + point_m() * password_scalar(code)).compress().to_bytes()
}

/// The app's session key from the Manager's Y: `K = x·(Y − w·N)`, then the shared KDF. None when Y is invalid.
pub fn client_key(code: &str, x: Scalar, x_msg: &[u8; 32], y_msg: &[u8]) -> Option<[u8; 32]> {
    let w = password_scalar(code);
    let y_point = decode_point(y_msg)?;
    let k = (y_point - point_n() * w) * x;
    let y_bytes: [u8; 32] = y_msg.try_into().ok()?;
    let full = wide(&[format!("{LABEL} key").as_bytes(), x_msg, &y_bytes, &k.compress().to_bytes(), w.as_bytes()]);
    Some(full[..32].try_into().expect("32 of 64 bytes"))
}

/// HMAC-SHA256(Ke, role || fingerprint): `role` is "server" or "client".
pub fn confirm(ke: &[u8; 32], role: &str, fingerprint: &[u8; 32]) -> [u8; 32] {
    let mut mac = <Hmac<sha2::Sha256> as KeyInit>::new_from_slice(ke).expect("any key length");
    mac.update(role.as_bytes());
    mac.update(fingerprint);
    mac.finalize().into_bytes().into()
}

/// Constant-time check of a confirmation the other side sent.
pub fn confirm_matches(ke: &[u8; 32], role: &str, fingerprint: &[u8; 32], got: &[u8]) -> bool {
    let mut mac = <Hmac<sha2::Sha256> as KeyInit>::new_from_slice(ke).expect("any key length");
    mac.update(role.as_bytes());
    mac.update(fingerprint);
    mac.verify_slice(got).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex_decode(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    fn hex_encode(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    fn scalar_hex(h: &str) -> Scalar {
        let b: [u8; 32] = hex_decode(h).try_into().unwrap();
        Scalar::from_canonical_bytes(b).unwrap()
    }

    #[test]
    fn matches_the_shared_vector() {
        let v: serde_json::Value = serde_json::from_str(include_str!("../../manager/src/pair/vector.json")).unwrap();
        let s = |k: &str| v[k].as_str().unwrap().to_string();
        let code = s("code");
        let x = scalar_hex(&s("x"));
        let y = scalar_hex(&s("y"));
        let fp: [u8; 32] = hex_decode(&s("fp")).try_into().unwrap();
        let x_msg = client_message(&code, x);
        assert_eq!(hex_encode(&x_msg), s("X"));
        // The Manager's Y and K from the vector, rebuilt with its scalar.
        let y_msg = (G * y + point_n() * password_scalar(&code)).compress().to_bytes();
        assert_eq!(hex_encode(&y_msg), s("Y"));
        let ke = client_key(&code, x, &x_msg, &y_msg).unwrap();
        assert_eq!(hex_encode(&ke), s("Ke"));
        assert_eq!(hex_encode(&confirm(&ke, "server", &fp)), s("server_confirm"));
        assert_eq!(hex_encode(&confirm(&ke, "client", &fp)), s("client_confirm"));
        assert!(confirm_matches(&ke, "server", &fp, &hex_decode(&s("server_confirm"))));
    }

    #[test]
    fn codes_normalize() {
        assert_eq!(normalize("kx4 9tm-r2q").as_deref(), Some("KX49TMR2Q"));
        assert_eq!(normalize("KX49TMR2"), None);
        assert_eq!(normalize("KX49TMR2O"), None);
    }
}
