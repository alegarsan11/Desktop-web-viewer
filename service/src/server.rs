//! HTTP(S): cliente web embebido + señalización WebRTC + métricas. Un único puerto TCP.
//!
//! Flujo: POST /api/session (oferta del servidor) -> el navegador responde con POST /api/session/{id}/answer.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{DefaultBodyLimit, Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use rust_embed::RustEmbed;
use serde::{Deserialize, Serialize};

use crate::auth;
use crate::capture;
use crate::config::{AuthMode, Config};
use crate::input::Injector;
use crate::pipeline::{Media, Peer};

#[derive(RustEmbed)]
#[folder = "../web/"]
#[exclude = "touch-test.html"]
struct Assets;

pub struct AppState {
    pub cfg: Config,
    pub media: Arc<Media>,
    pub injector: Option<Arc<Mutex<Injector>>>,
    pub secret: Option<Vec<u8>>,
    pub peers: Mutex<HashMap<String, Client>>,
    pub capture: Arc<capture::Stats>,
    pub started: Instant,
    pub capture_fps: Mutex<f64>,
}

type St = Arc<AppState>;

/// Un cliente conectado: la conexión WebRTC y lo que dice su token.
pub struct Client {
    pub peer: Peer,
    pub sub: Option<String>,
    pub mode: auth::Mode,
    /// Caducidad del token (epoch s). La sesión se cierra al llegar, salvo que se renueve.
    pub exp: Option<i64>,
}

impl Client {
    fn input(&self, st: &AppState) -> bool {
        self.mode == auth::Mode::Control && st.cfg.input.enabled && st.injector.is_some()
    }
}

/// Cierra las sesiones cuyo token ha caducado (se llama cada segundo).
pub fn expire_sessions(st: &AppState) {
    let now = auth::now();
    let expired: Vec<String> = st
        .peers
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, c)| c.exp.is_some_and(|e| now > e))
        .map(|(id, _)| id.clone())
        .collect();
    for id in expired {
        remove(st, &id, "token caducado");
    }
}

pub fn router(state: St) -> Router {
    let csp = csp_header(&state.cfg);
    Router::new()
        .route("/", get(|| asset("index.html".to_string())))
        .route("/api/health", get(|| async { "ok" }))
        .route("/api/client-config", get(client_config))
        .route("/api/metrics", get(metrics))
        .route("/api/session", post(create_session))
        .route("/api/session/{id}/answer", post(answer))
        .route("/api/session/{id}", axum::routing::delete(close_session))
        .route("/api/session/{id}/token", post(renew_token))
        .route("/api/admin/sessions", get(admin_list))
        .route(
            "/api/admin/sessions/{id}",
            post(admin_set_mode).delete(admin_close),
        )
        .route("/{*path}", get(|Path(p): Path<String>| asset(p)))
        .layer(DefaultBodyLimit::max(64 * 1024))
        .layer(axum::middleware::from_fn(
            move |req: Request, next: Next| {
                let csp = csp.clone();
                async move {
                    let api = req.uri().path().starts_with("/api/");
                    let mut res = next.run(req).await;
                    let h = res.headers_mut();
                    h.insert(header::CONTENT_SECURITY_POLICY, csp);
                    h.insert(
                        header::X_CONTENT_TYPE_OPTIONS,
                        HeaderValue::from_static("nosniff"),
                    );
                    h.insert(
                        header::REFERRER_POLICY,
                        HeaderValue::from_static("no-referrer"),
                    );
                    if api {
                        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                    }
                    res
                }
            },
        ))
        .with_state(state)
}

/// La incrustación en iframe se controla con `frame-ancestors` (no con X-Frame-Options, que no admite listas).
pub fn csp_header(cfg: &Config) -> HeaderValue {
    let mut ancestors = String::from("'self'");
    for o in &cfg.embed.allowed_origins {
        ancestors.push(' ');
        ancestors.push_str(o);
    }
    let v = format!(
        "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; media-src 'self' blob:; \
         connect-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors {ancestors}"
    );
    HeaderValue::from_str(&v).expect("orígenes validados en la configuración")
}

