# Dependencias: para qué se usa cada una y qué podría sobrar

Estado de la versión 1.1.0. Cada uso está buscado en el código y en los scripts. Los cambios propuestos **no se han
compilado ni probado**.

## Resumen: qué podría sobrar

No hay ninguna dependencia de Rust sin usar. Sí hay algunas prescindibles, y paquetes que se instalan sin hacer falta
en todos los casos.

### Se puede quitar sin perder nada

| Qué | Dónde | Por qué sobra |
|---|---|---|
| `libinput-tools` | [common.sh](../scripts/lib/common.sh), [install.sh](../scripts/install.sh) | Ningún script lo ejecuta ni lo instala. Solo se comprueba que el paquete existe (`--check-packages`) |
| Plugin `videorate` | [defconfig](../buildroot/configs/desktop_viewer_x86_64_defconfig) de Buildroot | No aparece en ningún pipeline: el ritmo de fotogramas lo marca `spawn_pacer` |
| Característica `full` de `tokio` | [Cargo.toml](../service/Cargo.toml) | Solo se usan `rt-multi-thread`, `macros`, `sync`, `time` y `signal`. Ahorra compilación; el binario apenas cambia |

### Se puede sustituir con poco código

| Qué | Alternativa | Qué se gana y qué se pierde |
|---|---|---|
| `rust-embed` + `mime_guess` | `include_bytes!` y un `match` con tres tipos MIME: solo se sirven `index.html`, `viewer.js` y `viewer.css` | 10 crates menos en `Cargo.lock`. Se pierde que, en compilaciones de depuración, los cambios de `web/` se vean sin recompilar |
| `getrandom` | `rustix::rand::getrandom`, activando `rand` en `rustix`, que ya es dependencia | Una dependencia directa menos. Solo se usa en una línea, para el id de sesión |
| `tracing-journald` | Escribir siempre en stderr: systemd ya lo envía al journal | Una dependencia menos. Se pierden los niveles de prioridad en el journal (`journalctl -p warning`) |

### Solo hace falta en algunos casos

| Qué | Cuándo sobra | Hoy |
|---|---|---|
| Plugins *ugly* de GStreamer | Si funciona un codificador por GPU: solo aportan `x264enc`. En openSUSE sobran siempre con los repositorios oficiales, que no incluyen x264 (según `common.sh`) | Se instalan siempre |
| `gst-plugin-va` (Arch) | Con GPU NVIDIA o sin GPU | Se instala siempre |
| Xwayland | Si la aplicación es Wayland nativa o una web en `cog` | Se instala siempre, y el diagnóstico falla si falta |
| `openssl` | Sin `--systemd`: solo genera el certificado autofirmado, y `dev.toml` usa HTTP | Se instala siempre |
| `rustfmt` y `clippy` | Fuera de la CI y del desarrollo | [rust-toolchain.toml](../service/rust-toolchain.toml) los pide también a quien solo compila para instalar |
| Compilador, cabeceras y Rust | Cuando haya una release con su sha256 en [versions.env](../scripts/versions.env) | Se instalan siempre, porque el sha256 está vacío |

### Parece que sobra, pero no

- **`acl`**: la regla udev llama a `setfacl` para dar acceso a `/dev/uinput`. Sin él no hay entrada táctil.
- **`videotestsrc`**: genera la imagen con la que se prueba cada codificador al arrancar.
- **Plugins *good* de GStreamer**: además de `rtph264pay`, contienen `rtpbin`, que `webrtcbin` usa por dentro.
- **`rustix` y `gstreamer-sdp`**: ya las traen `wayland-client` y `gstreamer-webrtc`. Quitarlas de `Cargo.toml` no
  ahorra nada.
- **`curl`**: además de descargar, `run.sh` lo usa para saber cuándo está listo el servicio.

## Crates de Rust

Son 27 dependencias directas. `Cargo.lock` contiene 213 crates externos, incluidos los de otras plataformas, como
Windows, que no se compilan en Linux. «Propios» son los que desaparecerían de `Cargo.lock` al quitar solo esa
dependencia.

### Vídeo y WebRTC

| Crate | Uso concreto | Propios | ¿Prescindible? |
|---|---|---|---|
| `gstreamer` | Construye y controla el pipeline, prueba los codificadores y gestiona errores ([pipeline.rs](../service/src/pipeline.rs)) | 0 | No |
| `gstreamer-app` | `AppSrc`: introduce los fotogramas capturados en el pipeline | 2 | No |
| `gstreamer-video` | Pide fotogramas clave cuando entra un cliente y describe filas con relleno (`VideoMeta`) | 2 | No |
| `gstreamer-webrtc` | Oferta y respuesta SDP, canal de datos, ICE y estado de la conexión | 2 | No |
| `gstreamer-sdp` | Interpreta la respuesta SDP del navegador | 0 | No |

### Captura y entrada

