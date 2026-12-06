//! Entrada remota: mensajes del DataChannel -> eventos evdev en dispositivos `uinput`.
//!
//! `Injector` es único y compartido (los slots MT son globales); cada conexión tiene su `Session`,
//! que recuerda lo que ella tiene pulsado para soltarlo al desconectarse.

pub mod keymap;
pub mod protocol;
pub mod uinput;

use std::collections::{HashMap, HashSet};
use std::io;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use evdev::{AbsoluteAxisCode as Abs, EventType, InputEvent, KeyCode, RelativeAxisCode as Rel};

use protocol::Msg;

pub const MAX_SLOTS: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dev {
    Touch,
    Pointer,
    Keyboard,
}

/// Destino de los eventos (los dispositivos `uinput` reales, o un registro en las pruebas).
pub trait Sink: Send {
    fn emit(&mut self, dev: Dev, events: &[InputEvent]) -> io::Result<()>;
    /// Crea o retira el dispositivo de puntero (sin puntero, cage oculta el cursor).
    fn set_pointer(&mut self, present: bool) -> io::Result<()> {
        let _ = present;
        Ok(())
    }
}

/// Tiempo que tarda el compositor en abrir un puntero recién creado (udev + libinput): mientras tanto sus
/// eventos se guardan, para no perder el primer clic.
pub const POINTER_WARMUP: Duration = Duration::from_millis(300);
/// Tope de eventos guardados durante el arranque del puntero.
const MAX_PENDING: usize = 256;

/// Estado del puntero virtual cuando se oculta el cursor por inactividad.
struct PointerState {
    hide_after: Option<Duration>,
    present: bool,
    ready_at: Instant,
    last_use: Instant,
    pending: Vec<Vec<InputEvent>>,
    buttons: u8,
}

fn ev_abs(code: Abs, v: i32) -> InputEvent {
    InputEvent::new(EventType::ABSOLUTE.0, code.0, v)
}
fn ev_key(code: KeyCode, v: i32) -> InputEvent {
    InputEvent::new(EventType::KEY.0, code.0, v)
}
fn ev_rel(code: Rel, v: i32) -> InputEvent {
    InputEvent::new(EventType::RELATIVE.0, code.0, v)
}

#[derive(Debug, Clone, Copy)]
struct Slot {
    session: u64,
    pointer_id: u32,
}

pub struct Injector {
    sink: Box<dyn Sink>,
    w: u32,
    h: u32,
    slots: [Option<Slot>; MAX_SLOTS],
    next_tracking_id: i32,
    wheel_acc: (i32, i32),
    ptr: PointerState,
}

const BUTTONS: [KeyCode; 3] = [KeyCode::BTN_LEFT, KeyCode::BTN_MIDDLE, KeyCode::BTN_RIGHT];

impl Injector {
    pub fn new(sink: Box<dyn Sink>, width: u32, height: u32) -> Self {
        Injector {
            sink,
            w: width,
            h: height,
            slots: [None; MAX_SLOTS],
            next_tracking_id: 0,
            wheel_acc: (0, 0),
            ptr: PointerState {
                hide_after: None,
                present: true,
                ready_at: Instant::now(),
                last_use: Instant::now(),
                pending: Vec::new(),
                buttons: 0,
            },
        }
    }

    /// Oculta el cursor tras `after` sin usar el ratón: el puntero virtual solo existe mientras se usa
    /// (el sink debe crearse sin puntero). Necesita `tick` periódico (`spawn_housekeeping`).
    pub fn with_hide_cursor(mut self, after: Duration) -> Self {
        self.ptr.hide_after = Some(after);
        self.ptr.present = false;
        self
    }

    pub fn pointer_present(&self) -> bool {
        self.ptr.present
    }

