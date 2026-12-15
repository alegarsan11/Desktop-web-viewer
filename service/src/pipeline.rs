//! Pipeline de GStreamer: fotogramas capturados -> H.264 (una sola codificación) -> RTP -> tee -> un webrtcbin por cliente.
//!
//! El servicio actúa como *offerer*: crea la oferta (vídeo sendonly + DataChannel "input") con todos sus
//! candidatos ICE y el navegador responde. Sin trickle: suficiente en LAN y con una sola ida y vuelta HTTP.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app as gst_app;
use gstreamer_sdp as gst_sdp;
use gstreamer_video as gst_video;
use gstreamer_webrtc as gst_webrtc;

use crate::capture::{Frame, Latest};
use crate::config::Config;
use crate::input::{Injector, Session};

/// Codificadores en orden de preferencia para `encoder = "auto"`.
pub const ENCODERS: [&str; 6] = [
    "vah264enc",
    "nvh264enc",
    "nvcudah264enc",
    "v4l2h264enc",
    "x264enc",
    "openh264enc",
];

/// Caps H.264 que entienden todos los navegadores (Firefox solo garantiza constrained-baseline).
const H264_CAPS: &str = "video/x-h264,profile=constrained-baseline,stream-format=byte-stream";

/// Elemento codificador con ajustes de baja latencia (sin B-frames, GOP = fps).
pub fn encoder_desc(name: &str, kbps: u32, fps: u32) -> String {
    match name {
        "x264enc" => format!(
            "x264enc name=enc tune=zerolatency speed-preset=ultrafast bitrate={kbps} key-int-max={fps} bframes=0 byte-stream=true"
        ),
        "vah264enc" => format!(
            "vah264enc name=enc bitrate={kbps} key-int-max={fps} b-frames=0 rate-control=cbr"
        ),
        "nvh264enc" => format!(
            "nvh264enc name=enc preset=low-latency-hq bitrate={kbps} gop-size={fps} zerolatency=true bframes=0"
        ),
        "nvcudah264enc" => format!(
            "nvcudah264enc name=enc bitrate={kbps} gop-size={fps} b-frames=0 zero-reorder-delay=true"
        ),
        "v4l2h264enc" => format!(
            "v4l2h264enc name=enc extra-controls=\"controls,video_bitrate={},h264_i_frame_period={fps}\"",
            kbps * 1000
        ),
        "openh264enc" => format!(
            "openh264enc name=enc bitrate={} gop-size={fps} complexity=low rate-control=bitrate usage-type=screen",
            kbps * 1000
        ),
        other => format!("{other} name=enc"),
    }
}

/// Comprueba de verdad que el codificador funciona (existir no basta: VA/NVENC pueden fallar al abrir el dispositivo).
pub fn probe_encoder(name: &str) -> Result<()> {
    if gst::ElementFactory::find(name).is_none() {
        bail!("elemento {name} no instalado");
    }
    let desc = format!(
        "videotestsrc num-buffers=5 ! video/x-raw,width=320,height=240,framerate=30/1 ! videoconvert ! {} ! {H264_CAPS} ! fakesink",
        encoder_desc(name, 1000, 30)
    );
    let p = gst::parse::launch(&desc).with_context(|| format!("no puedo construir {name}"))?;
    p.set_state(gst::State::Playing)?;
    let bus = p.bus().ok_or_else(|| anyhow!("sin bus"))?;
    let res = match bus.timed_pop_filtered(
        gst::ClockTime::from_seconds(5),
        &[gst::MessageType::Eos, gst::MessageType::Error],
    ) {
        Some(m) => match m.view() {
            gst::MessageView::Eos(_) => Ok(()),
            gst::MessageView::Error(e) => Err(anyhow!("{name}: {}", e.error())),
            _ => unreachable!(),
        },
        None => Err(anyhow!("{name}: no terminó en 5 s")),
    };
    let _ = p.set_state(gst::State::Null);
    res
}

