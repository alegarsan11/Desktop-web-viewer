//! Autenticación delegada: JWT HS256 firmado por la aplicación que incrusta el visor.
//!
//! El servicio solo comprueba firma, caducidad y el claim `mode` (`control` | `view`).
//! Quién controla y cuándo lo decide la otra aplicación (ver docs/integracion-iframe.md).

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

/// Margen para relojes desajustados entre la app padre y el host.
const LEEWAY_S: i64 = 30;
pub const MIN_SECRET_LEN: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Control,
    #[default]
    View,
    /// Solo para la API de administración (backend de la app padre), nunca para ver/controlar.
    Admin,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claims {
    pub exp: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nbf: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub: Option<String>,
    #[serde(default)]
    pub mode: Mode,
}

#[derive(Debug, PartialEq)]
pub enum AuthError {
    Malformed,
    Algorithm,
    Signature,
    Expired,
    NotYetValid,
}

#[derive(Deserialize)]
struct Header {
    alg: String,
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn verify(token: &str, secret: &[u8], now: i64) -> Result<Claims, AuthError> {
    let mut parts = token.split('.');
    let (Some(h), Some(p), Some(s), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(AuthError::Malformed);
    };
    let header: Header = serde_json::from_slice(&B64.decode(h).map_err(|_| AuthError::Malformed)?)
        .map_err(|_| AuthError::Malformed)?;
    // Solo HS256: evita los ataques de "alg: none" o confusión de algoritmo.
    if header.alg != "HS256" {
        return Err(AuthError::Algorithm);
    }
    let sig = B64.decode(s).map_err(|_| AuthError::Malformed)?;
    let mut mac = HmacSha256::new_from_slice(secret).map_err(|_| AuthError::Signature)?;
    mac.update(h.as_bytes());
    mac.update(b".");
    mac.update(p.as_bytes());
    mac.verify_slice(&sig).map_err(|_| AuthError::Signature)?; // comparación en tiempo constante
    let claims: Claims = serde_json::from_slice(&B64.decode(p).map_err(|_| AuthError::Malformed)?)
        .map_err(|_| AuthError::Malformed)?;
    if now > claims.exp + LEEWAY_S {
        return Err(AuthError::Expired);
    }
    if matches!(claims.nbf, Some(nbf) if now + LEEWAY_S < nbf) {
        return Err(AuthError::NotYetValid);
    }
    Ok(claims)
}

/// Firma un token (para pruebas y para el subcomando `token`; en producción lo emite la app padre).
pub fn sign(claims: &Claims, secret: &[u8]) -> String {
    let h = B64.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
    let p = B64.encode(serde_json::to_vec(claims).expect("claims serializables"));
    let mut mac =
        HmacSha256::new_from_slice(secret).expect("HMAC acepta cualquier longitud de clave");
    mac.update(h.as_bytes());
    mac.update(b".");
    mac.update(p.as_bytes());
    let s = B64.encode(mac.finalize().into_bytes());
    format!("{h}.{p}.{s}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &[u8] = b"0123456789abcdef0123456789abcdef";

    fn claims(exp: i64, mode: Mode) -> Claims {
        Claims {
            exp,
            nbf: None,
            sub: Some("ana".into()),
            mode,
        }
    }

    #[test]
    fn roundtrip() {
        let t = sign(&claims(1000, Mode::Control), SECRET);
        let c = verify(&t, SECRET, 900).unwrap();
        assert_eq!(c.mode, Mode::Control);
        assert_eq!(c.sub.as_deref(), Some("ana"));
    }

    #[test]
    fn rejects_expired_wrong_key_and_tampering() {
        let t = sign(&claims(1000, Mode::View), SECRET);
        assert_eq!(
            verify(&t, SECRET, 1000 + LEEWAY_S + 1).unwrap_err(),
            AuthError::Expired
        );
        assert_eq!(
            verify(&t, b"otra-clave-otra-clave-otra-clave", 900).unwrap_err(),
            AuthError::Signature
        );
        // Cambiar el payload a mode=control sin re-firmar
        let parts: Vec<&str> = t.split('.').collect();
        let forged = B64.encode(serde_json::to_vec(&claims(1000, Mode::Control)).unwrap());
        assert_eq!(
            verify(
                &format!("{}.{}.{}", parts[0], forged, parts[2]),
                SECRET,
                900
            )
            .unwrap_err(),
            AuthError::Signature
        );
        assert_eq!(verify("a.b", SECRET, 0).unwrap_err(), AuthError::Malformed);
    }

    #[test]
    fn rejects_alg_none() {
        let h = B64.encode(br#"{"alg":"none"}"#);
        let p = B64.encode(br#"{"exp":99999999999,"mode":"control"}"#);
        assert_eq!(
            verify(&format!("{h}.{p}."), SECRET, 0).unwrap_err(),
            AuthError::Algorithm
        );
    }

    #[test]
    fn mode_defaults_to_view() {
        let p = B64.encode(br#"{"exp":2000}"#);
        let h = B64.encode(br#"{"alg":"HS256"}"#);
        let mut mac = HmacSha256::new_from_slice(SECRET).unwrap();
        mac.update(format!("{h}.{p}").as_bytes());
        let s = B64.encode(mac.finalize().into_bytes());
        assert_eq!(
            verify(&format!("{h}.{p}.{s}"), SECRET, 1000).unwrap().mode,
            Mode::View
        );
    }
}
