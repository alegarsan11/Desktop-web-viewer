# Despliegue y operación

## Componentes

```
desktop-viewer.target
├── desktop-viewer-compositor.service   cage headless (wlroots) + la aplicación  (usuario desktop-viewer)
└── desktop-viewer.service              captura + H.264 + WebRTC + uinput + HTTPS (usuario desktop-viewer)
```

| Ruta | Contenido |
|---|---|
| `/usr/local/bin/desktop-viewer` | Servicio (binario único; el cliente web va embebido) |
| `/usr/local/lib/desktop-viewer/` | Lanzadores: `dv-compositor` (cage con la aplicación), `dv-webapp` (webs) y `dv-tls` (certificado inicial) |
| `/etc/desktop-viewer/config.toml` | Configuración del servicio ([ejemplo](../config/config.example.toml)) |
| `/etc/desktop-viewer/app.env` | Aplicación (`DV_APP`) y GPU ([ejemplo](../config/app.env.example)) |
| `/etc/desktop-viewer/tls/` | Certificado y clave HTTPS |
| `/etc/udev/rules.d/70-desktop-viewer.rules` | Acceso a `/dev/uinput` y a los dispositivos virtuales |
| `/var/lib/desktop-viewer` | `$HOME` del usuario `desktop-viewer` (estado de la aplicación) |
| `/run/desktop-viewer/wayland-0` | Socket del compositor |

## Instalación

```bash
scripts/install.sh --systemd          # paquetes, binario, usuario, udev, unidades y configuración
sudoedit /etc/desktop-viewer/app.env  # DV_APP=/opt/miapp/miapp.jar  o  DV_URL=https://panel.example.com/
sudo systemctl enable --now desktop-viewer.target
scripts/install.sh --check            # diagnóstico (también se ejecuta al final de cada instalación)
```

Distribuciones soportadas: Debian 13+, Ubuntu 26.04+, openSUSE Tumbleweed y Leap 16+, Arch.
Las versiones están congeladas en [scripts/versions.env](../scripts/versions.env).

### Webs como aplicación (`DV_URL`)

Con `DV_URL` en `app.env`, `dv-webapp` muestra la web a pantalla completa, sin barra de direcciones, pestañas ni
menús. La sesión (cookies, almacenamiento) se guarda en `/var/lib/desktop-viewer` y sobrevive a los reinicios.
Si la web se cuelga o el motor termina, systemd lo relanza.

| `DV_WEB_ENGINE` | Motor | Notas |
|---|---|---|
| `auto` (por defecto) | el primero que haya de los tres | |
| `cog` | WPE WebKit | Hecho para quioscos y embebido, sin servicios en segundo plano. Paquete `cog` en Debian y openSUSE; en Arch, AUR |
| `chromium` | Chromium `--app --kiosk` | Más compatible con webs exigentes. Se desactivan sincronización, actualizaciones, traducción e informes |
| `firefox` | Firefox `--kiosk` | Perfil propio con asistentes, telemetría y actualizaciones desactivados |

En todos los motores la API táctil de las páginas está siempre activa, y los gestos del navegador (zoom propio,
deslizar para volver atrás) están desactivados. Así los gestos llegan a la web.

`cog` hereda la caché HTTP y las cookies de anteriores ejecuciones. Para empezar de cero:
`sudo rm -rf /var/lib/desktop-viewer/.local/share/{cog,dv-chromium,dv-firefox}`.

## Red

| Puerto | Protocolo | Uso |
|---|---|---|
| 8443 (`server.bind`) | TCP | HTTPS: cliente web, señalización y API |
| 50000–50010 (`webrtc.udp_port_*`) | UDP | Vídeo y entrada (WebRTC/ICE) |

Ejemplo con firewalld: `firewall-cmd --add-port=8443/tcp --add-port=50000-50010/udp --permanent`.

Para redes con NAT entre cliente y host, configura `webrtc.stun_server` / `webrtc.turn_server`. No expongas el
visor a internet sin VPN o proxy inverso autenticado.

## Seguridad

- **Aislamiento de la entrada:** cage y la aplicación se ejecutan como `desktop-viewer`, que no está en el grupo
  `input`. Solo puede abrir los dispositivos virtuales (regla udev), nunca teclados ni ratones reales.
- **HTTPS:** `install.sh` genera un certificado autofirmado si no hay ninguno. En producción, sustituye
  `/etc/desktop-viewer/tls/{cert,key}.pem` por uno de tu organización (la clave: `root:desktop-viewer`, modo 640).
- **Autenticación:** `auth.mode = "jwt"` en producción ([integracion-iframe.md](integracion-iframe.md)).
  Con `none`, cualquiera que llegue al puerto controla la aplicación.
- **Endurecimiento systemd:** el servicio no tiene capacidades, ve el sistema de ficheros en solo lectura salvo
  `/run/desktop-viewer` y no puede ganar privilegios.

## Operación

```bash
systemctl status desktop-viewer.target
journalctl -fu desktop-viewer -u desktop-viewer-compositor
curl -sk https://localhost:8443/api/metrics      # fps de captura, codificador, fotogramas codificados, clientes
desktop-viewer probe-encoders                     # qué codificadores H.264 funcionan
```

- **Reinicio automático:** la aplicación o cage vuelven a arrancar si terminan (`Restart=always`). El servicio de
  streaming se reinicia si falla o si, con alguien mirando, el codificador deja de sacar fotogramas (watchdog de
  15 s). Tras reiniciarse cage, el servicio se reconecta solo y vuelve a aplicar la resolución.
- **Sin nadie mirando** no se codifica nada y la captura baja a 1 fps: es normal que `/api/metrics` lo muestre así.
- **Cursor:** solo aparece al usar un ratón y se oculta tras `input.hide_cursor_after_secs` (3 s por defecto) sin
  moverlo. Con solo tacto no llega a verse. El servicio crea el puntero virtual al primer evento de ratón y lo retira
  al quedar inactivo; sin puntero, cage oculta el cursor. Con `0`, el cursor está siempre visible.
  `/api/metrics` indica si está visible (`cursor_visible`).
- **Codificador:** `video.encoder = "auto"` prueba, en este orden, `vah264enc` (VA-API), `nvh264enc`, `v4l2h264enc`,
  `x264enc` y `openh264enc`. En un x86 industrial con Intel instala el driver VA (`intel-media-driver` /
  `intel-media-va-driver`).

## Problemas frecuentes

| Síntoma | Causa y solución |
|---|---|
| `install.sh --check`: FALTA … | Cada línea indica la orden que lo arregla |
| Pantalla negra | `journalctl -u desktop-viewer-compositor`: la aplicación no arrancó o terminó. Prueba con algo simple: `DV_URL=https://example.org` |
| Se ve pero no responde al tacto | Token `view`, `input.enabled = false` o sin permisos sobre `/dev/uinput` (`getfacl /dev/uinput`) |
| La app Java no hace zoom con dos dedos | Las apps X11 sin soporte táctil XI2 solo reciben el primer dedo como ratón. Con `DV_APP` = `.jar` o `java …` el visor ya traduce el pellizco a rueda; si la app se lanza de otra forma, pon `input.touch_mode = "mouse"` |
| No conecta desde otra red | Puertos UDP cerrados o NAT: abre el rango UDP o configura TURN |
| El escritorio local del host reacciona a los toques | Solo si el host tiene una sesión gráfica: X11 los ignora tras reiniciar la sesión (fichero `xorg.conf.d` que instala install.sh); Wayland no tiene esa opción |