/// ¿El mensaje viene de la rama de un cliente (dentro de su webrtcbin)?
fn from_peer(src: Option<&gst::Object>) -> bool {
    let mut cur = src.cloned();
    while let Some(o) = cur {
        if let Some(el) = o.downcast_ref::<gst::Element>()
            && el.factory().is_some_and(|f| f.name() == "webrtcbin")
        {
            return true;
        }
        cur = o.parent();
    }
    false
}

pub fn pick_encoder(wanted: &str) -> Result<String> {
    if wanted != "auto" {
        probe_encoder(wanted)?;
        return Ok(wanted.to_string());
    }
    for e in ENCODERS {
        match probe_encoder(e) {
            Ok(()) => return Ok(e.to_string()),
            Err(err) => tracing::debug!("codificador descartado: {err:#}"),
        }
    }
    bail!(
        "ningún codificador H.264 funciona (probados: {})",
        ENCODERS.join(", ")
    )
}

/// Envoltorio para entregar un fotograma a GStreamer sin copiarlo.
struct FrameBytes(Arc<Frame>);
impl AsRef<[u8]> for FrameBytes {
    fn as_ref(&self) -> &[u8] {
        &self.0.data
    }
}

pub struct Media {
    pipeline: gst::Pipeline,
    tee: gst::Element,
    enc: gst::Element,
    pub encoder: String,
    cfg: Config,
    /// Fotogramas que han salido del codificador (es lo que vigila el watchdog).
    pub encoded: Arc<AtomicU64>,
}

impl Media {
    pub fn new(cfg: &Config, latest: Arc<Latest>, stop: Arc<AtomicBool>) -> Result<Arc<Self>> {
        gst::init()?;
        for el in [
            "appsrc",
            "videoconvert",
            "h264parse",
            "rtph264pay",
            "tee",
            "webrtcbin",
        ] {
            if gst::ElementFactory::find(el).is_none() {
                bail!("falta el elemento de GStreamer {el} (ejecuta scripts/install.sh --check)");
            }
        }
        let encoder = pick_encoder(&cfg.video.encoder)?;
        tracing::info!("codificador: {encoder}");
        let v = &cfg.video;
        let desc = format!(
            "appsrc name=src is-live=true do-timestamp=true format=time max-buffers=2 leaky-type=downstream \
             ! videoconvert n-threads=2 \
             ! {} ! {H264_CAPS} \
             ! h264parse config-interval=-1 \
             ! rtph264pay config-interval=-1 pt=96 aggregate-mode=zero-latency mtu=1200 \
             ! application/x-rtp,media=video,encoding-name=H264,payload=96,clock-rate=90000 \
             ! tee name=tee allow-not-linked=true",
            encoder_desc(&encoder, v.bitrate_kbps, v.fps)
        );
        let pipeline = gst::parse::launch(&desc)?
            .downcast::<gst::Pipeline>()
            .map_err(|_| anyhow!("no es un pipeline"))?;
        let src = pipeline
            .by_name("src")
            .unwrap()
            .downcast::<gst_app::AppSrc>()
            .unwrap();
        let tee = pipeline.by_name("tee").unwrap();
        let enc = pipeline.by_name("enc").unwrap();
        let encoded = Arc::new(AtomicU64::new(0));
        let count = encoded.clone();
        enc.static_pad("src")
            .unwrap()
            .add_probe(gst::PadProbeType::BUFFER, move |_, _| {
                count.fetch_add(1, Ordering::Relaxed);
                gst::PadProbeReturn::Ok
            });

        // Errores del pipeline. Los de la rama de un cliente (su webrtcbin: DTLS, SCTP, ICE…) solo afectan a
        // ese cliente, p. ej. al recargar la página: se registran y su sesión se limpia sola. Un error en la
        // parte común (captura, codificador) termina el proceso y systemd lo reinicia.
        let bus = pipeline.bus().unwrap();
        std::thread::Builder::new()
            .name("gst-bus".into())
            .spawn(move || {
                for msg in bus.iter_timed(gst::ClockTime::NONE) {
                    match msg.view() {
                        gst::MessageView::Error(e) if from_peer(msg.src()) => {
                            tracing::warn!(
                                "GStreamer (un cliente): {} ({:?})",
                                e.error(),
                                e.debug()
                            );
                        }
                        gst::MessageView::Error(e) => {
                            tracing::error!("GStreamer: {} ({:?})", e.error(), e.debug());
                            std::process::exit(2);
                        }
                        gst::MessageView::Warning(w) => tracing::warn!("GStreamer: {}", w.error()),
                        _ => {}
                    }
                }
            })?;

        pipeline.set_state(gst::State::Playing)?;
        spawn_pusher(src, tee.clone(), latest, v.fps, stop)?;
        Ok(Arc::new(Media {
            pipeline,
            tee,
            enc,
            encoder,
            cfg: cfg.clone(),
            encoded,
        }))
    }