| Crate | Uso concreto | Propios | ¿Prescindible? |
|---|---|---|---|
| `wayland-client` | Conexión con cage ([capture.rs](../service/src/capture.rs), [output.rs](../service/src/output.rs)) | 0 | No |
| `wayland-protocols-wlr` | `wlr-screencopy` (captura) y `wlr-output-management` (resolución) | 2 | No |
| `rustix` | Memoria compartida con cage: `memfd_create`, `ftruncate`, `mmap` y `munmap` | 0 | No |
| `evdev` | Crea la pantalla táctil, el ratón y el teclado virtuales, y define los códigos de tecla ([input/](../service/src/input/)) | 8 | No |

### Servidor web y autenticación

| Crate | Uso concreto | Propios | ¿Prescindible? |
|---|---|---|---|
| `axum` | Rutas HTTP, JSON, límite de tamaño y cabeceras de seguridad ([server.rs](../service/src/server.rs)) | 12 | No. Se podrían recortar sus características por defecto: no se usan formularios ni parámetros de consulta |
| `axum-server` | Escucha HTTP y HTTPS con apagado ordenado. Trae `rustls` y `ring` | 23 | Solo si el HTTPS lo pusiera un proxy delante |
| `tokio` | Ejecución asíncrona, temporizadores, canales y señales | 0 | No, pero sobra `full` |
| `rust-embed` | Mete `web/` en el binario, sin `touch-test.html` | 8 | Sí, junto con `mime_guess` |
| `mime_guess` | Una línea: el `Content-Type` de los ficheros web | 0 | Sí. Por sí sola no ahorra nada: también la trae `rust-embed` |
| `getrandom` | Una línea: el id de sesión aleatorio de 16 bytes | 2 | Sí, con `rustix` |
| `hmac` | Firma y verificación de los JWT HS256 ([auth.rs](../service/src/auth.rs)) | 1 | Ver nota |
| `sha2` | El SHA-256 de esa firma | 0 | Ver nota |
| `base64` | Codifica y decodifica las partes del JWT | 1 | No, mientras haya JWT |

**Nota sobre `hmac` y `sha2`:** `ring`, que ya llega con el HTTPS, también calcula HMAC-SHA256 y podría sustituirlas.
El ahorro solo es apreciable si además se quita `rust-embed`, que también usa `sha2`: los dos cambios juntos eliminan
21 crates. Como es código de seguridad y funciona, no compensa tocarlo solo por eso.

### Configuración, errores y registro

| Crate | Uso concreto | Propios | ¿Prescindible? |
|---|---|---|---|
| `serde` | Convierte la configuración, los mensajes de entrada, los JWT y las respuestas de la API | 0 | No |
| `serde_json` | JSON de la API, de los JWT y del canal de entrada | 0 | No |
| `toml` | Lee `config.toml` ([config.rs](../service/src/config.rs)) | 0 | No |
| `clap` | Subcomandos (`run`, `check-config`, `probe-encoders`, `token`…), opciones y `DV_CONFIG` | 16 | Posible, pero habría que escribir a mano el análisis de argumentos |
| `anyhow` | Errores con contexto en casi todo el servicio | 1 | No compensa |
| `tracing` | Mensajes de registro | 0 | No |
| `tracing-subscriber` | Muestra esos mensajes y los filtra con `RUST_LOG` | 0 | No |
| `tracing-journald` | Los envía a journald con su prioridad cuando arranca systemd | 1 | Sí |
| `sd-notify` | Avisa a systemd de que está listo y mantiene el *watchdog* | 1 | No: la unidad usa `Type=notify` y `WatchdogSec` |

## Paquetes del sistema

### Los instala siempre `install.sh`

| Componente | Uso concreto | ¿Prescindible? |
|---|---|---|
| `cage` (≥ 0.2.0) | Compositor sin monitor donde se ejecuta la aplicación | No |
| Xwayland | Aplicaciones X11, entre ellas las de Java | Según la aplicación |
| GStreamer, herramientas | `gst-inspect-1.0`, solo para el diagnóstico de los scripts | El servicio no lo usa, pero `install.sh` y `run.sh` fallan sin él |
| GStreamer *base* | `appsrc`, `videoconvert`, `videotestsrc` | No |
| GStreamer *good* | `rtph264pay` y `rtpbin` | No |
| GStreamer *bad* | `webrtcbin`, `h264parse`, cifrado DTLS/SRTP, canal de datos SCTP y los codificadores `vah264enc` (salvo en Arch), `nvh264enc` y `openh264enc` | No |
| GStreamer *ugly* | Solo `x264enc`, la codificación por CPU | Si hay codificación por GPU |
| libnice | Conexión de red de WebRTC (ICE) | No |
| `gst-plugin-va` | Solo en Arch: `vah264enc`. En las demás va en *bad* | Sin GPU Intel o AMD |
| `acl` | `setfacl` en la [regla udev](../udev/70-desktop-viewer.rules) y `getfacl` en el diagnóstico | No |
| `curl` | Descargas, espera de arranque en `run.sh` y JOSM en `test.sh` | En producción, una vez instalado |
| `ca-certificates` | Verifica el HTTPS de las descargas y de las webs mostradas | No |
| `openssl` | Genera el certificado autofirmado | Sin `--systemd`, o con certificado propio |
| `iproute2` | `ss` comprueba si el puerto está libre; `ip` averigua la IP para mostrar la URL y para el certificado | El servicio no lo usa |

