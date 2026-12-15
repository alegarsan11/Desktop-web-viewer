# Imagen embebida x86_64 (Buildroot br2-external)

Imagen mínima para un PC industrial x86_64 (UEFI, GPU Intel con VA-API). Arranca directamente
`desktop-viewer.target`: cage headless con la aplicación y el servicio de streaming.

## Construir

```bash
scripts/build-image.sh               # 1-2 h la primera vez; deja buildroot/output/images/disk.img
scripts/build-image.sh --qemu        # probar en QEMU (KVM + UEFI): https://localhost:8443/
sudo dd if=buildroot/output/images/disk.img of=/dev/sdX bs=4M conv=fsync status=progress
```

El script:

1. Comprueba las herramientas del host que necesita Buildroot.
2. Descarga Buildroot `BUILDROOT_VERSION` y verifica su sha256. Ambos valores están en
   [scripts/versions.env](../scripts/versions.env).
3. Instala el Rust fijado (`RUST_TOOLCHAIN`, mediante un rustup verificado) y descarga las dependencias exactas de
   `Cargo.lock`. La compilación dentro de Buildroot es `--offline`.
4. Aplica `desktop_viewer_x86_64_defconfig` y construye.

Variables: `DV_BR_OUTPUT` (salida), `DV_BR_CACHE` (descargas, reutilizables entre construcciones) y `JOBS`.

Para cambiar la configuración, ejecuta `scripts/build-image.sh --menuconfig`. Después, para conservarla, ejecuta
`make -C buildroot/output savedefconfig BR2_DEFCONFIG=$PWD/buildroot/configs/desktop_viewer_x86_64_defconfig`.

## Contenido

| Ruta | Qué es |
|---|---|
| `configs/desktop_viewer_x86_64_defconfig` | Basado en `pc_x86_64_efi`. Incluye glibc, systemd, Mesa (iris, virgl, softpipe), VA-API + intel-media-driver, wlroots, cage, Xwayland, GStreamer con webrtc y libnice, WPE WebKit + cog y GRUB EFI |
| `package/desktop-viewer/` | Paquete del servicio: binario, lanzadores (`dv-compositor`, `dv-webapp`, `dv-tls`), unidades systemd (habilitadas por preset), regla udev, usuario y módulo `uinput`. Licencia Apache-2.0 |
| `board/desktop-viewer/rootfs-overlay/` | `/etc/desktop-viewer/{config.toml,app.env}` y red por DHCP (systemd-networkd) |
| `board/desktop-viewer/post-build.sh` | Crea `/var/lib/desktop-viewer` |

## Notas

- **Rust:** Buildroot 2026.02 trae rustc 1.88, por debajo de la versión mínima que exigen las dependencias
  (gstreamer-rs 0.25). Por eso el paquete compila con el toolchain fijado del host (`DV_CARGO`), con
  `--target x86_64-unknown-linux-gnu` y el compilador y sysroot de Buildroot como enlazador. Como no hay compilación
  cruzada (x86_64 → x86_64), el resultado enlaza contra la glibc de la imagen.
- **La aplicación** se elige en `/etc/desktop-viewer/app.env`. Por defecto es la página de prueba multitouch,
  mostrada con `cog` (WPE WebKit) como aplicación web (`DV_URL`). Para tu web, cambia `DV_URL`. Para una app nativa,
  vacía `DV_URL` y define `DV_APP`. Para Java, añade `BR2_PACKAGE_OPENJDK=y` o copia un JRE en el overlay.
- **WPE WebKit** es, con diferencia, el paquete que más tarda en compilarse (más de 1 h). Si la imagen no va a mostrar
  webs, quita `BR2_PACKAGE_WPEWEBKIT` y `BR2_PACKAGE_COG` del defconfig.
- **Seguridad:** al primer arranque se genera un certificado autofirmado (`desktop-viewer-tls.service`). Antes de
  desplegar, cambia `auth.mode` a `jwt` y sustituye el certificado ([docs/despliegue.md](../docs/despliegue.md)).
- **QEMU** no tiene VA-API: allí el servicio usa `x264enc` u `openh264enc`.