    /// Lleva el pipeline a NULL (apagado ordenado).
    pub fn stop(&self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }

    /// ¿Hay alguien mirando (o conectándose)?
    pub fn watched(&self) -> bool {
        self.tee.num_src_pads() > 0
    }

    fn request_keyframe(&self) {
        let ev = gst_video::UpstreamForceKeyUnitEvent::builder()
            .all_headers(true)
            .build();
        self.enc.send_event(ev);
    }

    /// Crea un cliente nuevo y devuelve su oferta SDP completa (con candidatos).
    pub async fn create_peer(
        self: &Arc<Self>,
        input: Option<Arc<Mutex<Injector>>>,
        allow_input: bool,
    ) -> Result<(Peer, String)> {
        let queue = gst::ElementFactory::make("queue")
            .property_from_str("leaky", "downstream")
            .property("max-size-buffers", 0u32)
            .property("max-size-bytes", 0u32)
            .property("max-size-time", 300_000_000u64)
            .build()?;
        let webrtc = gst::ElementFactory::make("webrtcbin")
            .property_from_str("bundle-policy", "max-bundle")
            .build()?;
        let w = &self.cfg.webrtc;
        if !w.stun_server.is_empty() {
            webrtc.set_property("stun-server", &w.stun_server);
        }
        if !w.turn_server.is_empty() {
            webrtc.emit_by_name::<bool>("add-turn-server", &[&w.turn_server]);
        }
        let ice = webrtc.property::<gst_webrtc::WebRTCICE>("ice-agent");
        ice.set_property("min-rtp-port", w.udp_port_min as u32);
        ice.set_property("max-rtp-port", w.udp_port_max as u32);

        self.pipeline.add_many([&queue, &webrtc])?;
        queue.link(&webrtc)?;
        let tr =
            webrtc.emit_by_name::<gst_webrtc::WebRTCRTPTransceiver>("get-transceiver", &[&0i32]);
        tr.set_property(
            "direction",
            gst_webrtc::WebRTCRTPTransceiverDirection::Sendonly,
        );
        // Reenviar los paquetes perdidos: sin esto, una wifi con pérdidas congela la imagen
        tr.set_property("do-nack", true);
        webrtc.sync_state_with_parent()?;
        queue.sync_state_with_parent()?;
        // El enlace con el `tee`, siempre lo último: si llega un paquete a una cola que aún no está en marcha,
        // esta responde FLUSHING, el `tee` lo propaga hacia atrás y el vídeo se para para todos sin ningún error.
        let tee_pad = self
            .tee
            .request_pad_simple("src_%u")
            .ok_or_else(|| anyhow!("tee sin pads"))?;
        tee_pad.link(&queue.static_pad("sink").unwrap())?;

        let peer = Peer {
            media: self.clone(),
            queue,
            webrtc: webrtc.clone(),
            tee_pad: Some(tee_pad),
            input: Arc::new(Mutex::new(None)),
            closed: Arc::new(AtomicBool::new(false)),
        };

        // DataChannel de entrada: lo crea el servidor, así va en la oferta.
        let dc = webrtc.emit_by_name::<gst_webrtc::WebRTCDataChannel>(
            "create-data-channel",
            &[&"input", &None::<gst::Structure>],
        );
        if let Some(inj) = input {
            *peer.input.lock().unwrap() =
                Some(Session::new(inj, allow_input, self.cfg.input.max_rate));
        }
        let sess = peer.input.clone();
        dc.connect_on_message_string(move |dc, msg| {
            let Some(msg) = msg else { return };
            let reply = match sess.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
                Some(s) => s.handle_text(msg),
                None => input_disabled_reply(msg),
            };
            if let Some(r) = reply {
                let _ = dc.send_string_full(Some(&r));
            }
        });
        let sess = peer.input.clone();
        dc.connect_on_close(move |_| {
            // Suelta dedos/teclas de este cliente
            sess.lock().unwrap_or_else(|p| p.into_inner()).take();
        });
        // Mantener vivo el canal mientras viva el webrtcbin
        unsafe { webrtc.set_data("dv-input-channel", dc) };

