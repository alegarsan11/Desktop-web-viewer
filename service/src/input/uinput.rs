//! Dispositivos virtuales `uinput`: pantalla táctil MT tipo B, puntero absoluto y teclado.
//!
//! El compositor (libinput) los ve como hardware real, así que la entrada llega igual a
//! apps Wayland nativas y a apps X11 por Xwayland.

use std::io;

use evdev::uinput::VirtualDevice;
use evdev::{
    AbsInfo, AbsoluteAxisCode as Abs, AttributeSet, InputEvent, KeyCode, PropType,
    RelativeAxisCode as Rel, UinputAbsSetup,
};

use super::{Dev, MAX_SLOTS, Sink};

/// Prefijo de nombre: la regla udev lo usa para reconocer los dispositivos.
pub const NAME_PREFIX: &str = "desktop-viewer";

pub struct Uinput {
    touch: VirtualDevice,
    /// `None` mientras no se usa el ratón: sin dispositivo de puntero, cage oculta el cursor.
    pointer: Option<VirtualDevice>,
    keyboard: VirtualDevice,
    axes: (i32, i32),
}

fn abs(code: Abs, max: i32, res: i32) -> UinputAbsSetup {
    UinputAbsSetup::new(code, AbsInfo::new(0, 0, max, 0, 0, res))
}

impl Uinput {
    /// `width`/`height`: resolución del vídeo; el rango de los ejes coincide con ella.
    /// `with_pointer`: crear ya el puntero (si no, se crea al usarse el ratón, ver `Sink::set_pointer`).
    pub fn create(width: u32, height: u32, with_pointer: bool) -> io::Result<Self> {
        let (mx, my) = (width as i32 - 1, height as i32 - 1);
        // ~10 unidades/mm: libinput solo lo usa para umbrales de gestos.
        let res = 10;

        let touch = {
            let mut keys = AttributeSet::<KeyCode>::new();
            keys.insert(KeyCode::BTN_TOUCH);
            let mut props = AttributeSet::<PropType>::new();
            props.insert(PropType::DIRECT);
            VirtualDevice::builder()?
                .name(&format!("{NAME_PREFIX} touchscreen"))
                .with_properties(&props)?
                .with_keys(&keys)?
                .with_absolute_axis(&abs(Abs::ABS_X, mx, res))?
                .with_absolute_axis(&abs(Abs::ABS_Y, my, res))?
                .with_absolute_axis(&abs(Abs::ABS_MT_SLOT, MAX_SLOTS as i32 - 1, 0))?
                .with_absolute_axis(&abs(Abs::ABS_MT_TRACKING_ID, 65535, 0))?
                .with_absolute_axis(&abs(Abs::ABS_MT_POSITION_X, mx, res))?
                .with_absolute_axis(&abs(Abs::ABS_MT_POSITION_Y, my, res))?
                .build()?
        };

        let pointer = if with_pointer {
            Some(build_pointer(mx, my)?)
        } else {
            None
        };

        let keyboard = {
            let mut keys = AttributeSet::<KeyCode>::new();
            for k in super::keymap::all_keys() {
                keys.insert(k);
            }
            VirtualDevice::builder()?
                .name(&format!("{NAME_PREFIX} keyboard"))
                .with_keys(&keys)?
                .build()?
        };

        Ok(Uinput {
            touch,
            pointer,
            keyboard,
            axes: (mx, my),
        })
    }

    /// Rutas /dev/input/eventN creadas (para diagnóstico).
    pub fn dev_nodes(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        let devs = [
            Some(&mut self.touch),
            self.pointer.as_mut(),
            Some(&mut self.keyboard),
        ];
        for d in devs.into_iter().flatten() {
            if let Ok(nodes) = d.enumerate_dev_nodes_blocking() {
                out.extend(
                    nodes
                        .filter_map(Result::ok)
                        .map(|p| p.display().to_string()),
                );
            }
        }
        out
    }
}

impl Sink for Uinput {
    fn emit(&mut self, dev: Dev, events: &[InputEvent]) -> io::Result<()> {
        match dev {
            Dev::Touch => self.touch.emit(events),
            Dev::Pointer => match &mut self.pointer {
                Some(p) => p.emit(events),
                None => Err(io::Error::other("puntero virtual no creado")),
            },
            Dev::Keyboard => self.keyboard.emit(events),
        }
    }

    fn set_pointer(&mut self, present: bool) -> io::Result<()> {
        if present && self.pointer.is_none() {
            self.pointer = Some(build_pointer(self.axes.0, self.axes.1)?);
        } else if !present {
            self.pointer = None; // al cerrarse, el kernel retira el dispositivo
        }
        Ok(())
    }
}

/// Puntero absoluto tipo "tableta de VM" (como el usb-tablet de QEMU): libinput lo trata como ratón
/// con movimiento absoluto, así el cursor cae justo donde está el del navegador.
fn build_pointer(mx: i32, my: i32) -> io::Result<VirtualDevice> {
    let mut keys = AttributeSet::<KeyCode>::new();
    for k in [KeyCode::BTN_LEFT, KeyCode::BTN_RIGHT, KeyCode::BTN_MIDDLE] {
        keys.insert(k);
    }
    let mut rel = AttributeSet::<Rel>::new();
    for r in [
        Rel::REL_WHEEL,
        Rel::REL_HWHEEL,
        Rel::REL_WHEEL_HI_RES,
        Rel::REL_HWHEEL_HI_RES,
    ] {
        rel.insert(r);
    }
    VirtualDevice::builder()?
        .name(&format!("{NAME_PREFIX} pointer"))
        .with_keys(&keys)?
        .with_relative_axes(&rel)?
        .with_absolute_axis(&abs(Abs::ABS_X, mx, 0))?
        .with_absolute_axis(&abs(Abs::ABS_Y, my, 0))?
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{Injector, Session};
    use std::sync::{Arc, Mutex};

    /// Necesita escritura en /dev/uinput y lectura de /dev/input/event*: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn real_uinput_roundtrip() {
        // Un escritorio local también recibiría el toque: solo con permiso explícito.
        let desktop =
            std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some();
        if desktop && std::env::var_os("DV_TEST_ALLOW_DESKTOP").is_none() {
            eprintln!(
                "omitido: hay un escritorio (DISPLAY/WAYLAND_DISPLAY); DV_TEST_ALLOW_DESKTOP=1 para forzarlo"
            );
            return;
        }
        let mut dev = Uinput::create(1000, 1000, true).expect("crear dispositivos uinput");
        std::thread::sleep(std::time::Duration::from_millis(300));
        let node = dev
            .dev_nodes()
            .into_iter()
            .next()
            .expect("nodo de la pantalla táctil");
        let mut reader = evdev::Device::open(&node).expect("abrir el nodo");
        assert_eq!(reader.name(), Some("desktop-viewer touchscreen"));
        assert!(reader.properties().contains(PropType::DIRECT));
        let inj = Arc::new(Mutex::new(Injector::new(Box::new(dev), 1000, 1000)));
        let mut s = Session::new(inj, true, 1000.0);
        s.handle_text(r#"{"t":"td","id":1,"x":0.25,"y":0.75}"#);
        let evs: Vec<_> = reader.fetch_events().expect("leer eventos").collect();
        let x = evs.iter().find(|e| {
            e.event_type() == evdev::EventType::ABSOLUTE && e.code() == Abs::ABS_MT_POSITION_X.0
        });
        assert_eq!(x.map(|e| e.value()), Some(250));
        drop(s); // suelta el dedo
    }
}
