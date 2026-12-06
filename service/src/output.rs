//! Fija la resolución de la salida headless con `wlr-output-management-unstable-v1`
//! (cage la implementa; así no hace falta `wlr-randr`).

use anyhow::{Context, Result, bail};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry;
use wayland_client::{Connection, Dispatch, QueueHandle, event_created_child};
use wayland_protocols_wlr::output_management::v1::client::{
    zwlr_output_configuration_head_v1 as cfg_head, zwlr_output_configuration_v1 as cfg,
    zwlr_output_head_v1 as head, zwlr_output_manager_v1 as manager, zwlr_output_mode_v1 as mode,
};

/// (ancho, alto, refresco en mHz)
type Mode = (i32, i32, i32);

#[derive(Default)]
struct State {
    heads: Vec<(head::ZwlrOutputHeadV1, Option<Mode>, String)>, // (cabeza, modo actual, nombre)
    modes: Vec<(mode::ZwlrOutputModeV1, i32, i32, i32)>,
    current: Vec<(head::ZwlrOutputHeadV1, mode::ZwlrOutputModeV1)>,
    serial: Option<u32>,
    result: Option<bool>,
}

/// Ajusta la primera salida a `width`x`height`@`fps`. Devuelve `Ok(false)` si ya tenía ese modo.
pub fn set_mode(width: u32, height: u32, fps: u32) -> Result<bool> {
    let conn =
        Connection::connect_to_env().context("no puedo conectar con el compositor Wayland")?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn)?;
    let qh = queue.handle();
    let mgr: manager::ZwlrOutputManagerV1 = globals
        .bind(&qh, 1..=4, ())
        .context("el compositor no ofrece wlr-output-management")?;
    let mut st = State::default();
    while st.serial.is_none() {
        queue.blocking_dispatch(&mut st)?;
    }
    // Resolver el modo actual de cada cabeza
    for (h, m) in &st.current {
        if let Some((_, w, hh, r)) = st.modes.iter().find(|(mm, ..)| mm == m)
            && let Some(e) = st.heads.iter_mut().find(|(hd, ..)| hd == h)
        {
            e.1 = Some((*w, *hh, *r));
        }
    }
    let Some((h, cur, name)) = st.heads.first().cloned() else {
        bail!("el compositor no tiene salidas")
    };
    let refresh = (fps * 1000) as i32;
    if let Some((w, hh, _)) = cur
        && w == width as i32
        && hh == height as i32
    {
        tracing::info!("salida {name}: ya está a {width}x{height}");
        return Ok(false);
    }
    let config = mgr.create_configuration(st.serial.unwrap(), &qh, ());
    let ch = config.enable_head(&h, &qh, ());
    ch.set_custom_mode(width as i32, height as i32, refresh);
    config.apply();
    while st.result.is_none() {
        queue.blocking_dispatch(&mut st)?;
    }
    config.destroy();
    if st.result == Some(true) {
        tracing::info!("salida {name}: {width}x{height}@{fps}");
        Ok(true)
    } else {
        bail!("el compositor rechazó el modo {width}x{height}@{fps}")
    }
}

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

impl Dispatch<manager::ZwlrOutputManagerV1, ()> for State {
    fn event(
        st: &mut Self,
        _: &manager::ZwlrOutputManagerV1,
        ev: manager::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match ev {
            manager::Event::Head { head } => st.heads.push((head, None, String::new())),
            manager::Event::Done { serial } => st.serial = Some(serial),
            _ => {}
        }
    }
    event_created_child!(State, manager::ZwlrOutputManagerV1, [
        manager::EVT_HEAD_OPCODE => (head::ZwlrOutputHeadV1, ()),
    ]);
}

impl Dispatch<head::ZwlrOutputHeadV1, ()> for State {
    fn event(
        st: &mut Self,
        h: &head::ZwlrOutputHeadV1,
        ev: head::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match ev {
            head::Event::Mode { mode } => st.modes.push((mode, 0, 0, 0)),
            head::Event::CurrentMode { mode } => st.current.push((h.clone(), mode)),
            head::Event::Name { name } => {
                if let Some(e) = st.heads.iter_mut().find(|(hd, ..)| hd == h) {
                    e.2 = name;
                }
            }
            _ => {}
        }
    }
    event_created_child!(State, head::ZwlrOutputHeadV1, [
        head::EVT_MODE_OPCODE => (mode::ZwlrOutputModeV1, ()),
    ]);
}

impl Dispatch<mode::ZwlrOutputModeV1, ()> for State {
    fn event(
        st: &mut Self,
        m: &mode::ZwlrOutputModeV1,
        ev: mode::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(e) = st.modes.iter_mut().find(|(mm, ..)| mm == m) else {
            return;
        };
        match ev {
            mode::Event::Size { width, height } => {
                e.1 = width;
                e.2 = height;
            }
            mode::Event::Refresh { refresh } => e.3 = refresh,
            _ => {}
        }
    }
}

impl Dispatch<cfg::ZwlrOutputConfigurationV1, ()> for State {
    fn event(
        st: &mut Self,
        _: &cfg::ZwlrOutputConfigurationV1,
        ev: cfg::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        st.result = Some(matches!(ev, cfg::Event::Succeeded));
    }
}

impl Dispatch<cfg_head::ZwlrOutputConfigurationHeadV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &cfg_head::ZwlrOutputConfigurationHeadV1,
        _: cfg_head::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
