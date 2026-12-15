# Desktop-web-viewer

Una aplicación (Java/X11, Wayland, navegador…) se **ejecuta y renderiza en el host con GPU**. Cualquier dispositivo
la **ve y la controla desde un navegador**, con **multitouch real**. El cliente solo recibe vídeo y envía entrada.

```
App ─► cage headless (wlroots, GPU) ◄── uinput: pantalla táctil MT, puntero, teclado ◄──┐
            │ wlr-screencopy                                                              │
            ▼                                                                             │
      desktop-viewer (Rust, un proceso):  H.264 (VA-API/NVENC/x264) ─► WebRTC ──► Navegador
                                          DataChannel "input" ◄──────────────────────────┘
                                          HTTPS + señalización + cliente web (un puerto)
```

Cómo funciona todo, qué se usa y por qué: [docs/EXPLICACION.md](docs/EXPLICACION.md).

## Inicio rápido (desarrollo)

```bash
scripts/install.sh                 # paquetes, binario, usuario aislado, udev (pide sudo); verifica todo al final
scripts/run.sh --web https://www.openstreetmap.org   # cage + servicio en primer plano; abre http://127.0.0.1:8090/
scripts/test.sh touch              # página de prueba multitouch
scripts/test.sh josm               # app Java (el visor traduce solo los gestos a ratón y rueda)
scripts/run.sh --bind 0.0.0.0:8090 -- ./miapp.jar   # accesible desde una tablet de la LAN
```

`run.sh` y `install.sh` **siempre** comprueban el entorno (distribución, paquetes, versiones, GPU, `/dev/uinput`,
permisos, puerto, configuración) y dicen cómo arreglar lo que falte. Diagnóstico sin instalar: `scripts/install.sh --check`.

Con `--web URL` (o `DV_URL` en producción), la web se muestra a pantalla completa como si fuera una aplicación, con la
sesión guardada entre reinicios. El motor es `cog` (WPE WebKit, ligero, pensado para quioscos) si está instalado; si no,
Chromium o Firefox en modo quiosco. Se elige con `--engine`, y `scripts/install.sh --web` instala el motor.

El cursor solo se ve mientras se usa un ratón: se oculta a los 3 s sin moverlo, y con el tacto no aparece
(`input.hide_cursor_after_secs`). En tu PC de desarrollo con X11, esto se activa cuando tu sesión X11 ignora los
dispositivos virtuales (tras cerrar y abrir sesión después de `install.sh`); hasta entonces `run.sh` deja el cursor fijo.

Si tu usuario está en el grupo `input`, `run.sh` ejecuta cage y el servicio como el usuario aislado `desktop-viewer`.
Si no, cage leería también tu teclado y ratón reales.

## Producción

```bash
scripts/install.sh --systemd
sudoedit /etc/desktop-viewer/app.env        # DV_APP=...
sudoedit /etc/desktop-viewer/config.toml    # TLS, auth = jwt, orígenes permitidos
sudo systemctl enable --now desktop-viewer.target
```

Detalles: [docs/despliegue.md](docs/despliegue.md). Integración en otra aplicación por iframe, tokens y API de
administración: [docs/integracion-iframe.md](docs/integracion-iframe.md). Imagen embebida (Buildroot):
[buildroot/README.md](buildroot/README.md).

## Estructura

| Ruta | Contenido |
|---|---|
| [service/](service/) | Servicio en Rust: captura, WebRTC, entrada `uinput`, HTTPS, JWT |
| [web/](web/) | Cliente web (embebido en el binario) y `touch-test.html` |
| [scripts/](scripts/) | `install.sh`, `run.sh`, `test.sh`, `build-image.sh`, `versions.env` (versiones congeladas) |
| [systemd/](systemd/), [udev/](udev/), [config/](config/) | Unidades, reglas y configuración de ejemplo |
| [buildroot/](buildroot/) | Árbol br2-external para la imagen x86_64 |
| [tests/](tests/) | Pruebas de los scripts (`bash tests/test_install.sh`) |

## Pruebas

```bash
bash tests/test_install.sh
cd service && cargo test --locked                 # protocolo, multitouch, teclas, JWT, configuración y vídeo
cd service && cargo test --locked -- --ignored    # dispositivos uinput reales (no con un escritorio abierto)
```

La prueba de vídeo levanta el pipeline real: necesita los plugins de GStreamer que instala `scripts/install.sh`.

## Cliente web

| Parámetro | Efecto |
|---|---|
| `?debug=1` | Estadísticas: fps, kbit/s, RTT de la entrada |
| `?compat=0` / `?compat=1` | Fuerza el modo táctil: toques reales o ratón y rueda (por defecto lo decide el servidor según la app, `input.touch_mode`) |
| `?ui=0` | Sin barra de herramientas (para iframes) |
| `#token=…` | Token JWT cuando `auth.mode = "jwt"` |

## Limitaciones conocidas

- Las apps X11 sin soporte táctil XI2 (la mayoría de Java/AWT/Swing) solo reciben el primer dedo, como ratón.
  Si la app es Java, el visor traduce solo los gestos a ratón y rueda (`input.touch_mode`).
- El teclado en pantalla de las tablets envía teclas sin `code` en muchos navegadores. Hoy solo funciona bien un
  teclado físico.
- Sin audio, portapapeles ni varios monitores.

## Licencia

[Apache-2.0](LICENSE). Las dependencias de Rust usan licencias compatibles (lo comprueba `cargo deny` en la CI).
GStreamer y sus plugins se cargan dinámicamente y mantienen sus propias licencias (LGPL; x264, GPL).
Si distribuyes la imagen de Buildroot, acompáñala de lo que genera `make legal-info`.
