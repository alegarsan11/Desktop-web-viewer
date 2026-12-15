# Cómo funciona Desktop-web-viewer

Este documento explica qué hace el proyecto, qué piezas usa ahora y cómo encajan. Para instalar y operar, ver
[despliegue.md](despliegue.md). Para incrustarlo en otra aplicación, ver [integracion-iframe.md](integracion-iframe.md).

## La idea

Una aplicación (web, Java, nativa…) **se ejecuta en un PC con GPU**. Cualquier dispositivo con navegador
(tablet, móvil, PC) **la ve y la controla a distancia**, con **multitouch real**. El dispositivo remoto no ejecuta
nada de la aplicación: solo recibe vídeo y envía toques, ratón y teclado.

```
                      PC con GPU (host)                                         Navegador remoto
 ┌─────────────────────────────────────────────────────────────────┐
 │  Aplicación (web en cog/Chromium, Java, nativa…)                │
 │        │ dibuja                        ▲ recibe toques/ratón    │
 │        ▼                               │                        │
 │  cage headless (compositor Wayland, GPU, sin pantalla física)   │
 │        │ wlr-screencopy                ▲ libinput               │
 │        ▼                               │                        │
 │  desktop-viewer (servicio Rust)        │                        │
 │   captura → H.264 (GPU) → WebRTC ──────┼──── vídeo ────────────►│  <video>
 │   DataChannel "input" ─► uinput ───────┘ ◄─── toques/ratón ─────│  viewer.js
 │   HTTPS: página web + señalización + API                        │
 └─────────────────────────────────────────────────────────────────┘
```

## Qué se usa ahora

| Pieza | Qué usa | Para qué |
|---|---|---|
| Compositor | **cage** (wlroots) en modo *headless* | Muestra la aplicación a pantalla completa en una pantalla virtual, renderizando con la GPU |
| Captura | Protocolo **wlr-screencopy** | El servicio copia cada fotograma de cage directamente, sin PipeWire |
| Codificación | **GStreamer**, H.264 | Por GPU si la hay (VA-API Intel/AMD, NVENC NVIDIA, V4L2) y si no por CPU (x264, openh264) |
| Transporte | **WebRTC** (`webrtcbin`, libnice) | Vídeo de baja latencia al navegador y un canal de datos para la entrada |
| Entrada | **uinput** (dispositivos virtuales del kernel) | Pantalla táctil multitouch (10 dedos), ratón y teclado que cage ve como hardware real |
| Servicio | **Rust**: un solo binario `desktop-viewer` | Captura, codificación, WebRTC, entrada, HTTPS, autenticación y API |
| Cliente | `web/index.html`, `viewer.js`, `viewer.css` | Página que muestra el vídeo y envía la entrada; va embebida en el binario |
| Webs como aplicación | **cog** (WPE WebKit), o Chromium/Firefox en modo quiosco | Muestra una URL sin barra ni pestañas, como si fuera una aplicación |
| Arranque y supervisión | **systemd** | Arranca todo en orden, lo reinicia si falla y vigila que el vídeo avance (watchdog) |
| Imagen embebida | **Buildroot** (br2-external) | Sistema mínimo para un PC industrial x86_64 que arranca directamente el visor |

Ya **no** se usan Weston, PipeWire, MediaMTX, RTSP, Python ni XTEST. Esa pila antigua solo permitía un dedo y
necesitaba muchos procesos coordinados con esperas fijas. Su último estado está en la etiqueta de git `v1.1.0`.

## Recorrido de un fotograma (vídeo)

1. La aplicación dibuja en cage. cage no tiene monitor: su salida es una pantalla virtual (por defecto 1920x1080)
   que el servicio ajusta a la resolución configurada.
2. El servicio pide a cage cada fotograma con **wlr-screencopy** y lo recibe en memoria compartida.
3. Cada fotograma nuevo pasa al codificador en cuanto llega, hasta `video.fps` por segundo. Si la pantalla no cambia,
   se repite el último unas pocas veces por segundo: la imagen termina de ganar nitidez y un cliente que entra la recibe
   al momento. Sin nadie mirando no se codifica nada y la captura baja a un fotograma por segundo.
