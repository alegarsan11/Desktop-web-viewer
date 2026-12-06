//! Mensajes del DataChannel (JSON, versión 1).
//!
//! Coordenadas normalizadas a 0..=1 sobre el vídeo (no sobre la ventana del navegador).

use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "t")]
pub enum Msg {
    /// Dedo apoyado. `id` es el `pointerId` del navegador.
    #[serde(rename = "td")]
    TouchDown { id: u32, x: f64, y: f64 },
    #[serde(rename = "tm")]
    TouchMove { id: u32, x: f64, y: f64 },
    #[serde(rename = "tu")]
    TouchUp { id: u32 },
    #[serde(rename = "tc")]
    TouchCancel { id: u32 },
    /// Ratón: mover, botón abajo/arriba (0 izq, 1 central, 2 der), rueda en píxeles (convención del navegador).
    #[serde(rename = "m")]
    Move { x: f64, y: f64 },
    #[serde(rename = "d")]
    Down { x: f64, y: f64, b: u8 },
    #[serde(rename = "u")]
    Up { x: f64, y: f64, b: u8 },
    #[serde(rename = "w")]
    Wheel { dx: f64, dy: f64 },
    /// Teclado: `KeyboardEvent.code` (independiente de la distribución de teclado).
    #[serde(rename = "kd")]
    KeyDown { c: String },
    #[serde(rename = "ku")]
    KeyUp { c: String },
    /// Suelta todo lo pulsado (p. ej. al perder el foco la pestaña).
    #[serde(rename = "ra")]
    ReleaseAll,
    /// Eco para medir RTT de la entrada.
    #[serde(rename = "ping")]
    Ping { ts: f64 },
}

#[derive(Debug, PartialEq)]
pub enum ParseError {
    TooLong,
    Json(String),
    BadValue(&'static str),
}

pub const MAX_MSG_LEN: usize = 256;
pub const MAX_WHEEL: f64 = 10_000.0;

fn coord(v: f64) -> Result<f64, ParseError> {
    if v.is_finite() {
        Ok(v.clamp(0.0, 1.0))
    } else {
        Err(ParseError::BadValue("coordenada no finita"))
    }
}

impl Msg {
    /// Parsea y valida. Las coordenadas fuera de rango se recortan; las no finitas se rechazan.
    pub fn parse(s: &str) -> Result<Msg, ParseError> {
        if s.len() > MAX_MSG_LEN {
            return Err(ParseError::TooLong);
        }
        let m: Msg = serde_json::from_str(s).map_err(|e| ParseError::Json(e.to_string()))?;
        Ok(match m {
            Msg::TouchDown { id, x, y } => Msg::TouchDown {
                id,
                x: coord(x)?,
                y: coord(y)?,
            },
            Msg::TouchMove { id, x, y } => Msg::TouchMove {
                id,
                x: coord(x)?,
                y: coord(y)?,
            },
            Msg::Move { x, y } => Msg::Move {
                x: coord(x)?,
                y: coord(y)?,
            },
            Msg::Down { x, y, b } if b <= 2 => Msg::Down {
                x: coord(x)?,
                y: coord(y)?,
                b,
            },
            Msg::Up { x, y, b } if b <= 2 => Msg::Up {
                x: coord(x)?,
                y: coord(y)?,
                b,
            },
            Msg::Down { .. } | Msg::Up { .. } => return Err(ParseError::BadValue("botón")),
            Msg::Wheel { dx, dy } => {
                if !dx.is_finite() || !dy.is_finite() {
                    return Err(ParseError::BadValue("rueda no finita"));
                }
                Msg::Wheel {
                    dx: dx.clamp(-MAX_WHEEL, MAX_WHEEL),
                    dy: dy.clamp(-MAX_WHEEL, MAX_WHEEL),
                }
            }
            other => other,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_touch() {
        assert_eq!(
            Msg::parse(r#"{"t":"td","id":3,"x":0.5,"y":0.25}"#).unwrap(),
            Msg::TouchDown {
                id: 3,
                x: 0.5,
                y: 0.25
            }
        );
        assert_eq!(
            Msg::parse(r#"{"t":"tu","id":3}"#).unwrap(),
            Msg::TouchUp { id: 3 }
        );
    }

    #[test]
    fn clamps_coordinates() {
        assert_eq!(
            Msg::parse(r#"{"t":"m","x":-2,"y":7}"#).unwrap(),
            Msg::Move { x: 0.0, y: 1.0 }
        );
    }

    #[test]
    fn rejects_bad_input() {
        assert!(Msg::parse(r#"{"t":"d","x":0,"y":0,"b":9}"#).is_err());
        assert!(Msg::parse(r#"{"t":"nope"}"#).is_err());
        assert!(Msg::parse(&"x".repeat(MAX_MSG_LEN + 1)).is_err());
        assert!(Msg::parse(r#"{"t":"td","id":-1,"x":0,"y":0}"#).is_err());
    }

    #[test]
    fn parses_ping_and_release_all() {
        assert_eq!(
            Msg::parse(r#"{"t":"ping","ts":1}"#).unwrap(),
            Msg::Ping { ts: 1.0 }
        );
        assert_eq!(Msg::parse(r#"{"t":"ra"}"#).unwrap(), Msg::ReleaseAll);
    }
}
