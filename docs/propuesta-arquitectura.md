# Propuesta de arquitectura: visor remoto multitouch para entorno profesional / embebido

> Estado: **implementada** (fases 1 a 5). Las desviaciones respecto a este borrador están en la sección 9.

## 1. Objetivo

Un equipo (el *host*) ejecuta una aplicación y la **renderiza allí mismo**, con GPU. Otro equipo
(PC, tablet, móvil) la **ve y la controla desde un navegador**, con **multitouch real**. Nada de la
aplicación se ejecuta en el cliente: el cliente solo recibe vídeo y envía entrada.

Requisitos:

- Renderizado en el host, visualización y control en remoto.
- Compatibilidad **multitouch** (varios dedos, gestos).
- Apto para entorno profesional y, posiblemente, embebido: pocos procesos, arranque fiable,
  supervisión, bajo consumo y despliegue reproducible.

## 2. Estado actual

Cadena actual (ver README):

```
App Java ─► Xwayland ─► Weston (GPU, backend PipeWire)
                             │ nodo PipeWire
                        GStreamer (pipewiresrc → H.264)
                             │ RTSP :8554
                         MediaMTX ──WebRTC :8889──► Navegador
                                                        │ ratón/teclado
                                                        ▼ WebSocket :8090
                                            input-server.py ─► XTEST ─► Xwayland
```

### Problemas para un entorno profesional

| Área | Problema |
|---|---|
| Multitouch | XTEST solo inyecta **un puntero y un teclado**. No existe multitouch en XTEST: es un límite de diseño. |
| Alcance de la entrada | XTEST solo llega a apps **X11**; las apps Wayland nativas no reciben nada. |
| Teclado | El backend PipeWire de Weston puede no tener dispositivo de entrada, por lo que Xwayland no daría foco de teclado (sospecha abierta en el README). |
| Saltos de vídeo | Weston → PipeWire → GStreamer → RTSP → MediaMTX → WebRTC: muchos procesos, latencia y puntos de fallo. |
| Dependencias | Weston ≥ 12 con backend PipeWire, versiones que varían según distro. |
| Orquestación | `unido.sh` arranca todo con esperas y detección de sockets; no hay supervisión ni reinicio. |
| Seguridad | Token en la URL, certificado autofirmado, puertos separados (8090, 8889, 8189). |
| Portabilidad | Python + varios paquetes en el dispositivo final. |

## 3. Arquitectura objetivo

```
App (X11 / Wayland / Java) ─► Weston (kiosko, GPU)
                                   │ frames (PipeWire / DMA-BUF)
                                   ▼
                    Servicio único de streaming y control
                    ├─ Codificación H.264 por hardware ─► WebRTC (vídeo) ──► Navegador remoto
                    └─ DataChannel ◄── Pointer Events (multitouch)
                             │
                             ▼ uinput (táctil virtual, protocolo MT tipo B)
                        Weston / libinput
```

Ideas clave:

1. **Entrada por `uinput`**: un dispositivo táctil virtual que el compositor ve como hardware real.
2. **Un solo servicio** que hace WebRTC (vídeo + entrada por DataChannel) y sustituye a
   MediaMTX, RTSP, el WebSocket aparte y `input-server.py`.
3. **Codificación por hardware** según la plataforma.
4. **systemd** (o contenedor / imagen Yocto) en lugar de un script de shell.

## 4. Decisiones técnicas

### 4.1 Entrada multitouch: `uinput` en lugar de XTEST

- Se crea un dispositivo con protocolo **MT tipo B** (slots, `ABS_MT_SLOT`, `ABS_MT_TRACKING_ID`,
  `ABS_MT_POSITION_X/Y`, opcionalmente `ABS_MT_PRESSURE`).
- Weston/libinput lo trata como una pantalla táctil real: funciona con apps X11 **y** Wayland y
  entrega gestos multitouch reales.
- Resuelve de paso la sospecha del teclado (se puede añadir un teclado virtual en el mismo servicio).
- En el navegador: **Pointer Events** (`pointerId`, `pointerdown/move/up/cancel`) con
  `touch-action: none` sobre el vídeo. Cada `pointerId` activo se asigna a un slot MT.