### Para compilar

| Componente | Uso concreto |
|---|---|
| Rust 1.100.0 (`rustup`) | Compila el servicio |
| Compilador de C | Enlaza el binario y compila `ring` |
| `pkgconf` | Localiza las bibliotecas de GStreamer |
| Cabeceras de GStreamer (core, *base*, *bad*) | Las necesitan los crates `gstreamer-*`. En Arch van en los paquetes normales |

### Opcionales

| Componente | Cuándo hace falta | ¿Lo instala `install.sh`? |
|---|---|---|
| `cog`, Chromium o Firefox | Para mostrar una web (`--web`, `DV_URL`). Basta con uno | Con `--web`: `cog`, o Chromium en Arch. En Ubuntu, no |
| Java (JRE) | Para aplicaciones `.jar` | No |
| `xinput` | Para usar `run.sh` desde un escritorio con `DISPLAY` definido: evita que los toques muevan el ratón local | No |
| Controlador VA de Intel | Para codificar con GPU Intel | No, solo lo sugiere |
| Controlador de NVIDIA | Para codificar con NVENC | No |
| `glxgears` | Solo para `test.sh gears` | No |
| `wget` | Solo si falta `curl` en `test.sh josm`, y para Buildroot | No |

### Del propio sistema

- **Módulo `uinput` del kernel:** crea los dispositivos virtuales. Imprescindible.
- **udev:** da permisos sobre esos dispositivos. Imprescindible.
- **systemd:** `systemd-sysusers` crea el usuario aislado en cualquier instalación. En producción también arranca y
  supervisa los procesos.
- **`sudo`:** para instalar, y para `run.sh` si el usuario está en el grupo `input`.

## Dependencias que faltan por declarar

- **`procps`** (`pgrep`, `ps`): `run.sh` lo usa para detectar otra instancia en marcha, pero ni se instala ni se
  comprueba. Si falta, esa protección se salta y el script continúa.
- **Controlador VA de AMD:** el diagnóstico solo sugiere el de Intel, que no sirve para AMD. En Debian el paquete es
  `mesa-va-drivers`.

## Imagen de Buildroot

Solo afecta a quien construye la imagen embebida con [build-image.sh](../scripts/build-image.sh). Lo que coincide con
las tablas anteriores no se repite.

| Componente | Uso concreto | ¿Prescindible? |
|---|---|---|
| WPE WebKit + `cog` | Muestra webs; por defecto, la página de prueba táctil | Si la aplicación no es una web. Es lo que más tarda en compilar: más de 1 h |
| `videorate` | Ninguno | **Sí** |
| Herramientas de GStreamer | Ninguno en la imagen: los scripts de diagnóstico no se copian. Útiles para depurar a mano | Sí |
| Mesa `virgl` | Aceleración 3D en máquinas virtuales. `--qemu` usa `virtio-gpu-pci`, que no la ofrece | Probablemente |
| Mesa `softpipe` | Renderizado por CPU, por ejemplo en QEMU | Si la imagen solo va a hardware Intel |
| Mesa `iris` + LLVM, firmware i915 y controlador VA de Intel | Renderizado y codificación en GPU Intel | No, en el hardware previsto |
| Plugin x264 | Codificación por CPU, necesaria en QEMU | Si la imagen solo va a hardware Intel |
| Firmware `RTL_8169` | Tarjetas de red Realtek | Si el equipo no lleva una |
| `seatd` | Aporta `libseat`, que necesita wlroots. El demonio no se usa (`LIBSEAT_BACKEND=noop`) | No |
| DejaVu | Tipografía para mostrar texto | No, salvo que se incluya otra |
| GRUB, `dosfstools`, `genimage`, `mtools` | Arranque y creación de la imagen de disco | No |

En el equipo que construye la imagen hacen falta además las herramientas que exige Buildroot (`make`, `gcc`, `perl`,
`python3`, `rsync`…). Python solo se usa ahí. Para `--qemu` se necesitan QEMU, KVM y el firmware UEFI (OVMF).

## Integración continua

| Herramienta | Uso |
|---|---|
| ShellCheck | Revisa los scripts |
| `rustfmt` y `clippy` | Formato y errores comunes en Rust |
| `cargo-deny` | Comprueba que las licencias sean compatibles con Apache-2.0 |
| `actions/checkout`, `softprops/action-gh-release` | Descargan el código y publican las releases |

## Cliente web

No tiene dependencias: es HTML, CSS y JavaScript sin bibliotecas, sin npm y sin recursos externos.