async fn asset(path: String) -> Response {
    let path = if path.is_empty() {
        "index.html".into()
    } else {
        path
    };
    match Assets::get(&path) {
        Some(f) => {
            let mime = mime_guess::from_path(&path).first_or_octet_stream();
            (
                [
                    (header::CONTENT_TYPE, mime.as_ref().to_string()),
                    (header::CACHE_CONTROL, "no-cache".to_string()),
                ],
                f.data,
            )
                .into_response()
        }
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[derive(Serialize)]
struct ClientConfig {
    auth: &'static str,
    allowed_origins: Vec<String>,
    input: bool,
    /// "touch" (multitouch real) o "mouse" (gestos traducidos a ratón y rueda en el navegador)
    touch_mode: &'static str,
}

async fn client_config(State(st): State<St>) -> Json<ClientConfig> {
    Json(ClientConfig {
        auth: match st.cfg.auth.mode {
            AuthMode::None => "none",
            AuthMode::Jwt => "jwt",
        },
        allowed_origins: st.cfg.embed.allowed_origins.clone(),
        input: st.injector.is_some(),
        touch_mode: st.cfg.input.touch_mode.as_str(),
    })
}

#[derive(Serialize)]
struct Metrics {
    uptime_s: u64,
    encoder: String,
    width: u32,
    height: u32,
    fps_target: u32,
    capture_fps: f64,
    capture_connected: bool,
    frames_captured: u64,
    frames_pushed: u64,
    clients: usize,
    clients_connected: usize,
    input: bool,
    /// Hay puntero virtual (cursor visible en el compositor)
    cursor_visible: bool,
}

async fn metrics(State(st): State<St>) -> Json<Metrics> {
    let peers = st.peers.lock().unwrap();
    Json(Metrics {
        uptime_s: st.started.elapsed().as_secs(),
        encoder: st.media.encoder.clone(),
        width: st.cfg.video.width,
        height: st.cfg.video.height,
        fps_target: st.cfg.video.fps,
        capture_fps: (*st.capture_fps.lock().unwrap() * 10.0).round() / 10.0,
        capture_connected: st.capture.connected.load(Ordering::Relaxed),
        frames_captured: st.capture.frames.load(Ordering::Relaxed),
        frames_pushed: st.media.stats.pushed.load(Ordering::Relaxed),
        clients: peers.len(),
        clients_connected: peers
            .values()
            .filter(|c| {
                c.peer.connection_state() == gstreamer_webrtc::WebRTCPeerConnectionState::Connected
            })
            .count(),
        input: st.injector.is_some(),
        cursor_visible: st.injector.as_ref().is_some_and(|i| {
            i.lock()
                .unwrap_or_else(|p| p.into_inner())
                .pointer_present()
        }),
    })
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(serde_json::json!({ "error": msg }))).into_response()
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
}

/// Verifica el token de la petición. Con `auth.mode = "none"` todos son `control` sin caducidad.
fn authorize(st: &AppState, headers: &HeaderMap) -> Result<auth::Claims, Response> {
    match st.cfg.auth.mode {
        AuthMode::None => Ok(auth::Claims {
            exp: i64::MAX,
            nbf: None,
            sub: None,
            mode: auth::Mode::Control,
        }),
        AuthMode::Jwt => {
            let token =
                bearer(headers).ok_or_else(|| err(StatusCode::UNAUTHORIZED, "falta el token"))?;
            let secret = st.secret.as_deref().expect("secreto cargado al arrancar");
            auth::verify(token, secret, auth::now()).map_err(|e| {
                tracing::info!("token rechazado: {e:?}");
                err(StatusCode::UNAUTHORIZED, "token inválido o caducado")
            })
        }
    }
}

/// Token de cliente (control/view): los de administración no sirven para ver ni controlar.
fn authorize_client(st: &AppState, headers: &HeaderMap) -> Result<auth::Claims, Response> {
    let c = authorize(st, headers)?;
    if c.mode == auth::Mode::Admin {
        return Err(err(
            StatusCode::FORBIDDEN,
            "un token de administración no abre sesiones",
        ));
    }
    Ok(c)
}

/// API de administración: solo con `auth.mode = "jwt"` y token `mode = "admin"`.
fn authorize_admin(st: &AppState, headers: &HeaderMap) -> Result<(), Response> {
    if st.cfg.auth.mode != AuthMode::Jwt {
        return Err(err(
            StatusCode::FORBIDDEN,
            "la API de administración necesita auth.mode = \"jwt\"",
        ));
    }
    match authorize(st, headers)?.mode {
        auth::Mode::Admin => Ok(()),
        _ => Err(err(
            StatusCode::FORBIDDEN,
            "se necesita un token de administración",
        )),
    }
}

fn new_id() -> String {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("generador aleatorio del sistema");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[derive(Serialize)]
struct Offer {
    id: String,
    sdp: String,
    input: bool,
}

async fn create_session(State(st): State<St>, headers: HeaderMap) -> Response {
    let claims = match authorize_client(&st, &headers) {
        Ok(c) => c,
        Err(r) => return r,
    };
    let allow_input = claims.mode == auth::Mode::Control && st.cfg.input.enabled;
    if st.peers.lock().unwrap().len() >= st.cfg.webrtc.max_clients {
        return err(StatusCode::SERVICE_UNAVAILABLE, "demasiados clientes");
    }
    let (peer, sdp) = match st.media.create_peer(st.injector.clone(), allow_input).await {
        Ok(x) => x,
        Err(e) => {
            tracing::error!("no puedo crear la sesión: {e:#}");
            return err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "no se pudo crear la sesión WebRTC",
            );
        }
    };
    let id = new_id();
    let (st2, id2) = (st.clone(), id.clone());
    let handle = tokio::runtime::Handle::current();
    peer.on_disconnect(move || {
        let (st, id) = (st2.clone(), id2.clone());
        handle.spawn(async move { remove(&st, &id, "desconectado") });
    });
    let exp = (st.cfg.auth.mode == AuthMode::Jwt).then_some(claims.exp);
    tracing::info!("sesión {id}: sub={:?} mode={:?}", claims.sub, claims.mode);
    st.peers.lock().unwrap().insert(
        id.clone(),
        Client {
            peer,
            sub: claims.sub,
            mode: claims.mode,
            exp,
        },
    );
    // Si no llega a conectar en 30 s, se libera
    let (st3, id3) = (st.clone(), id.clone());
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(30)).await;
        let stale = st3.peers.lock().unwrap().get(&id3).is_some_and(|c| {
            c.peer.connection_state() != gstreamer_webrtc::WebRTCPeerConnectionState::Connected
        });
        if stale {
            remove(&st3, &id3, "no conectó a tiempo");
        }
    });
    tracing::info!("sesión {id} creada (entrada: {allow_input})");
    Json(Offer {
        id,
        sdp,
        input: allow_input && st.injector.is_some(),
    })
    .into_response()
}

