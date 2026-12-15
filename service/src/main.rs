mod auth;
mod capture;
mod config;
mod input;
mod output;
mod pipeline;
mod server;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};

/// Configuración usada si no se pasa --config y existe.
const SYSTEM_CONFIG: &str = "/etc/desktop-viewer/config.toml";

#[derive(Parser)]
#[command(
    version,
    about = "Visor remoto: captura de cage + WebRTC + entrada multitouch por uinput"
)]
struct Cli {
    /// Fichero de configuración (por defecto /etc/desktop-viewer/config.toml si existe)
    #[arg(long, short, global = true, env = "DV_CONFIG")]
    config: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Arranca el servicio (por defecto)
    Run {
        /// Sobrescribe server.bind (p. ej. 0.0.0.0:8090)
        #[arg(long)]
        bind: Option<std::net::SocketAddr>,
        /// Sobrescribe input.hide_cursor_after_secs (0 = cursor siempre visible)
        #[arg(long, value_name = "SEGUNDOS")]
        hide_cursor_after: Option<f64>,
    },
    /// Valida la configuración y termina
    CheckConfig,
    /// Prueba qué codificadores H.264 funcionan en esta máquina
    ProbeEncoders,
    /// Emite un token de prueba firmado con el secreto de la configuración
    Token {
        #[arg(long, default_value = "control")]
        mode: String,
        #[arg(long, default_value_t = 300)]
        ttl: i64,
        #[arg(long)]
        sub: Option<String>,
    },
}

fn init_logging() {
    use tracing_subscriber::prelude::*;
    let filter =
        tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into());
    // Bajo systemd (JOURNAL_STREAM definido) se escribe directamente en journald con campos estructurados.
    if std::env::var_os("JOURNAL_STREAM").is_some()
        && let Ok(j) = tracing_journald::layer()
    {
        tracing_subscriber::registry().with(filter).with(j).init();
        return;
    }
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();
}

fn load_config(path: Option<&Path>) -> Result<config::Config> {
    let sys = Path::new(SYSTEM_CONFIG);
    let path = path.or(sys.exists().then_some(sys));
    if let Some(p) = path {
        tracing::info!("configuración: {}", p.display());
    }
    config::Config::load(path)
}

fn main() -> Result<()> {
    init_logging();
    let cli = Cli::parse();
    match cli.cmd.unwrap_or(Cmd::Run {
        bind: None,
        hide_cursor_after: None,
    }) {
        Cmd::Run {
            bind,
            hide_cursor_after,
        } => {
            let mut cfg = load_config(cli.config.as_deref())?;
            if let Some(b) = bind {
                cfg.server.bind = b;
            }
            if let Some(h) = hide_cursor_after {
                cfg.input.hide_cursor_after_secs = h;
                cfg.validate()?;
            }
            let (app, url) = (std::env::var("DV_APP").ok(), std::env::var("DV_URL").ok());
            cfg.input.touch_mode = cfg.input.touch_mode.resolve(app.as_deref(), url.as_deref());
            tracing::info!(
                "modo táctil: {} ({})",
                cfg.input.touch_mode.as_str(),
                match cfg.input.touch_mode {
                    config::TouchMode::Mouse => "los gestos llegan como ratón y rueda",
                    _ => "multitouch real",
                }
            );
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?;
            let r = rt.block_on(run(cfg));
            rt.shutdown_timeout(Duration::from_secs(1));
            r
        }
        Cmd::CheckConfig => {
            let cfg = load_config(cli.config.as_deref())?;
            if cfg.auth.mode == config::AuthMode::Jwt {
                read_secret(cfg.auth.secret_file.as_deref().unwrap())?;
            }
            if cfg.server.tls {
                for f in [&cfg.server.tls_cert, &cfg.server.tls_key] {
                    std::fs::File::open(f)
                        .with_context(|| format!("no puedo leer {}", f.display()))?;
                }
            }
            println!("configuración válida");
            Ok(())
        }
        Cmd::ProbeEncoders => {
            gstreamer::init()?;
            let mut any = false;
            for e in pipeline::ENCODERS {
                match pipeline::probe_encoder(e) {
                    Ok(()) => {
                        any = true;
                        println!("OK     {e}")
                    }
                    Err(err) => println!("FALLA  {err:#}"),
                }
            }
            if !any {
                bail!("ningún codificador H.264 funciona");
            }
            Ok(())
        }
        Cmd::Token { mode, ttl, sub } => {
            let cfg = load_config(cli.config.as_deref())?;
            let Some(f) = cfg.auth.secret_file.as_deref() else {
                bail!("la configuración no tiene auth.secret_file")
            };
            let mode = match mode.as_str() {
                "control" => auth::Mode::Control,
                "view" => auth::Mode::View,
                "admin" => auth::Mode::Admin,
                _ => bail!("--mode debe ser control, view o admin"),
            };
            let claims = auth::Claims {
                exp: auth::now() + ttl,
                nbf: None,
                sub,
                mode,
            };
            println!("{}", auth::sign(&claims, &read_secret(f)?));
            Ok(())
        }
    }
}