    fn emit_pointer(&mut self, ev: Vec<InputEvent>, now: Instant) {
        self.ptr.last_use = now;
        if !self.ptr.present {
            if let Err(e) = self.sink.set_pointer(true) {
                tracing::warn!("no puedo crear el puntero virtual: {e}");
                return;
            }
            self.ptr.present = true;
            self.ptr.ready_at = now + POINTER_WARMUP;
            tracing::debug!("puntero virtual creado (cursor visible)");
        }
        if now < self.ptr.ready_at {
            if self.ptr.pending.len() < MAX_PENDING {
                self.ptr.pending.push(ev);
            }
            return;
        }
        self.flush_pointer();
        self.emit(Dev::Pointer, &ev);
    }

    fn flush_pointer(&mut self) {
        for ev in std::mem::take(&mut self.ptr.pending) {
            self.emit(Dev::Pointer, &ev);
        }
    }

    /// Envía los eventos guardados cuando el puntero ya está listo y lo retira tras la inactividad.
    pub fn tick(&mut self, now: Instant) {
        if !self.ptr.present {
            return;
        }
        if !self.ptr.pending.is_empty() && now >= self.ptr.ready_at {
            self.flush_pointer();
        }
        let Some(after) = self.ptr.hide_after else {
            return;
        };
        let idle = now.saturating_duration_since(self.ptr.last_use) >= after;
        if idle && self.ptr.buttons == 0 && self.ptr.pending.is_empty() {
            match self.sink.set_pointer(false) {
                Ok(()) => {
                    self.ptr.present = false;
                    self.wheel_acc = (0, 0);
                    tracing::debug!("puntero virtual retirado (cursor oculto)");
                }
                Err(e) => tracing::warn!("no puedo retirar el puntero virtual: {e}"),
            }
        }
    }

    fn px(&self, x: f64, y: f64) -> (i32, i32) {
        (
            (x * (self.w - 1) as f64).round() as i32,
            (y * (self.h - 1) as f64).round() as i32,
        )
    }

    fn emit(&mut self, dev: Dev, ev: &[InputEvent]) {
        if let Err(e) = self.sink.emit(dev, ev) {
            tracing::warn!("uinput ({dev:?}): {e}");
        }
    }

    fn find_slot(&self, session: u64, pointer_id: u32) -> Option<usize> {
        self.slots.iter().position(
            |s| matches!(s, Some(s) if s.session == session && s.pointer_id == pointer_id),
        )
    }

    fn primary_slot(&self) -> Option<usize> {
        self.slots.iter().position(Option::is_some)
    }

    pub fn active_touches(&self) -> usize {
        self.slots.iter().flatten().count()
    }

    pub fn touch_down(&mut self, session: u64, pointer_id: u32, x: f64, y: f64) {
        if self.find_slot(session, pointer_id).is_some() {
            return self.touch_move(session, pointer_id, x, y);
        }
        let Some(slot) = self.slots.iter().position(Option::is_none) else {
            tracing::debug!("sin slots libres: se ignora el dedo {pointer_id}");
            return;
        };
        let first = self.active_touches() == 0;
        self.slots[slot] = Some(Slot {
            session,
            pointer_id,
        });
        let tid = self.next_tracking_id;
        self.next_tracking_id = (self.next_tracking_id + 1) % 65536;
        let (px, py) = self.px(x, y);
        let mut ev = vec![
            ev_abs(Abs::ABS_MT_SLOT, slot as i32),
            ev_abs(Abs::ABS_MT_TRACKING_ID, tid),
            ev_abs(Abs::ABS_MT_POSITION_X, px),
            ev_abs(Abs::ABS_MT_POSITION_Y, py),
        ];
        if first {
            ev.push(ev_key(KeyCode::BTN_TOUCH, 1));
        }
        if self.primary_slot() == Some(slot) {
            ev.extend([ev_abs(Abs::ABS_X, px), ev_abs(Abs::ABS_Y, py)]);
        }
        self.emit(Dev::Touch, &ev);
    }

    pub fn touch_move(&mut self, session: u64, pointer_id: u32, x: f64, y: f64) {
        let Some(slot) = self.find_slot(session, pointer_id) else {
            return;
        };
        let (px, py) = self.px(x, y);
        let mut ev = vec![
            ev_abs(Abs::ABS_MT_SLOT, slot as i32),
            ev_abs(Abs::ABS_MT_POSITION_X, px),
            ev_abs(Abs::ABS_MT_POSITION_Y, py),
        ];
        if self.primary_slot() == Some(slot) {
            ev.extend([ev_abs(Abs::ABS_X, px), ev_abs(Abs::ABS_Y, py)]);
        }
        self.emit(Dev::Touch, &ev);
    }