- Normalizar coordenadas a la resolución del vídeo, no a la de la ventana del navegador.
- Requisitos: acceso a `/dev/uinput` (regla udev + grupo dedicado; en contenedor,
  `--device /dev/uinput`).
- Alternativas valoradas:
  - `libei` / protocolos virtuales de Wayland: más “limpios” pero menos maduros para multitouch.
  - Seguir con XTEST: descartado, no cumple el requisito.

### 4.2 Streaming: WebRTC con un único proceso

- **GStreamer con `webrtcbin`** o `webrtcsink` (gst-plugins-rs), capturando con `pipewiresrc`.
- Se elimina MediaMTX y RTSP; la entrada viaja por **DataChannel**, así que un solo canal y menos latencia.
- Codificador por plataforma:

| Plataforma | Codificador |
|---|---|
| Intel / AMD | `vah264enc` (VA-API) |
| NVIDIA | `nvh264enc` |
| ARM (i.MX, RK3588, etc.) | V4L2 (`v4l2h264enc`) o el específico del SoC |
| Jetson | `nvv4l2h264enc` |
| Sin GPU | `x264enc` (solo respaldo) |

- Ajustes de baja latencia: sin B-frames, `tune=zerolatency`, GOP corto, colas `leaky=downstream`.
- Señalización: HTTP(S) simple en el mismo servicio (intercambio SDP) o WebSocket de señalización.

### 4.3 Compositor

- Mantener **Weston en modo kiosko** (`kiosk-shell`) con renderer GL: valida el caso actual.
- Alternativa más ligera: **cage** (un compositor de una sola app a pantalla completa) o **labwc**.
- Con la entrada por `uinput` ya no hace falta depender del Xwayland “propio” para inyectar.

### 4.4 Lenguaje del servicio

| Opción | Pros | Contras |
|---|---|---|
| **Rust** (`gstreamer-rs`, `tokio`, `axum`, `evdev`/uinput) | Binario estático, bajo consumo, seguro, ideal para embebido | Curva de aprendizaje, compilación cruzada |
| **Go** (`pion/webrtc`) | Despliegue sencillo, buena ergonomía | Codificación hardware más incómoda |
| **Python** (asyncio) | Rapidísimo para prototipo | Intérprete y dependencias en el dispositivo; no recomendado para producción embebida |

**Recomendación:** prototipar el servicio `uinput` en Python (aprovecha lo que hay) y llevarlo a
**Rust** para producción.

### 4.5 Despliegue y operación

- **systemd**: unidades para el compositor, la app y el servicio, con `Restart=on-failure`,
  `After=`/`Requires=` y *watchdog*. Elimina los `sleep` y las esperas de `unido.sh`.
- **PC / servidor**: contenedor (Podman/Docker) con `--device /dev/dri --device /dev/uinput`.
- **Embebido**: imagen **Yocto** o **Buildroot** con la receta del servicio.
- Logs a `journald`; métricas básicas (FPS, bitrate, RTT, clientes conectados).

### 4.6 Seguridad

- **HTTPS** real (certificado de la organización o ACME); el `certs/auto.crt` autofirmado no vale
  para producción.
- Autenticación real (token firmado de corta vida, mTLS u OIDC) en lugar de `?token=` en la URL.
- Un único puerto expuesto; el resto, solo en `localhost`.
- Control de **quién controla**: modo solo lectura (observador) frente a modo control, y un
  único controlador activo a la vez (o arbitraje explícito).
- Límite de tasa de eventos y validación de los mensajes de entrada.
- No exponer a internet sin VPN o proxy inverso con autenticación.

## 5. Ruta de migración (incremental)

| Fase | Contenido | Resultado verificable |
|---|---|---|
| 1 | Servidor `uinput` multitouch + cliente con Pointer Events; se mantiene el vídeo actual | `web/touch-test.html` muestra varios dedos simultáneos y pellizcar/rotar funciona en una app |
| 2 | Servicio único con `webrtcbin`/`webrtcsink`; quitar MediaMTX y el WebSocket aparte | Un solo puerto; latencia medida y menor que la actual |
| 3 | Sustituir `unido.sh` por unidades systemd | Arranque en frío sin intervención y reinicio automático si algo cae |
| 4 | Seguridad (HTTPS, autenticación, roles) | Auditoría básica superada |
| 5 | Empaquetado (contenedor o imagen Yocto) y compilación cruzada | Imagen reproducible en el hardware objetivo |

