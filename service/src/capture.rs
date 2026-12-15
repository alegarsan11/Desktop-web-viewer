//! Captura de la salida del compositor (cage/wlroots) con `wlr-screencopy-unstable-v1` sobre memoria compartida.
//!
//! Cada fotograma nuevo se guarda en `Latest`, que avisa al pipeline. Con la pantalla quieta no se captura
//! nada: el pipeline repite el último, así un cliente que se conecta entonces recibe imagen igualmente.

use std::os::fd::{AsFd, OwnedFd};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_buffer, wl_output, wl_registry, wl_shm, wl_shm_pool};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1 as frame_v1, zwlr_screencopy_manager_v1 as manager_v1,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixFmt {
    Bgrx,
    Bgra,
    Rgbx,
    Rgba,
}

impl PixFmt {
    fn from_shm(f: wl_shm::Format) -> Option<Self> {
        Some(match f {
            wl_shm::Format::Xrgb8888 => PixFmt::Bgrx, // en little endian los bytes son B,G,R,X
            wl_shm::Format::Argb8888 => PixFmt::Bgra,
            wl_shm::Format::Xbgr8888 => PixFmt::Rgbx,
            wl_shm::Format::Abgr8888 => PixFmt::Rgba,
            _ => return None,
        })
    }
    /// Nombre del formato en las caps de GStreamer.
    pub fn gst_name(self) -> &'static str {
        match self {
            PixFmt::Bgrx => "BGRx",
            PixFmt::Bgra => "BGRA",
            PixFmt::Rgbx => "RGBx",
            PixFmt::Rgba => "RGBA",
        }
    }
}

pub struct Frame {
    pub data: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub format: PixFmt,
}

/// El último fotograma capturado. Avisa a quien espera en cuanto llega uno nuevo.
#[derive(Default)]
pub struct Latest {
    frame: Mutex<Option<Arc<Frame>>>,
    changed: Condvar,
}

impl Latest {
    pub fn put(&self, f: Frame) {
        *self.frame.lock().unwrap() = Some(Arc::new(f));
        self.changed.notify_one();
    }

    /// Devuelve el último fotograma en cuanto sea distinto de `seen` o, si no cambia, pasado `max`.
    pub fn wait(&self, seen: Option<&Arc<Frame>>, max: Duration) -> Option<Arc<Frame>> {
        let unchanged =
            |f: &mut Option<Arc<Frame>>| f.as_ref().map(Arc::as_ptr) == seen.map(Arc::as_ptr);
        let guard = self.frame.lock().unwrap();
        let (frame, _) = self
            .changed
            .wait_timeout_while(guard, max, unchanged)
            .unwrap();
        frame.clone()
    }
}