    pub fn touch_up(&mut self, session: u64, pointer_id: u32) {
        let Some(slot) = self.find_slot(session, pointer_id) else {
            return;
        };
        self.slots[slot] = None;
        let mut ev = vec![
            ev_abs(Abs::ABS_MT_SLOT, slot as i32),
            ev_abs(Abs::ABS_MT_TRACKING_ID, -1),
        ];
        if self.active_touches() == 0 {
            ev.push(ev_key(KeyCode::BTN_TOUCH, 0));
        }
        self.emit(Dev::Touch, &ev);
    }

    pub fn release_touches_of(&mut self, session: u64) {
        let mine: Vec<u32> = self
            .slots
            .iter()
            .flatten()
            .filter(|s| s.session == session)
            .map(|s| s.pointer_id)
            .collect();
        for p in mine {
            self.touch_up(session, p);
        }
    }

    pub fn pointer_move(&mut self, x: f64, y: f64) {
        let (px, py) = self.px(x, y);
        self.emit_pointer(
            vec![ev_abs(Abs::ABS_X, px), ev_abs(Abs::ABS_Y, py)],
            Instant::now(),
        );
    }

    pub fn button(&mut self, b: u8, pressed: bool) {
        let i = b.min(2) as usize;
        if !pressed && !self.ptr.present {
            return; // sin puntero no hay nada pulsado: no recrearlo solo para soltar
        }
        if pressed {
            self.ptr.buttons |= 1 << i;
        } else {
            self.ptr.buttons &= !(1 << i);
        }
        self.emit_pointer(vec![ev_key(BUTTONS[i], pressed as i32)], Instant::now());
    }

    /// Deltas en píxeles del navegador (100 px ≈ una muesca). Se emiten en alta resolución (120 = muesca)
    /// y también en muescas enteras para los clientes que solo leen `REL_WHEEL`.
    pub fn wheel(&mut self, dx: f64, dy: f64) {
        let hv = (-dy * 1.2).round() as i32; // navegador: +dy = hacia abajo; evdev: +REL_WHEEL = hacia arriba
        let hh = (dx * 1.2).round() as i32;
        let mut ev = Vec::new();
        if hv != 0 {
            self.wheel_acc.0 += hv;
            ev.push(ev_rel(Rel::REL_WHEEL_HI_RES, hv));
            let n = self.wheel_acc.0 / 120;
            if n != 0 {
                self.wheel_acc.0 -= n * 120;
                ev.push(ev_rel(Rel::REL_WHEEL, n));
            }
        }
        if hh != 0 {
            self.wheel_acc.1 += hh;
            ev.push(ev_rel(Rel::REL_HWHEEL_HI_RES, hh));
            let n = self.wheel_acc.1 / 120;
            if n != 0 {
                self.wheel_acc.1 -= n * 120;
                ev.push(ev_rel(Rel::REL_HWHEEL, n));
            }
        }
        if !ev.is_empty() {
            self.emit_pointer(ev, Instant::now());
        }
    }

    pub fn key(&mut self, k: KeyCode, pressed: bool) {
        self.emit(Dev::Keyboard, &[ev_key(k, pressed as i32)]);
    }
}

/// Hilo que llama a `Injector::tick` cada 50 ms (eventos del puntero recién creado y ocultado del cursor).
pub fn spawn_housekeeping(inj: Arc<Mutex<Injector>>) -> io::Result<()> {
    std::thread::Builder::new()
        .name("input-tick".into())
        .spawn(move || {
            loop {
                std::thread::sleep(Duration::from_millis(50));
                inj.lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .tick(Instant::now());
            }
        })
        .map(|_| ())
}