fn read_secret(path: &Path) -> Result<Vec<u8>> {
    let s = std::fs::read(path)
        .with_context(|| format!("no puedo leer el secreto {}", path.display()))?;
    let s = s.trim_ascii().to_vec();
    if s.len() < auth::MIN_SECRET_LEN {
        bail!(
            "el secreto de {} es demasiado corto (mínimo {} bytes)",
            path.display(),
            auth::MIN_SECRET_LEN
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if std::fs::metadata(path)?.permissions().mode() & 0o004 != 0 {
            tracing::warn!("{} es legible por todos: chmod 640", path.display());
        }
    }
    Ok(s)
}

async fn run(cfg: config::Config) -> Result<()> {
    let stop = Arc::new(AtomicBool::new(false));
    let v = cfg.video.clone();

    if cfg.auth.mode == config::AuthMode::None {
        tracing::warn!(
            "auth.mode = \"none\": cualquiera que alcance el puerto puede ver y controlar (solo desarrollo)"
        );
    }
    let secret = match cfg.auth.mode {
        config::AuthMode::Jwt => Some(read_secret(cfg.auth.secret_file.as_deref().unwrap())?),
        config::AuthMode::None => None,
    };

    // Entrada
    let hide = cfg.input.hide_cursor_after_secs;
    let injector = if cfg.input.enabled {
        match input::uinput::Uinput::create(v.width, v.height, hide == 0.0) {
            Ok(mut dev) => {
                tracing::info!("entrada uinput: {:?}", dev.dev_nodes());
                let mut inj = input::Injector::new(Box::new(dev), v.width, v.height);
                if hide > 0.0 {
                    inj = inj.with_hide_cursor(Duration::from_secs_f64(hide));
                    tracing::info!(
                        "cursor oculto salvo al usar el ratón (se oculta tras {hide} s sin moverlo)"
                    );
                }
                let inj = Arc::new(Mutex::new(inj));
                if hide > 0.0 {
                    input::spawn_housekeeping(inj.clone())?;
                }
                Some(inj)
            }
            Err(e) => {
                tracing::error!(
                    "no puedo crear los dispositivos uinput ({e}); el visor queda en solo lectura. ¿Permisos sobre /dev/uinput?"
                );
                None
            }
        }
    } else {
        None
    };

    // Vídeo: el pipeline y la captura que lo alimenta
    let latest = Arc::new(capture::Latest::default());
    let media = pipeline::Media::new(&cfg, latest.clone(), stop.clone())?;
    let cap_stats = Arc::new(capture::Stats::default());
    {
        let (media, cap_stats, stop) = (media.clone(), cap_stats.clone(), stop.clone());
        let (w, h, fps, set) = (v.width, v.height, v.fps, v.set_output_mode);
        let on_connect = move || {
            if set && let Err(e) = output::set_mode(w, h, fps) {
                tracing::warn!(
                    "no pude fijar la resolución de la salida ({e:#}); se usa la del compositor"
                );
            }
        };
        std::thread::Builder::new()
            .name("capture".into())
            .spawn(move || {
                let watched = || media.watched();
                capture::run(latest, cap_stats, v.fps, stop, on_connect, watched)
            })?;
    }

    let state = Arc::new(server::AppState {
        cfg: cfg.clone(),
        media: media.clone(),
        injector,
        secret,
        peers: Default::default(),
        capture: cap_stats.clone(),
        started: Instant::now(),
        capture_fps: Mutex::new(0.0),
    });

    spawn_health(state.clone());

    let app = server::router(state.clone());
    let addr = cfg.server.bind;
    let handle = axum_server::Handle::new();
    {
        let handle = handle.clone();
        tokio::spawn(async move {
            shutdown_signal().await;
            tracing::info!("parando…");
            let _ = sd_notify::notify(&[sd_notify::NotifyState::Stopping]);
            handle.graceful_shutdown(Some(Duration::from_secs(2)));
            // Tope de apagado: pase lo que pase (GStreamer, clientes colgados), a los 5 s o con una segunda
            // señal se sale. Al cerrar el proceso, el kernel retira los dispositivos uinput.
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_secs(5));
                tracing::warn!("el apagado tarda más de 5 s: salida forzada");
                std::process::exit(0);
            });
            shutdown_signal().await;
            tracing::warn!("segunda señal: salida forzada");
            std::process::exit(0);
        });
    }
    let scheme = if cfg.server.tls { "https" } else { "http" };
    tracing::info!("escuchando en {scheme}://{addr}/");
    let notify_ready = {
        let handle = handle.clone();
        async move {
            if handle.listening().await.is_some() {
                let _ = sd_notify::notify(&[sd_notify::NotifyState::Ready]);
            }
        }
    };
    tokio::spawn(notify_ready);
    if cfg.server.tls {
        let tls = axum_server::tls_rustls::RustlsConfig::from_pem_file(
            &cfg.server.tls_cert,
            &cfg.server.tls_key,
        )
        .await
        .with_context(|| {
            format!(
                "no puedo cargar el certificado {} / {}",
                cfg.server.tls_cert.display(),
                cfg.server.tls_key.display()
            )
        })?;
        axum_server::bind_rustls(addr, tls)
            .handle(handle)
            .serve(app.into_make_service())
            .await?;
    } else {
        axum_server::bind(addr)
            .handle(handle)
            .serve(app.into_make_service())
            .await?;
    }
    stop.store(true, Ordering::Relaxed);
    state.peers.lock().unwrap().clear();
    media.stop();
    Ok(())
}