#[derive(Default)]
pub struct Stats {
    pub frames: AtomicU64,
    pub connected: AtomicBool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct BufInfo {
    format: wl_shm::Format,
    width: u32,
    height: u32,
    stride: u32,
}

#[derive(Default)]
struct State {
    info: Option<BufInfo>,
    buffer_done: bool,
    ready: bool,
    failed: bool,
    y_invert: bool,
}

/// Memoria compartida con el compositor (memfd + mmap).
struct Shm {
    _fd: OwnedFd,
    ptr: *mut u8,
    len: usize,
    pool: wl_shm_pool::WlShmPool,
    buffer: wl_buffer::WlBuffer,
    info: BufInfo,
}

impl Shm {
    fn new(shm: &wl_shm::WlShm, qh: &QueueHandle<State>, info: BufInfo) -> Result<Self> {
        use rustix::fs::{MemfdFlags, ftruncate, memfd_create};
        use rustix::mm::{MapFlags, ProtFlags, mmap};
        let len = (info.stride * info.height) as usize;
        let fd = memfd_create("desktop-viewer-capture", MemfdFlags::CLOEXEC)?;
        ftruncate(&fd, len as u64)?;
        // SAFETY: mapeo nuevo de un memfd propio con el tamaño recién fijado.
        let ptr = unsafe {
            mmap(
                std::ptr::null_mut(),
                len,
                ProtFlags::READ | ProtFlags::WRITE,
                MapFlags::SHARED,
                &fd,
                0,
            )?
        } as *mut u8;
        let pool = shm.create_pool(fd.as_fd(), len as i32, qh, ());
        let buffer = pool.create_buffer(
            0,
            info.width as i32,
            info.height as i32,
            info.stride as i32,
            info.format,
            qh,
            (),
        );
        Ok(Shm {
            _fd: fd,
            ptr,
            len,
            pool,
            buffer,
            info,
        })
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: `ptr` apunta a `len` bytes mapeados mientras viva `self`.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }
}

impl Drop for Shm {
    fn drop(&mut self) {
        self.buffer.destroy();
        self.pool.destroy();
        // SAFETY: deshace el mmap de `new`.
        unsafe {
            let _ = rustix::mm::munmap(self.ptr as *mut _, self.len);
        }
    }
}

pub struct Capturer {
    _conn: Connection,
    queue: EventQueue<State>,
    qh: QueueHandle<State>,
    state: State,
    shm: wl_shm::WlShm,
    output: wl_output::WlOutput,
    manager: manager_v1::ZwlrScreencopyManagerV1,
    buf: Option<Shm>,
}

impl Capturer {
    /// Conecta al compositor indicado por `WAYLAND_DISPLAY`/`XDG_RUNTIME_DIR`.
    pub fn connect() -> Result<Self> {
        let conn =
            Connection::connect_to_env().context("no puedo conectar con el compositor Wayland")?;
        let (globals, mut queue) = registry_queue_init::<State>(&conn)?;
        let qh = queue.handle();
        let shm: wl_shm::WlShm = globals
            .bind(&qh, 1..=1, ())
            .context("el compositor no ofrece wl_shm")?;
        let output: wl_output::WlOutput = globals
            .bind(&qh, 1..=4, ())
            .context("el compositor no tiene salidas")?;
        let manager: manager_v1::ZwlrScreencopyManagerV1 = globals
            .bind(&qh, 3..=3, ())
            .context("el compositor no ofrece wlr-screencopy v3 (¿no es wlroots/cage?)")?;
        let mut state = State::default();
        queue.roundtrip(&mut state)?;
        Ok(Capturer {
            _conn: conn,
            queue,
            qh,
            state,
            shm,
            output,
            manager,
            buf: None,
        })
    }