La fase 1 es la de mayor riesgo técnico y la que hoy bloquea el requisito, por eso va primero.

## 6. Riesgos

| Riesgo | Mitigación |
|---|---|
| Permisos sobre `/dev/uinput` | Regla udev y grupo dedicado; documentarlo en la instalación |
| Compositor sin soporte táctil en modo headless | Verificar con `libinput list-devices` y `libinput debug-events` en la fase 1 |
| Latencia con codificación por software | Exigir codificador hardware en la plataforma objetivo |
| Variación de versiones de Weston/GStreamer | Fijar versiones en el contenedor o la imagen |
| NAT / redes corporativas con WebRTC | STUN/TURN opcional y puertos UDP documentados |
| Varios clientes controlando a la vez | Política explícita de arbitraje en el servicio |

## 7. Preguntas abiertas

1. ¿Plataforma embebida objetivo? (x86 industrial, Jetson, RK3588, i.MX…)
2. ¿Las apps son solo Java/X11 o también Wayland nativo?
3. ¿Cuántos clientes simultáneos y cuántos pueden controlar a la vez?
4. ¿Latencia objetivo y resolución/FPS requeridos?
5. ¿Red local controlada o también acceso por internet/VPN?
6. ¿Se necesita audio, portapapeles o varios monitores? (hoy no están implementados)
7. ¿Qué política de autenticación exige el entorno?

## 8. Criterios de aceptación sugeridos

- Dos o más dedos simultáneos llegan a la app y los gestos (pellizco, desplazamiento) funcionan.
- La aplicación se renderiza solo en el host; el cliente solo necesita un navegador.
- Latencia extremo a extremo por debajo del objetivo acordado en red local.
- Reinicio automático de cada componente tras un fallo, sin intervención.
- Un único puerto expuesto, con HTTPS y autenticación.

## 9. Implementación: decisiones finales y desviaciones

| Propuesta | Implementado | Motivo |
|---|---|---|
| Weston en modo kiosko | **cage** (wlroots) con `WLR_BACKENDS=headless,libinput` | Los backends headless y PipeWire de Weston no leen dispositivos de entrada, así que la entrada por `uinput` no llegaría. cage renderiza con la GPU sin pantalla y recibe los dispositivos por libinput |
| Captura por PipeWire | `wlr-screencopy` dentro del propio servicio | Sin PipeWire ni portales: un proceso menos y ninguna dependencia de sesión D-Bus |
| Lenguaje | Rust ([service/](../service/)), toolchain fijado | Binario único con el cliente web embebido |
| Señalización | El servidor ofrece (vídeo sendonly + DataChannel `input`), sin trickle, `POST /api/session` | Una ida y vuelta, robusto con `webrtcbin` |
| Seguridad: roles y arbitraje | **Fuera de este proyecto.** Se ofrecen JWT `control`/`view`, caducidad, renovación y API de administración | La política la implementa la app que incrusta el visor ([integracion-iframe.md](integracion-iframe.md)) |
| Contenedor / Yocto / Buildroot | **Buildroot** br2-external para x86_64 industrial ([buildroot/](../buildroot/)) | Elección del proyecto |
| Distribuciones | Debian 13+, Ubuntu 26.04+, Tumbleweed, Leap 16+, Arch | Ubuntu 24.04 trae cage 0.1.5, demasiado antiguo |

Hallazgo de la fase 0: con `LIBSEAT_BACKEND=noop`, cage abre **todos** los dispositivos de `seat0` que su usuario
puede leer, incluidos el teclado y el ratón reales. Por eso cage y el servicio se ejecutan como el usuario
`desktop-viewer`, que no pertenece al grupo `input`, y una regla udev le da acceso solo a los dispositivos virtuales.

Resultados medidos en desarrollo (Arch, AMD + NVIDIA, LAN local, cliente Chromium):

- dos o más dedos simultáneos llegan como contactos reales y el pellizco funciona en una app Wayland;
- vídeo de 1920x1080 a 60 fps con `nvh264enc`;
- RTT de la entrada por el DataChannel: 1 ms en la misma máquina.