4. **GStreamer** convierte el color y codifica en **H.264**. El codificador se elige solo (`video.encoder = "auto"`):
   prueba en orden `vah264enc`, `nvh264enc`, `nvcudah264enc`, `v4l2h264enc`, `x264enc` y `openh264enc`, y usa el
   primero que funciona de verdad en esa máquina. Se usa el perfil *constrained-baseline*, que entienden todos los
   navegadores.
5. Se codifica **una sola vez** para todos los clientes: la señal se reparte (`tee`) a un `webrtcbin` por cliente.
   En cuanto un cliente termina de conectar, se pide un fotograma clave para que empiece a ver al instante.
6. **WebRTC** envía el vídeo por UDP (puertos 50000–50010 por defecto) y el navegador lo muestra en un `<video>`.
   Si se pierde un paquete, el navegador lo pide de nuevo y el servicio lo reenvía: una wifi con pérdidas no congela
   la imagen.

## Recorrido de un toque (entrada)

1. En el navegador, `viewer.js` escucha los *Pointer Events*. Cada dedo tiene su identificador y sus coordenadas se
   normalizan (0 a 1) respecto al rectángulo real del vídeo, descontando las bandas negras.
2. Los eventos viajan en JSON por el **DataChannel "input"** de WebRTC. Por ejemplo, `{"t":"td","id":1,"x":0.5,"y":0.5}`
   significa "dedo 1 abajo en el centro". Hay mensajes para tocar, mover y levantar, para el ratón, la rueda y las
   teclas, y un `ping` para medir la latencia.
3. El servicio valida cada mensaje (tamaño, coordenadas, como mucho 10 dedos, límite de mensajes por segundo) y lo
   convierte en eventos del kernel sobre tres **dispositivos uinput**:
   - `desktop-viewer touchscreen`: pantalla táctil multitouch (protocolo MT tipo B, 10 *slots*);
   - `desktop-viewer pointer`: ratón con posición absoluta, botones y rueda de alta resolución;
   - `desktop-viewer keyboard`: teclado. Usa el código físico de la tecla (`KeyboardEvent.code`), así que no
     depende de la distribución de teclado.
4. cage lee esos dispositivos con **libinput** como si fueran hardware real y entrega los toques a la aplicación.
   Las apps Wayland (Chromium, Firefox, GTK, Qt) reciben todos los dedos. Las apps X11 que no soportan el tacto
   (por ejemplo, la mayoría de Java/Swing) solo reciben el primer dedo como ratón. Para ellas el visor traduce los
   gestos en el navegador: un dedo es el ratón y el pellizco, la rueda. Es automático: el servicio decide el **modo
   táctil** según la aplicación (`input.touch_mode = "auto"`). Si es Java (`.jar` o `java …`), usa ratón y rueda;
   con cualquier otra app o una web (`DV_URL`), toques reales. Se puede forzar con `touch_mode = "touch"` o `"mouse"`.
5. Si un cliente se desconecta o pierde el control, el servicio suelta todos sus dedos, botones y teclas.

### Cursor

El cursor solo aparece cuando se usa un ratón. El servicio crea el ratón virtual con el primer movimiento y lo retira
a los 3 s sin usarlo (`input.hide_cursor_after_secs`). Sin ratón, cage oculta el cursor, así que con solo tacto
nunca llega a verse. Mientras se crea el ratón, sus eventos se guardan unos 300 ms para no perder el primer clic.

## Conexión de un cliente (señalización)

Todo va por **un solo puerto HTTPS** (8443 por defecto):

1. El navegador abre `https://host:8443/`, y el servicio sirve la página del visor.
2. `viewer.js` pide una sesión: `POST /api/session` (con el token, si se usa autenticación).
3. El servicio prepara un `webrtcbin` y responde con su **oferta SDP**, que ya incluye las direcciones de red.
4. El navegador responde con `POST /api/session/{id}/answer`, y se establece la conexión WebRTC.
5. Si se corta, `viewer.js` reconecta solo, con esperas crecientes.

Otras rutas: `/api/health` (vivo), `/api/metrics` (fps, codificador, clientes, si el cursor está visible),
`/api/client-config`, la renovación del token y la API de administración (`/api/admin/sessions`).

## Seguridad

- **Aislamiento de la entrada:** cage, la aplicación y el servicio se ejecutan como el usuario `desktop-viewer`,
  que no pertenece al grupo `input`. Una regla udev le da acceso solo a `/dev/uinput` y a los dispositivos
  virtuales cuyo nombre empieza por `desktop-viewer`. Así cage no puede leer el teclado ni el ratón reales del PC.
