//! Configuración (TOML). Todos los campos tienen valor por defecto: un fichero vacío es válido.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub server: Server,
    pub video: Video,
    pub webrtc: WebRtc,
    pub input: Input,
    pub auth: Auth,
    pub embed: Embed,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Server {
    pub bind: SocketAddr,
    /// `false` sirve HTTP sin cifrar: solo para desarrollo en localhost.
    pub tls: bool,
    pub tls_cert: PathBuf,
    pub tls_key: PathBuf,
}

impl Default for Server {
    fn default() -> Self {
        Server {
            bind: "0.0.0.0:8443".parse().unwrap(),
            tls: true,
            tls_cert: "/etc/desktop-viewer/tls/cert.pem".into(),
            tls_key: "/etc/desktop-viewer/tls/key.pem".into(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Video {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    /// `auto` o un elemento de GStreamer: vah264enc, nvh264enc, v4l2h264enc, x264enc, openh264enc
    pub encoder: String,
    /// Fija la resolución de la salida del compositor al arrancar.
    pub set_output_mode: bool,
}

impl Default for Video {
    fn default() -> Self {
        Video {
            width: 1920,
            height: 1080,
            fps: 60,
            bitrate_kbps: 4000,
            encoder: "auto".into(),
            set_output_mode: true,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WebRtc {
    /// Rango UDP para ICE (ábrelo en el cortafuegos).
    pub udp_port_min: u16,
    pub udp_port_max: u16,
    /// p. ej. "stun://stun.example.com:3478" (vacío = sin STUN, suficiente en LAN)
    pub stun_server: String,
    /// p. ej. "turn://usuario:clave@turn.example.com:3478"
    pub turn_server: String,
    pub max_clients: usize,
}

impl Default for WebRtc {
    fn default() -> Self {
        WebRtc {
            udp_port_min: 50000,
            udp_port_max: 50010,
            stun_server: String::new(),
            turn_server: String::new(),
            max_clients: 8,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Input {
    pub enabled: bool,
    /// Mensajes de movimiento por segundo y cliente.
    pub max_rate: f64,
    /// Segundos sin usar el ratón tras los que se oculta el cursor (se retira el puntero virtual).
    /// Con solo tacto el cursor no llega a aparecer. 0 = cursor siempre visible.
    pub hide_cursor_after_secs: f64,
    /// Cómo llegan los dedos a la app: toques reales o gestos traducidos a ratón y rueda.
    pub touch_mode: TouchMode,
}

/// `touch`: multitouch real. `mouse`: un dedo = ratón, pellizco = rueda (apps sin soporte táctil,
/// como Java/Swing). `auto`: lo decide el servicio según la aplicación (ver `TouchMode::resolve`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum TouchMode {
    #[default]
    Auto,
    Touch,
    Mouse,
}

impl TouchMode {
    /// Resuelve `auto` con las mismas variables que lanza dv-compositor (DV_APP, DV_URL):
    /// una web o una app nativa reciben toques reales; una app Java (`.jar` o `java …`), ratón y rueda,
    /// porque Java/AWT no entiende el tacto de X11.
    pub fn resolve(self, dv_app: Option<&str>, dv_url: Option<&str>) -> TouchMode {
        if self != TouchMode::Auto {
            return self;
        }
        if dv_url.is_some_and(|u| !u.trim().is_empty()) {
            return TouchMode::Touch;
        }
        let app = dv_app.unwrap_or("").trim();
        let first = app.split_whitespace().next().unwrap_or("");
        let first = first.trim_matches(|c| c == '"' || c == '\'');
        let base = first.rsplit('/').next().unwrap_or(first);
        if base == "java" || app.contains(".jar") {
            TouchMode::Mouse
        } else {
            TouchMode::Touch
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            TouchMode::Auto => "auto",
            TouchMode::Touch => "touch",
            TouchMode::Mouse => "mouse",
        }
    }
}

impl Default for Input {
    fn default() -> Self {
        Input {
            enabled: true,
            max_rate: 1000.0,
            hide_cursor_after_secs: 3.0,
            touch_mode: TouchMode::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AuthMode {
    /// Sin autenticación: cualquiera que alcance el puerto controla. Solo desarrollo.
    #[default]
    None,
    /// JWT HS256 firmado por la aplicación que incrusta el visor (ver docs/integracion-iframe.md).
    Jwt,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Auth {
    pub mode: AuthMode,
    /// Fichero con el secreto compartido (al menos 32 bytes).
    pub secret_file: Option<PathBuf>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Embed {
    /// Orígenes que pueden incrustar el visor en un iframe y hablarle por postMessage,
    /// p. ej. ["https://panel.example.com"]. Vacío = solo el propio origen.
    pub allowed_origins: Vec<String>,
}

impl Config {
    pub fn load(path: Option<&Path>) -> Result<Self> {
        let cfg: Config = match path {
            Some(p) => {
                let text = std::fs::read_to_string(p)
                    .with_context(|| format!("no puedo leer {}", p.display()))?;
                toml::from_str(&text)
                    .with_context(|| format!("configuración inválida en {}", p.display()))?
            }
            None => Config::default(),
        };
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn validate(&self) -> Result<()> {
        let v = &self.video;
        if !(160..=7680).contains(&v.width)
            || !(120..=4320).contains(&v.height)
            || !v.width.is_multiple_of(2)
            || !v.height.is_multiple_of(2)
        {
            bail!(
                "video.width/height fuera de rango o impares: {}x{}",
                v.width,
                v.height
            );
        }
        if !(1..=120).contains(&v.fps) {
            bail!("video.fps debe estar entre 1 y 120");
        }
        if !(100..=100_000).contains(&v.bitrate_kbps) {
            bail!("video.bitrate_kbps debe estar entre 100 y 100000");
        }
        if self.webrtc.udp_port_min == 0 || self.webrtc.udp_port_min > self.webrtc.udp_port_max {
            bail!("webrtc.udp_port_min/udp_port_max inválidos");
        }
        let h = self.input.hide_cursor_after_secs;
        if !(h.is_finite() && (0.0..=86_400.0).contains(&h)) {
            bail!("input.hide_cursor_after_secs debe estar entre 0 y 86400");
        }
        if self.auth.mode == AuthMode::Jwt && self.auth.secret_file.is_none() {
            bail!("auth.mode = \"jwt\" necesita auth.secret_file");
        }
        for o in &self.embed.allowed_origins {
            if !(o.starts_with("https://") || o.starts_with("http://"))
                || o.ends_with('/')
                || o.contains(['*', ' ', ';', '\''])
            {
                bail!(
                    "embed.allowed_origins: origen inválido {o:?} (formato https://host[:puerto], sin / final)"
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_is_valid() {
        let c: Config = toml::from_str("").unwrap();
        c.validate().unwrap();
        assert_eq!((c.video.width, c.video.height), (1920, 1080));
        assert!(c.server.tls);
    }

    #[test]
    fn example_config_is_valid() {
        let text = include_str!("../../config/config.example.toml");
        let c: Config = toml::from_str(text).unwrap();
        c.validate().unwrap();
    }

    #[test]
    fn rejects_bad_values() {
        let c: Config = toml::from_str("[video]\nwidth = 1281").unwrap();
        assert!(c.validate().is_err());
        let c: Config = toml::from_str("[auth]\nmode = \"jwt\"").unwrap();
        assert!(c.validate().is_err());
        let c: Config = toml::from_str("[embed]\nallowed_origins = [\"https://a.com/\"]").unwrap();
        assert!(c.validate().is_err());
        assert!(toml::from_str::<Config>("[video]\nunknown = 1").is_err());
    }

    #[test]
    fn touch_mode_auto_follows_the_app() {
        use TouchMode::*;
        assert_eq!(Auto.resolve(Some("/opt/josm/josm.jar"), None), Mouse);
        assert_eq!(Auto.resolve(Some("java -jar /opt/a.jar"), None), Mouse);
        assert_eq!(
            Auto.resolve(Some("/usr/lib/jvm/bin/java -cp x Main"), None),
            Mouse
        );
        assert_eq!(Auto.resolve(Some("/usr/bin/foot"), None), Touch);
        assert_eq!(Auto.resolve(Some("/usr/bin/javascript-ide"), None), Touch);
        assert_eq!(Auto.resolve(None, Some("https://example.org")), Touch);
        assert_eq!(
            Auto.resolve(Some("/opt/app.jar"), Some("https://example.org")),
            Touch
        );
        assert_eq!(Mouse.resolve(None, Some("https://example.org")), Mouse);
        assert_eq!(Touch.resolve(Some("app.jar"), None), Touch);
    }
}