/// Límite de tasa (cubo de fichas). Solo se aplica a los mensajes de movimiento:
/// los de soltar se procesan siempre para no dejar dedos o teclas "pegados".
struct RateLimiter {
    rate: f64,
    burst: f64,
    tokens: f64,
    last: Instant,
}

impl RateLimiter {
    fn new(rate: f64) -> Self {
        RateLimiter {
            rate,
            burst: rate * 2.0,
            tokens: rate * 2.0,
            last: Instant::now(),
        }
    }
    fn allow(&mut self) -> bool {
        let now = Instant::now();
        self.tokens =
            (self.tokens + now.duration_since(self.last).as_secs_f64() * self.rate).min(self.burst);
        self.last = now;
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

static NEXT_SESSION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Estado de entrada de una conexión. Al soltarse (`Drop`) libera todo lo que tenga pulsado.
pub struct Session {
    id: u64,
    inj: Arc<Mutex<Injector>>,
    /// `false` para observadores (token con `mode=view` o desactivado por la app que incrusta el visor).
    pub allow_input: bool,
    keys: HashSet<KeyCode>,
    buttons: HashSet<u8>,
    limiter: RateLimiter,
    pub dropped: u64,
    pub unknown_keys: HashMap<String, u32>,
}

impl Session {
    pub fn new(inj: Arc<Mutex<Injector>>, allow_input: bool, max_rate: f64) -> Self {
        Session {
            id: NEXT_SESSION.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            inj,
            allow_input,
            keys: HashSet::new(),
            buttons: HashSet::new(),
            limiter: RateLimiter::new(max_rate),
            dropped: 0,
            unknown_keys: HashMap::new(),
        }
    }

    /// Procesa un mensaje de texto. Devuelve la respuesta a enviar por el canal, si la hay.
    pub fn handle_text(&mut self, text: &str) -> Option<String> {
        match Msg::parse(text) {
            Ok(m) => self.handle(m),
            Err(e) => {
                self.dropped += 1;
                tracing::debug!("mensaje de entrada inválido: {e:?}");
                None
            }
        }
    }

    pub fn handle(&mut self, m: Msg) -> Option<String> {
        if let Msg::Ping { ts } = m {
            return Some(format!(r#"{{"t":"pong","ts":{ts}}}"#));
        }
        if !self.allow_input {
            self.dropped += 1;
            return None;
        }
        let is_motion = matches!(
            m,
            Msg::TouchMove { .. }
                | Msg::Move { .. }
                | Msg::Wheel { .. }
                | Msg::TouchDown { .. }
                | Msg::Down { .. }
                | Msg::KeyDown { .. }
        );
        if is_motion && !self.limiter.allow() {
            self.dropped += 1;
            return None;
        }
        let mut inj = self.inj.lock().unwrap_or_else(|p| p.into_inner());
        match m {
            Msg::TouchDown { id, x, y } => inj.touch_down(self.id, id, x, y),
            Msg::TouchMove { id, x, y } => inj.touch_move(self.id, id, x, y),
            Msg::TouchUp { id } | Msg::TouchCancel { id } => inj.touch_up(self.id, id),
            Msg::Move { x, y } => inj.pointer_move(x, y),
            Msg::Down { x, y, b } => {
                inj.pointer_move(x, y);
                if self.buttons.insert(b) {
                    inj.button(b, true);
                }
            }
            Msg::Up { x, y, b } => {
                inj.pointer_move(x, y);
                if self.buttons.remove(&b) {
                    inj.button(b, false);
                }
            }
            Msg::Wheel { dx, dy } => inj.wheel(dx, dy),
            Msg::KeyDown { c } => match keymap::from_js_code(&c) {
                Some(k) => {
                    // La autorrepetición la genera el compositor: no se reenvían pulsaciones repetidas.
                    if self.keys.insert(k) {
                        inj.key(k, true);
                    }
                }
                None => {
                    if self.unknown_keys.len() < 64 {
                        *self.unknown_keys.entry(c).or_default() += 1;
                    }
                }
            },
            Msg::KeyUp { c } => {
                if let Some(k) = keymap::from_js_code(&c)
                    && self.keys.remove(&k)
                {
                    inj.key(k, false);
                }
            }
            Msg::ReleaseAll => {
                drop(inj);
                self.release_all();
            }
            Msg::Ping { .. } => unreachable!(),
        }
        None
    }

    pub fn release_all(&mut self) {
        let mut inj = self.inj.lock().unwrap_or_else(|p| p.into_inner());
        inj.release_touches_of(self.id);
        for b in self.buttons.drain() {
            inj.button(b, false);
        }
        for k in self.keys.drain() {
            inj.key(k, false);
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.release_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Log = Arc<Mutex<Vec<(Dev, Vec<(u16, u16, i32)>)>>>;

    struct Rec(Log);
    impl Sink for Rec {
        fn emit(&mut self, dev: Dev, events: &[InputEvent]) -> io::Result<()> {
            self.0.lock().unwrap().push((
                dev,
                events
                    .iter()
                    .map(|e| (e.event_type().0, e.code(), e.value()))
                    .collect(),
            ));
            Ok(())
        }
        fn set_pointer(&mut self, present: bool) -> io::Result<()> {
            // Marca en el registro: (u16::MAX, 0, 1 = creado | 0 = retirado)
            self.0
                .lock()
                .unwrap()
                .push((Dev::Pointer, vec![(u16::MAX, 0, present as i32)]));
            Ok(())
        }
    }

    fn setup() -> (Arc<Mutex<Injector>>, Log) {
        let log: Log = Default::default();
        let inj = Arc::new(Mutex::new(Injector::new(
            Box::new(Rec(log.clone())),
            1001,
            501,
        )));
        (inj, log)
    }

    const ABS: u16 = EventType::ABSOLUTE.0;
    const KEY: u16 = EventType::KEY.0;

    #[test]
    fn two_fingers_use_two_slots() {
        let (inj, log) = setup();
        let mut s = Session::new(inj.clone(), true, 1000.0);
        s.handle_text(r#"{"t":"td","id":7,"x":0.5,"y":0.5}"#);
        s.handle_text(r#"{"t":"td","id":9,"x":1,"y":0}"#);
        assert_eq!(inj.lock().unwrap().active_touches(), 2);
        let l = log.lock().unwrap();
        // Primer dedo: slot 0, tracking 0, posición escalada, BTN_TOUCH, y ABS_X/Y (es el primario)
        assert_eq!(
            l[0].1,
            vec![
                (ABS, Abs::ABS_MT_SLOT.0, 0),
                (ABS, Abs::ABS_MT_TRACKING_ID.0, 0),
                (ABS, Abs::ABS_MT_POSITION_X.0, 500),
                (ABS, Abs::ABS_MT_POSITION_Y.0, 250),
                (KEY, KeyCode::BTN_TOUCH.0, 1),
                (ABS, Abs::ABS_X.0, 500),
                (ABS, Abs::ABS_Y.0, 250)
            ]
        );
        // Segundo dedo: slot 1, sin BTN_TOUCH ni ABS_X/Y
        assert_eq!(
            l[1].1,
            vec![
                (ABS, Abs::ABS_MT_SLOT.0, 1),
                (ABS, Abs::ABS_MT_TRACKING_ID.0, 1),
                (ABS, Abs::ABS_MT_POSITION_X.0, 1000),
                (ABS, Abs::ABS_MT_POSITION_Y.0, 0)
            ]
        );
    }

    #[test]
    fn last_finger_up_releases_btn_touch() {
        let (inj, log) = setup();
        let mut s = Session::new(inj, true, 1000.0);
        s.handle_text(r#"{"t":"td","id":1,"x":0,"y":0}"#);
        s.handle_text(r#"{"t":"td","id":2,"x":0,"y":0}"#);
        s.handle_text(r#"{"t":"tu","id":1}"#);
        s.handle_text(r#"{"t":"tu","id":2}"#);
        let l = log.lock().unwrap();
        assert_eq!(
            l[2].1,
            vec![
                (ABS, Abs::ABS_MT_SLOT.0, 0),
                (ABS, Abs::ABS_MT_TRACKING_ID.0, -1)
            ]
        );
        assert_eq!(
            l[3].1,
            vec![
                (ABS, Abs::ABS_MT_SLOT.0, 1),
                (ABS, Abs::ABS_MT_TRACKING_ID.0, -1),
                (KEY, KeyCode::BTN_TOUCH.0, 0)
            ]
        );
    }

    #[test]
    fn slots_are_limited() {
        let (inj, _log) = setup();
        let mut s = Session::new(inj.clone(), true, 1000.0);
        for id in 0..15 {
            s.handle_text(&format!(r#"{{"t":"td","id":{id},"x":0,"y":0}}"#));
        }
        assert_eq!(inj.lock().unwrap().active_touches(), MAX_SLOTS);
    }

    #[test]
    fn dropping_session_releases_everything() {
        let (inj, log) = setup();
        {
            let mut s = Session::new(inj.clone(), true, 1000.0);
            s.handle_text(r#"{"t":"td","id":1,"x":0,"y":0}"#);
            s.handle_text(r#"{"t":"kd","c":"KeyA"}"#);
            s.handle_text(r#"{"t":"d","x":0,"y":0,"b":0}"#);
        }
        assert_eq!(inj.lock().unwrap().active_touches(), 0);
        let l = log.lock().unwrap();
        assert!(
            l.iter()
                .any(|(d, e)| *d == Dev::Keyboard && e == &vec![(KEY, KeyCode::KEY_A.0, 0)])
        );
        assert!(
            l.iter()
                .any(|(d, e)| *d == Dev::Pointer && e == &vec![(KEY, KeyCode::BTN_LEFT.0, 0)])
        );
    }

    #[test]
    fn sessions_do_not_release_each_others_fingers() {
        let (inj, _log) = setup();
        let mut a = Session::new(inj.clone(), true, 1000.0);
        let mut b = Session::new(inj.clone(), true, 1000.0);
        a.handle_text(r#"{"t":"td","id":1,"x":0,"y":0}"#);
        b.handle_text(r#"{"t":"td","id":1,"x":0,"y":0}"#);
        b.handle_text(r#"{"t":"tu","id":1}"#);
        assert_eq!(inj.lock().unwrap().active_touches(), 1);
        drop(a);
        assert_eq!(inj.lock().unwrap().active_touches(), 0);
    }

    #[test]
    fn observers_cannot_inject_but_can_ping() {
        let (inj, log) = setup();
        let mut s = Session::new(inj, false, 1000.0);
        s.handle_text(r#"{"t":"td","id":1,"x":0,"y":0}"#);
        assert_eq!(
            s.handle_text(r#"{"t":"ping","ts":42}"#).as_deref(),
            Some(r#"{"t":"pong","ts":42}"#)
        );
        assert!(log.lock().unwrap().is_empty());
    }

    #[test]
    fn key_repeat_is_not_forwarded() {
        let (inj, log) = setup();
        let mut s = Session::new(inj, true, 1000.0);
        s.handle_text(r#"{"t":"kd","c":"KeyB"}"#);
        s.handle_text(r#"{"t":"kd","c":"KeyB"}"#);
        s.handle_text(r#"{"t":"ku","c":"KeyB"}"#);
        assert_eq!(log.lock().unwrap().len(), 2);
    }

    #[test]
    fn wheel_accumulates_hi_res() {
        let (inj, log) = setup();
        let mut s = Session::new(inj, true, 1000.0);
        s.handle_text(r#"{"t":"w","dx":0,"dy":-50}"#); // 60 hi-res, sin muesca entera todavía
        s.handle_text(r#"{"t":"w","dx":0,"dy":-50}"#); // 120 acumulado -> 1 muesca
        let l = log.lock().unwrap();
        assert_eq!(
            l[0].1,
            vec![(EventType::RELATIVE.0, Rel::REL_WHEEL_HI_RES.0, 60)]
        );
        assert_eq!(
            l[1].1,
            vec![
                (EventType::RELATIVE.0, Rel::REL_WHEEL_HI_RES.0, 60),
                (EventType::RELATIVE.0, Rel::REL_WHEEL.0, 1)
            ]
        );
    }

    #[test]
    fn rate_limit_drops_motion_but_not_release() {
        let (inj, _log) = setup();
        let mut s = Session::new(inj.clone(), true, 5.0); // ráfaga de 10
        s.handle_text(r#"{"t":"td","id":1,"x":0,"y":0}"#);
        for _ in 0..50 {
            s.handle_text(r#"{"t":"tm","id":1,"x":0.1,"y":0.1}"#);
        }
        assert!(s.dropped > 0);
        s.handle_text(r#"{"t":"tu","id":1}"#);
        assert_eq!(inj.lock().unwrap().active_touches(), 0);
    }

    fn hidden_setup() -> (Injector, Log) {
        let log: Log = Default::default();
        let inj = Injector::new(Box::new(Rec(log.clone())), 1001, 501)
            .with_hide_cursor(Duration::from_secs(3));
        (inj, log)
    }

    fn plug_events(log: &Log) -> Vec<i32> {
        let log = log.lock().unwrap();
        log.iter()
            .filter_map(|(_, ev)| (ev[0].0 == u16::MAX).then_some(ev[0].2))
            .collect()
    }

    fn pointer_events(log: &Log) -> usize {
        let log = log.lock().unwrap();
        log.iter()
            .filter(|(d, ev)| *d == Dev::Pointer && ev[0].0 != u16::MAX)
            .count()
    }

    #[test]
    fn cursor_hidden_until_mouse_used_then_hidden_again() {
        let (mut inj, log) = hidden_setup();
        assert!(!inj.pointer_present());
        let t0 = Instant::now();
        inj.pointer_move(0.5, 0.5);
        assert_eq!(plug_events(&log), vec![1], "el ratón crea el puntero");
        assert_eq!(
            pointer_events(&log),
            0,
            "eventos retenidos hasta que el compositor lo abra"
        );
        inj.tick(t0 + POINTER_WARMUP + Duration::from_millis(10));
        assert_eq!(pointer_events(&log), 1, "eventos retenidos enviados");
        inj.tick(t0 + Duration::from_secs(2));
        assert!(inj.pointer_present());
        inj.tick(t0 + Duration::from_secs(4));
        assert!(!inj.pointer_present(), "oculto tras la inactividad");
        assert_eq!(plug_events(&log), vec![1, 0]);
    }

    #[test]
    fn first_click_survives_pointer_warmup_in_order() {
        let (mut inj, log) = hidden_setup();
        inj.pointer_move(0.1, 0.1);
        inj.button(0, true);
        inj.button(0, false);
        inj.tick(Instant::now() + POINTER_WARMUP);
        let log = log.lock().unwrap();
        let kinds: Vec<u16> = log
            .iter()
            .filter(|(_, ev)| ev[0].0 != u16::MAX)
            .map(|(_, ev)| ev[0].0)
            .collect();
        assert_eq!(
            kinds,
            vec![ABS, KEY, KEY],
            "mover, pulsar, soltar: en orden y por separado"
        );
    }

    #[test]
    fn held_button_keeps_cursor() {
        let (mut inj, _log) = hidden_setup();
        let t0 = Instant::now();
        inj.button(0, true);
        inj.tick(t0 + Duration::from_secs(60));
        assert!(inj.pointer_present(), "no se retira con un botón pulsado");
        inj.button(0, false);
        inj.tick(t0 + Duration::from_secs(120));
        assert!(!inj.pointer_present());
    }

    #[test]
    fn touch_never_shows_cursor() {
        let (mut inj, log) = hidden_setup();
        inj.touch_down(1, 1, 0.5, 0.5);
        inj.touch_move(1, 1, 0.6, 0.6);
        inj.touch_up(1, 1);
        inj.button(0, false); // soltar sin puntero no lo crea
        inj.tick(Instant::now() + Duration::from_secs(10));
        assert!(plug_events(&log).is_empty());
        assert!(!inj.pointer_present());
    }
}