fn remove(st: &AppState, id: &str, why: &str) {
    if st.peers.lock().unwrap().remove(id).is_some() {
        tracing::info!("sesión {id} cerrada: {why}");
    }
}

#[derive(Deserialize)]
struct Answer {
    sdp: String,
}

async fn answer(State(st): State<St>, Path(id): Path<String>, Json(a): Json<Answer>) -> Response {
    // El webrtcbin se clona para no mantener el candado durante el await
    let webrtc_ok = st.peers.lock().unwrap().contains_key(&id);
    if !webrtc_ok {
        return err(StatusCode::NOT_FOUND, "sesión desconocida");
    }
    let res = {
        let peers = st.peers.lock().unwrap();
        let c = peers.get(&id).unwrap();
        c.peer.answer_future(a.sdp)
    };
    match res.await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => {
            tracing::warn!("respuesta SDP de {id}: {e:#}");
            remove(&st, &id, "respuesta inválida");
            err(StatusCode::BAD_REQUEST, "respuesta SDP inválida")
        }
    }
}

async fn close_session(State(st): State<St>, Path(id): Path<String>) -> StatusCode {
    remove(&st, &id, "cerrada por el cliente");
    StatusCode::NO_CONTENT
}

impl Peer {
    /// Futuro independiente del candado de `peers`.
    fn answer_future(
        &self,
        sdp: String,
    ) -> impl std::future::Future<Output = anyhow::Result<()>> + Send + 'static {
        let webrtc = self.webrtc.clone();
        let media = self.media_handle();
        async move { crate::pipeline::apply_answer(&webrtc, &media, &sdp).await }
    }
}