- **HTTPS** con certificado propio, o uno autofirmado generado en la primera instalación.
- **Autenticación JWT** (HS256) opcional, con el claim `mode`: `control` (ver y controlar), `view` (solo ver) o
  `admin` (solo la API de administración). El servidor descarta la entrada de las sesiones que no son `control`, y las
  sesiones caducan con el token.
- **Incrustación:** la cabecera `Content-Security-Policy: frame-ancestors` limita qué webs pueden meter el visor en
  un iframe, y `postMessage` solo acepta esos mismos orígenes.
- **Quién controla:** el visor no decide quién controla ni lo muestra en su página. Esa política la implementa la aplicación que lo incrusta,
  con tokens y la API de administración ([integracion-iframe.md](integracion-iframe.md)).

## La aplicación que se muestra

Se define en `/etc/desktop-viewer/app.env` (en desarrollo, con los argumentos de `run.sh`):

| Variable | Qué hace |
|---|---|
| `DV_APP` | Orden a ejecutar dentro de cage. Un `.jar` se lanza con `java -jar` |
| `DV_URL` | En lugar de `DV_APP`: una web mostrada como aplicación (pantalla completa, sin barra ni pestañas, sesión persistente) |
| `DV_WEB_ENGINE` | Motor para `DV_URL`: `auto` (cog → Chromium → Firefox), `cog`, `chromium` o `firefox` |
| `DV_X11_ONLY=1` | Fuerza X11 (Xwayland) para los toolkits que si no usarían Wayland |

El lanzador `scripts/lib/dv-compositor` arranca cage con esa aplicación. Si hay `DV_URL`, llama a
`scripts/lib/dv-webapp`, que abre el motor web en modo aplicación: API táctil activa, gestos del navegador
desactivados y servicios en segundo plano apagados.

## Procesos y orden de arranque (systemd)

```
desktop-viewer.target
├── desktop-viewer-tls.service         (una vez) genera el certificado si no existe
├── desktop-viewer.service             servicio Rust: crea los dispositivos uinput, captura, WebRTC, HTTPS
└── desktop-viewer-compositor.service  cage + la aplicación (después del servicio)
```

- El servicio arranca **antes** que cage: así la aplicación ya ve la pantalla táctil al arrancar. Chromium, por
  ejemplo, solo activa la API táctil de las páginas si la había al arrancar.
- Si cage o la aplicación terminan, systemd los vuelve a arrancar. El servicio se reconecta solo y vuelve a aplicar
  la resolución.
- Mientras alguien mira, el servicio avisa a systemd (*watchdog*) solo si el codificador sigue sacando fotogramas.
  Si se para, systemd lo reinicia a los 15 s.
- Al parar, el servicio termina en 5 s como máximo.

## Estructura del repositorio

| Ruta | Contenido |
|---|---|
| `service/` | Servicio en Rust. `src/capture.rs` (captura), `pipeline.rs` (GStreamer/WebRTC), `input/` (protocolo, uinput, teclas), `server.rs` (HTTPS y API), `auth.rs` (JWT), `config.rs`, `output.rs` (resolución de cage) |
| `web/` | Cliente del visor (embebido en el binario) y `touch-test.html`, una página para probar el multitouch |
| `scripts/install.sh` | Instala paquetes, binario, usuario aislado, regla udev y, con `--systemd`, las unidades. Siempre termina con un diagnóstico |
| `scripts/run.sh` | Modo desarrollo: lanza servicio y cage en primer plano, aísla tu escritorio y verifica todo antes de arrancar |
| `scripts/test.sh` | Pruebas rápidas: `touch`, `josm`, `gears`, `web [URL]` |
| `scripts/build-image.sh` | Construye la imagen de Buildroot y la prueba en QEMU |
| `scripts/versions.env` | Versiones congeladas (Rust, rustup, Buildroot, la release) con sus sha256 |
| `scripts/lib/` | `common.sh` (distribuciones, paquetes, diagnóstico), `dv-compositor`, `dv-webapp`, `dv-tls` (certificado inicial) |
| `systemd/`, `udev/`, `config/` | Unidades, regla de acceso a la entrada, configuración de ejemplo y fichero Xorg que ignora los dispositivos virtuales |
| `buildroot/` | Árbol br2-external de la imagen x86_64 |
| `tests/test_install.sh` | Pruebas de los scripts |
| `.github/workflows/` | CI (scripts, Rust, licencias, paquetes por distribución) y publicación de releases |