        // Oferta
        let (tx, rx) = tokio::sync::oneshot::channel();
        let wb = webrtc.clone();
        let promise = gst::Promise::with_change_func(move |reply| {
            let r = (|| -> Result<()> {
                let reply = reply
                    .map_err(|e| anyhow!("{e:?}"))?
                    .ok_or_else(|| anyhow!("sin respuesta"))?;
                let offer = reply
                    .value("offer")
                    .map_err(|e| anyhow!("{e}"))?
                    .get::<gst_webrtc::WebRTCSessionDescription>()?;
                wb.emit_by_name::<()>("set-local-description", &[&offer, &None::<gst::Promise>]);
                Ok(())
            })();
            let _ = tx.send(r);
        });
        webrtc.emit_by_name::<()>("create-offer", &[&None::<gst::Structure>, &promise]);
        tokio::time::timeout(Duration::from_secs(5), rx)
            .await
            .context("create-offer no respondió")??
            .context("create-offer")?;

        // Esperar a tener todos los candidatos (sin trickle)
        let (gtx, grx) = tokio::sync::oneshot::channel::<()>();
        let gtx = Mutex::new(Some(gtx));
        let complete = |w: &gst::Element| {
            w.property::<gst_webrtc::WebRTCICEGatheringState>("ice-gathering-state")
                == gst_webrtc::WebRTCICEGatheringState::Complete
        };
        let id = webrtc.connect_notify(Some("ice-gathering-state"), move |w, _| {
            if complete(w)
                && let Some(t) = gtx.lock().unwrap().take()
            {
                let _ = t.send(());
            }
        });
        if !complete(&webrtc)
            && tokio::time::timeout(Duration::from_secs(5), grx)
                .await
                .is_err()
        {
            tracing::warn!("la recogida de candidatos ICE no terminó en 5 s; se envía lo que haya");
        }
        webrtc.disconnect(id);
        let sdp = webrtc
            .property::<Option<gst_webrtc::WebRTCSessionDescription>>("local-description")
            .ok_or_else(|| anyhow!("sin descripción local"))?
            .sdp()
            .as_text()?;
        Ok((peer, sdp))
    }
}