    /// Captura un fotograma. Con `wait_damage` bloquea hasta que la pantalla cambie.
    pub fn capture(&mut self, wait_damage: bool) -> Result<Frame> {
        let frame = self.manager.capture_output(1, &self.output, &self.qh, ());
        self.state = State::default();
        while !self.state.buffer_done {
            if self.state.failed {
                frame.destroy();
                bail!("el compositor rechazó la captura");
            }
            self.queue.blocking_dispatch(&mut self.state)?;
        }
        let info = self.state.info;
        let Some((info, format)) = info.and_then(|i| Some((i, PixFmt::from_shm(i.format)?))) else {
            bail!("el compositor no ofrece ningún formato de imagen soportado");
        };
        if self.buf.as_ref().map(|b| b.info) != Some(info) {
            self.buf = None;
            self.buf = Some(Shm::new(&self.shm, &self.qh, info)?);
        }
        let buf = self.buf.as_ref().expect("buffer recién creado");
        if wait_damage {
            frame.copy_with_damage(&buf.buffer);
        } else {
            frame.copy(&buf.buffer);
        }
        while !self.state.ready && !self.state.failed {
            self.queue.blocking_dispatch(&mut self.state)?;
        }
        frame.destroy();
        if self.state.failed {
            bail!("falló la copia del fotograma");
        }
        let src = buf.bytes();
        let data = if self.state.y_invert {
            // Raro en wlroots, pero el protocolo lo permite: se entrega siempre de arriba abajo.
            let s = info.stride as usize;
            src.chunks_exact(s).rev().flatten().copied().collect()
        } else {
            src.to_vec()
        };
        Ok(Frame {
            data,
            width: info.width,
            height: info.height,
            stride: info.stride,
            format,
        })
    }
}

const MIN_BACKOFF: Duration = Duration::from_millis(100);
const MAX_BACKOFF: Duration = Duration::from_secs(2);

/// Bucle de captura: reconecta con espera progresiva si el compositor no está o se cae.
/// `on_connect` se llama en cada conexión (p. ej. para fijar la resolución, que se pierde si cage se reinicia).
/// `watched` dice si alguien está mirando: si no, se captura mucho más despacio.
/// Nunca termina salvo que `stop` se active.
pub fn run(
    latest: Arc<Latest>,
    stats: Arc<Stats>,
    fps: u32,
    stop: Arc<AtomicBool>,
    on_connect: impl Fn(),
    watched: impl Fn() -> bool,
) {
    let period = Duration::from_secs_f64(1.0 / fps.max(1) as f64);
    let mut backoff = MIN_BACKOFF;
    while !stop.load(Ordering::Relaxed) {
        let mut cap = match Capturer::connect() {
            Ok(c) => c,
            Err(e) => {
                tracing::debug!("captura: {e:#}; reintento en {backoff:?}");
                std::thread::sleep(backoff);
                backoff = (backoff * 2).min(MAX_BACKOFF);
                continue;
            }
        };
        tracing::info!("captura: conectado al compositor");
        on_connect();
        stats.connected.store(true, Ordering::Relaxed);
        let mut first = true;
        while !stop.load(Ordering::Relaxed) {
            let t0 = Instant::now();
            match cap.capture(!first) {
                Ok(f) => latest.put(f),
                Err(e) => {
                    tracing::warn!("captura: {e:#}; reintento en {backoff:?}");
                    break;
                }
            }
            first = false;
            backoff = MIN_BACKOFF;
            stats.frames.fetch_add(1, Ordering::Relaxed);
            // Sin nadie mirando basta uno por segundo: la imagen sigue al día y se nota si cage se reinicia
            loop {
                let pause = if watched() {
                    period
                } else {
                    Duration::from_secs(1)
                };
                let Some(rest) = pause.checked_sub(t0.elapsed()) else {
                    break;
                };
                std::thread::sleep(rest.min(Duration::from_millis(50)));
            }
        }
        stats.connected.store(false, Ordering::Relaxed);
        std::thread::sleep(backoff);
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}

// ---------- Dispatch ----------

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

macro_rules! ignore_events {
    ($($t:ty),*) => {$(
        impl Dispatch<$t, ()> for State {
            fn event(_: &mut Self, _: &$t, _: <$t as wayland_client::Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
        }
    )*};
}
ignore_events!(
    wl_shm::WlShm,
    wl_shm_pool::WlShmPool,
    wl_buffer::WlBuffer,
    wl_output::WlOutput,
    manager_v1::ZwlrScreencopyManagerV1
);

impl Dispatch<frame_v1::ZwlrScreencopyFrameV1, ()> for State {
    fn event(
        st: &mut Self,
        _: &frame_v1::ZwlrScreencopyFrameV1,
        ev: frame_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match ev {
            frame_v1::Event::Buffer {
                format: WEnum::Value(format),
                width,
                height,
                stride,
            } => {
                // Preferimos formatos de 32 bits sin alfa; si llega más de uno, el primero soportado.
                if st.info.is_none() && PixFmt::from_shm(format).is_some() {
                    st.info = Some(BufInfo {
                        format,
                        width,
                        height,
                        stride,
                    });
                }
            }
            frame_v1::Event::BufferDone => st.buffer_done = true,
            frame_v1::Event::Flags { flags } => {
                st.y_invert =
                    matches!(flags, WEnum::Value(f) if f.contains(frame_v1::Flags::YInvert));
            }
            frame_v1::Event::Ready { .. } => st.ready = true,
            frame_v1::Event::Failed => st.failed = true,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame() -> Frame {
        Frame {
            data: vec![0; 4],
            width: 1,
            height: 1,
            stride: 4,
            format: PixFmt::Bgrx,
        }
    }

    #[test]
    fn latest_wakes_on_new_frames_and_repeats_the_last_one() {
        let (short, long) = (Duration::from_millis(50), Duration::from_secs(30));
        let latest = Latest::default();
        assert!(latest.wait(None, short).is_none(), "aún no hay ninguno");
        latest.put(frame());
        let t0 = Instant::now();
        let a = latest.wait(None, long).unwrap();
        let b = latest.wait(Some(&a), short).unwrap();
        assert!(Arc::ptr_eq(&a, &b), "sin cambios, repite el último…");
        assert!(t0.elapsed() >= short, "…pero después de esperar");
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(short);
                latest.put(frame());
            });
            let c = latest.wait(Some(&a), long).unwrap();
            assert!(!Arc::ptr_eq(&a, &c));
        });
        assert!(
            t0.elapsed() < long,
            "un fotograma nuevo despierta al momento"
        );
    }
}
