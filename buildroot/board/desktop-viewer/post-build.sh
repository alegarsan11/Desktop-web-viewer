#!/bin/sh
# post-build: ajustes de la imagen de desktop-viewer (se ejecuta después del de board/pc).
set -e
TARGET_DIR="$1"
# El estado de la aplicación (HOME de desktop-viewer) debe existir con su dueño; systemd-tmpfiles lo asegura al arrancar
mkdir -p "$TARGET_DIR/usr/lib/tmpfiles.d"
echo 'd /var/lib/desktop-viewer 0750 desktop-viewer desktop-viewer -' > "$TARGET_DIR/usr/lib/tmpfiles.d/desktop-viewer.conf"