#[derive(Serialize)]
struct TokenRenewed {
    input: bool,
    exp: Option<i64>,
}

/// Renueva el token de una sesión abierta sin reconectar; también sirve para subir o bajar de modo.
async fn renew_token(State(st): State<St>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    let claims = match authorize_client(&st, &headers) {
        Ok(c) => c,
        Err(r) => return r,
    };
    let mut peers = st.peers.lock().unwrap();
    let Some(c) = peers.get_mut(&id) else {
        return err(StatusCode::NOT_FOUND, "sesión desconocida");
    };
    // Un token de otra identidad no puede apropiarse de la sesión
    if c.sub.is_some() && c.sub != claims.sub {
        return err(StatusCode::FORBIDDEN, "el token es de otro usuario");
    }
    c.mode = claims.mode;
    c.exp = (st.cfg.auth.mode == AuthMode::Jwt).then_some(claims.exp);
    let input = c.input(&st);
    c.peer.set_input_allowed(input);
    tracing::info!("sesión {id}: token renovado (mode={:?})", c.mode);
    Json(TokenRenewed { input, exp: c.exp }).into_response()
}

#[derive(Serialize)]
struct SessionInfo {
    id: String,
    sub: Option<String>,
    mode: auth::Mode,
    exp: Option<i64>,
    connected: bool,
}

async fn admin_list(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = authorize_admin(&st, &headers) {
        return r;
    }
    let peers = st.peers.lock().unwrap();
    let list: Vec<SessionInfo> = peers
        .iter()
        .map(|(id, c)| SessionInfo {
            id: id.clone(),
            sub: c.sub.clone(),
            mode: c.mode,
            exp: c.exp,
            connected: c.peer.connection_state()
                == gstreamer_webrtc::WebRTCPeerConnectionState::Connected,
        })
        .collect();
    Json(list).into_response()
}

#[derive(Deserialize)]
struct SetMode {
    mode: auth::Mode,
}

/// Cambia el modo de una sesión (p. ej. quitar el control: `{"mode":"view"}`). Efecto inmediato.
async fn admin_set_mode(
    State(st): State<St>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(m): Json<SetMode>,
) -> Response {
    if let Err(r) = authorize_admin(&st, &headers) {
        return r;
    }
    if m.mode == auth::Mode::Admin {
        return err(StatusCode::BAD_REQUEST, "modo inválido");
    }
    let mut peers = st.peers.lock().unwrap();
    let Some(c) = peers.get_mut(&id) else {
        return err(StatusCode::NOT_FOUND, "sesión desconocida");
    };
    c.mode = m.mode;
    let input = c.input(&st);
    c.peer.set_input_allowed(input);
    tracing::info!("admin: sesión {id} -> {:?}", c.mode);
    Json(serde_json::json!({ "input": input })).into_response()
}

async fn admin_close(State(st): State<St>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    if let Err(r) = authorize_admin(&st, &headers) {
        return r;
    }
    remove(&st, &id, "cerrada por administración");
    StatusCode::NO_CONTENT.into_response()
}