fn input_disabled_reply(msg: &str) -> Option<String> {
    // Sin dispositivos de entrada: el ping sigue funcionando para medir RTT.
    match crate::input::protocol::Msg::parse(msg) {
        Ok(crate::input::protocol::Msg::Ping { ts }) => {
            Some(format!(r#"{{"t":"pong","ts":{ts}}}"#))
        }
        _ => None,
    }
}

/// Envuelve un fotograma en un buffer de GStreamer, sin copiarlo.
fn to_buffer(f: Arc<Frame>) -> gst::Buffer {
    let (w, h, stride) = (f.width, f.height, f.stride);
    let format = gst_video::VideoFormat::from_string(f.format.gst_name());
    let mut buf = gst::Buffer::from_slice(FrameBytes(f));
    if stride != w * 4 {
        let _ = gst_video::VideoMeta::add_full(
            buf.get_mut().unwrap(),
            gst_video::VideoFrameFlags::empty(),
            format,
            w,
            h,
            &[0],
            &[stride as i32],
        );
    }
    buf
}

/// Tras un cambio se repite la imagen seguido durante este tiempo, para que acabe de ganar nitidez.
const SETTLE: Duration = Duration::from_millis(500);
/// Después, con la pantalla quieta, basta con repetirla de vez en cuando.
const IDLE_PERIOD: Duration = Duration::from_millis(200);

/// Lleva los fotogramas a `appsrc` según llegan. Solo se codifica si alguien mira, y solo lo necesario:
/// cada cambio de la pantalla, al momento, y las repeticiones justas si está quieta.
fn spawn_pusher(
    src: gst_app::AppSrc,
    tee: gst::Element,
    latest: Arc<Latest>,
    fps: u32,
    stop: Arc<AtomicBool>,
) -> Result<()> {
    std::thread::Builder::new()
        .name("pusher".into())
        .spawn(move || {
            // Dos periodos: en una animación, un fotograma que llega algo tarde no provoca una repetición
            let repeat = Duration::from_secs_f64(2.0 / fps as f64);
            let mut last: Option<Arc<Frame>> = None;
            let mut changed = Instant::now();
            let mut caps_key = None;
            while !stop.load(Ordering::Relaxed) {
                let settling = changed.elapsed() < SETTLE;
                let max = if settling {
                    repeat
                } else {
                    IDLE_PERIOD.max(repeat)
                };
                let Some(f) = latest.wait(last.as_ref(), max) else {
                    continue;
                };
                if last.as_ref().is_none_or(|l| !Arc::ptr_eq(l, &f)) {
                    changed = Instant::now();
                }
                // El primero se codifica siempre: deja decidido el formato del vídeo para las ofertas
                let first = last.replace(f.clone()).is_none();
                if !first && tee.num_src_pads() == 0 {
                    continue;
                }
                let key = (f.width, f.height, f.format);
                if caps_key != Some(key) {
                    let caps = gst::Caps::builder("video/x-raw")
                        .field("format", f.format.gst_name())
                        .field("width", f.width as i32)
                        .field("height", f.height as i32)
                        .field("framerate", gst::Fraction::new(fps as i32, 1))
                        .build();
                    tracing::info!("vídeo: {}x{} {}", f.width, f.height, f.format.gst_name());
                    src.set_caps(Some(&caps));
                    caps_key = Some(key);
                }
                if src.push_buffer(to_buffer(f)).is_err() {
                    tracing::warn!("appsrc rechazó el fotograma");
                }
            }
        })?;
    Ok(())
}

pub struct Peer {
    media: Arc<Media>,
    queue: gst::Element,
    pub webrtc: gst::Element,
    tee_pad: Option<gst::Pad>,
    input: Arc<Mutex<Option<Session>>>,
    pub closed: Arc<AtomicBool>,
}

/// Aplica la respuesta SDP del navegador.
pub async fn apply_answer(webrtc: &gst::Element, sdp: &str) -> Result<()> {
    let msg = gst_sdp::SDPMessage::parse_buffer(sdp.as_bytes())
        .map_err(|_| anyhow!("SDP de respuesta inválido"))?;
    let answer = gst_webrtc::WebRTCSessionDescription::new(gst_webrtc::WebRTCSDPType::Answer, msg);
    let (tx, rx) = tokio::sync::oneshot::channel();
    let promise = gst::Promise::with_change_func(move |r| {
        let _ = tx.send(r.is_ok());
    });
    webrtc.emit_by_name::<()>("set-remote-description", &[&answer, &promise]);
    if !tokio::time::timeout(Duration::from_secs(5), rx)
        .await
        .context("set-remote-description no respondió")?
        .unwrap_or(false)
    {
        bail!("webrtcbin rechazó la respuesta SDP");
    }
    Ok(())
}

impl Peer {
    /// Activa o desactiva la entrada de este cliente sin reconectar (al desactivar suelta lo pulsado).
    pub fn set_input_allowed(&self, allowed: bool) {
        if let Some(s) = self
            .input
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_mut()
        {
            if !allowed {
                s.release_all();
            }
            s.allow_input = allowed;
        }
    }

    /// Al conectar pide un fotograma clave, para que empiece a ver ya. Si la conexión falla o se cierra, llama a `f`.
    pub fn on_disconnect(&self, f: impl Fn() + Send + Sync + 'static) {
        let (closed, media) = (self.closed.clone(), self.media.clone());
        self.webrtc
            .connect_notify(Some("connection-state"), move |w, _| {
                use gst_webrtc::WebRTCPeerConnectionState as S;
                let st = w.property::<S>("connection-state");
                tracing::debug!("conexión: {st:?}");
                if st == S::Connected {
                    media.request_keyframe();
                }
                if matches!(st, S::Failed | S::Closed) && !closed.swap(true, Ordering::SeqCst) {
                    f();
                }
            });
    }

    pub fn connection_state(&self) -> gst_webrtc::WebRTCPeerConnectionState {
        self.webrtc.property("connection-state")
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.input.lock().unwrap_or_else(|p| p.into_inner()).take();
        let Some(tee_pad) = self.tee_pad.take() else {
            return;
        };
        let (tee, pipeline, queue, webrtc) = (
            self.media.tee.clone(),
            self.media.pipeline.clone(),
            self.queue.clone(),
            self.webrtc.clone(),
        );
        // Desenganchar cuando el pad esté inactivo para no cortar un buffer a medias
        tee_pad.add_probe(gst::PadProbeType::IDLE, move |pad, _| {
            if let Some(peer) = pad.peer() {
                let _ = pad.unlink(&peer);
            }
            tee.release_request_pad(pad);
            let (pipeline, queue, webrtc) = (pipeline.clone(), queue.clone(), webrtc.clone());
            // Cambiar de estado fuera del hilo de streaming
            std::thread::spawn(move || {
                let _ = webrtc.set_state(gst::State::Null);
                let _ = queue.set_state(gst::State::Null);
                let _ = pipeline.remove_many([&queue, &webrtc]);
            });
            gst::PadProbeReturn::Remove
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::PixFmt;

    /// Sesiones reales (sin navegador) sobre el pipeline real, con una pantalla simulada que no para de cambiar.
    /// Necesita los plugins de GStreamer que instala scripts/install.sh.
    #[tokio::test]
    async fn clients_joining_never_stop_the_video() {
        let cfg: Config = toml::from_str("[video]\nwidth = 320\nheight = 240").unwrap();
        let (latest, stop) = (
            Arc::new(Latest::default()),
            Arc::new(AtomicBool::new(false)),
        );
        let media = Media::new(&cfg, latest.clone(), stop.clone()).unwrap();
        let encoded = || media.encoded.load(Ordering::Relaxed);
        let screen = {
            let stop = stop.clone();
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    latest.put(Frame {
                        data: vec![0; 320 * 240 * 4],
                        width: 320,
                        height: 240,
                        stride: 320 * 4,
                        format: PixFmt::Bgrx,
                    });
                    std::thread::sleep(Duration::from_micros(500));
                }
            })
        };

        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(encoded() <= 1, "sin nadie mirando no se codifica");

        for i in 1..=15 {
            let (peer, offer) = media.create_peer(None, false).await.unwrap();
            assert!(
                offer.contains("a=rtcp-fb:96 nack\r\n"),
                "sin reenvío de paquetes perdidos"
            );
            let before = encoded();
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(
                encoded() > before,
                "el vídeo se paró al entrar el cliente {i}"
            );
            drop(peer);
        }
        stop.store(true, Ordering::Relaxed);
        screen.join().unwrap();
        media.stop();
    }
}