/// Segundos sin fotogramas nuevos, con alguien mirando, para dar el codificador por parado.
const STALLED_AFTER: u32 = 3;

/// Métricas de captura cada segundo y watchdog de systemd: deja de "latir" si el codificador se para.
fn spawn_health(state: Arc<server::AppState>) {
    let watchdog = sd_notify::watchdog_enabled().is_some();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        let (mut last_cap, mut last_enc, mut stalled) = (0u64, 0u64, 0u32);
        loop {
            tick.tick().await;
            let cap = state.capture.frames.load(Ordering::Relaxed);
            let enc = state.media.encoded.load(Ordering::Relaxed);
            *state.capture_fps.lock().unwrap() = (cap - last_cap) as f64;
            server::expire_sessions(&state);
            // Con alguien mirando siempre salen fotogramas, aunque la pantalla esté quieta. Sin nadie, o antes
            // de la primera captura (compositor arrancando), el contador no avanza y no es un fallo.
            let idle = cap == 0 || !state.media.watched();
            stalled = if enc > last_enc || idle {
                0
            } else {
                stalled + 1
            };
            (last_cap, last_enc) = (cap, enc);
            if stalled == STALLED_AFTER {
                tracing::error!("el codificador se ha parado con clientes conectados");
            }
            if watchdog && stalled < STALLED_AFTER {
                let _ = sd_notify::notify(&[sd_notify::NotifyState::Watchdog]);
            }
        }
    });
}

async fn shutdown_signal() {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = signal(SignalKind::terminate()).expect("SIGTERM");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
}