## Distribuciones y versiones

- Soportadas: **Debian 13+, Ubuntu 26.04+, openSUSE Tumbleweed y Leap 16+, Arch**. `install.sh` y `run.sh`
  comprueban siempre la distribución, los paquetes y sus versiones, la GPU, `/dev/uinput`, los permisos, el puerto y
  la configuración. Cada fallo indica la orden que lo arregla en esa distribución.
- Lo que se descarga (rustup, Buildroot, el binario de la release) tiene versión y sha256 fijados en
  `scripts/versions.env`: si el sha256 no coincide, no se instala.

## Desarrollo en un PC con escritorio

Los dispositivos uinput son globales: el escritorio del propio PC también los vería, y el móvil movería tu ratón.
Para evitarlo:

- `install.sh` instala `/etc/X11/xorg.conf.d/90-desktop-viewer-ignore.conf`, que hace que X11 los ignore. Se
  aplica al **volver a iniciar sesión**.
- Mientras tanto, `run.sh` los desactiva en tu sesión con `xinput`. Si no puede, se para. En ese caso deja además el
  cursor siempre visible, porque cada ratón nuevo que se creara aparecería en tu escritorio.
- `run.sh` se niega a arrancar si ya hay otro `desktop-viewer` en marcha.
- En un escritorio **Wayland** no hay forma de impedirlo: usa una sesión X11, otra máquina o una máquina virtual.

## Decisiones de diseño

| Alternativa habitual | Qué se usa | Motivo |
|---|---|---|
| Weston en modo quiosco | **cage** (wlroots) con `WLR_BACKENDS=headless,libinput` | Los backends headless y PipeWire de Weston no leen dispositivos de entrada, así que la entrada por `uinput` no llegaría. cage renderiza con la GPU sin pantalla y recibe los dispositivos por libinput |
| Captura por PipeWire | `wlr-screencopy` dentro del propio servicio | Sin PipeWire ni portales: un proceso menos y ninguna dependencia de sesión D-Bus |
| XTEST para la entrada | **uinput** | XTEST solo inyecta un puntero y un teclado, sin multitouch, y solo llega a apps X11 |
| Varios procesos (RTSP, MediaMTX, WebSocket aparte) | **Un solo servicio** en Rust | Binario único con el cliente web embebido, un solo puerto y menos puntos de fallo |
| Señalización con trickle ICE | El servidor ofrece (vídeo sendonly + DataChannel `input`) y el navegador responde, `POST /api/session` | Una ida y vuelta, robusto con `webrtcbin` |
| Roles y arbitraje de quién controla | **Fuera de este proyecto.** Se ofrecen JWT `control`/`view`, caducidad, renovación y API de administración | La política la implementa la app que incrusta el visor ([integracion-iframe.md](integracion-iframe.md)) |
| Contenedor o Yocto | **Buildroot** br2-external para x86_64 industrial ([buildroot/](../buildroot/)) | Elección del proyecto |

Con `LIBSEAT_BACKEND=noop`, cage abre **todos** los dispositivos de `seat0` que su usuario puede leer, incluidos el
teclado y el ratón reales. Por eso cage y el servicio se ejecutan como el usuario `desktop-viewer`, que no pertenece al
grupo `input`, y una regla udev le da acceso solo a los dispositivos virtuales.

Medido en desarrollo (Arch, AMD + NVIDIA, LAN local, cliente Chromium): dos o más dedos llegan como contactos reales y
el pellizco funciona en una app Wayland; vídeo de 1920x1080 a 60 fps con `nvh264enc`; RTT de la entrada por el
DataChannel, 1 ms en la misma máquina.

## Limitaciones conocidas

- Las apps X11 sin soporte táctil (la mayoría de Java/Swing) solo reciben un dedo, como ratón. Para ellas está el
  modo táctil `mouse` (automático con Java), en el que el pellizco hace zoom con la rueda; girar no es posible.
- El teclado en pantalla de muchas tablets no envía el código físico de la tecla, así que hoy funciona bien un
  teclado físico.
- Sin audio, portapapeles ni varios monitores.
- Una sola instancia de la aplicación, compartida por todos los que se conectan: todos ven y comparten la misma
  sesión.
