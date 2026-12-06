#!/usr/bin/env bash
# test.sh - lanzador rápido de pruebas sobre scripts/run.sh.
#
# Uso:
#   scripts/test.sh touch        # página de prueba multitouch (como aplicación web): dedos, pellizco, rotación
#   scripts/test.sh josm         # editor de mapas 2D en Java (descarga josm-tested.jar si falta)
#   scripts/test.sh worldwind    # globo 3D de la NASA (demo run-demo.bash)
#   scripts/test.sh gears        # glxgears (prueba mínima de GPU)
#   scripts/test.sh web [URL]    # una web como aplicación, sin barra ni pestañas (por defecto Google Maps)
#
# Opciones de run.sh antes del nombre de la prueba se pasan tal cual, p. ej.:
#   scripts/test.sh --bind 0.0.0.0:8090 touch
#   scripts/test.sh --engine firefox web https://www.openstreetmap.org
# Variables: WW_DIR=~/WorldWindJava-2.2.1

set -euo pipefail

HERE="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"   # scripts/
ROOT="$(dirname "$HERE")"
RUN="$HERE/run.sh"
log() { printf '\033[1;34m[*]\033[0m %s\n' "$*"; }
die() { printf '\033[1;31m[!]\033[0m %s\n' "$*" >&2; exit 1; }

# Ficheros de prueba en un sitio legible por el usuario aislado desktop-viewer (tu $HOME puede no serlo)
CACHE=/var/tmp/desktop-viewer-tests
mkdir -p "$CACHE"; chmod 755 "$CACHE"

OPTS=()
while [[ "${1:-}" == --* ]]; do
  OPTS+=("$1"); [[ "$1" == --shared-input ]] || { OPTS+=("${2:?}"); shift; }
  shift
done

case "${1:-}" in
  touch)
    install -m 644 "$ROOT/web/touch-test.html" "$CACHE/touch-test.html"
    exec "$RUN" "${OPTS[@]}" --web "file://$CACHE/touch-test.html"
    ;;

  josm)
    JAR="$CACHE/josm-tested.jar"
    if [[ ! -f "$JAR" ]]; then
      log "Descargando JOSM..."
      if command -v curl >/dev/null; then
        curl -L --fail -o "$JAR" https://josm.openstreetmap.de/josm-tested.jar
      elif command -v wget >/dev/null; then
        wget -O "$JAR" https://josm.openstreetmap.de/josm-tested.jar
      else
        die "Necesito curl o wget para descargar JOSM"
      fi
    fi
    log "Lanzando JOSM (en JOSM: menú Imagery → OpenStreetMap Carto)"
    exec "$RUN" "${OPTS[@]}" -- "$JAR"
    ;;

  worldwind)
    WW_DIR="${WW_DIR:-}"
    if [[ -z "$WW_DIR" ]]; then
      for d in "$HOME"/WorldWindJava* "$ROOT"/WorldWindJava*; do
        [[ -f "$d/run-demo.bash" ]] && { WW_DIR="$d"; break; }
      done
    fi
    [[ -n "$WW_DIR" && -f "$WW_DIR/run-demo.bash" ]] || \
      die "No encuentro WorldWind. Descarga y extrae la release desde https://github.com/NASAWorldWind/WorldWindJava/releases/latest y usa WW_DIR=/ruta"
    log "WorldWind en: $WW_DIR"
    # run-demo.bash usa rutas relativas: hay que ejecutarlo desde su carpeta
    cd "$WW_DIR"
    DV_X11_ONLY=1 exec "$RUN" "${OPTS[@]}" -- sh run-demo.bash
    ;;

  gears)
    command -v glxgears >/dev/null || die "Falta glxgears (paquete mesa-utils / mesa-demos)"
    exec "$RUN" "${OPTS[@]}" -- glxgears
    ;;

  web|maps)
    # Una web como aplicación (dv-webapp: cog → chromium → firefox; elegir con --engine)
    URL="${2:-https://www.google.com/maps}"
    [[ "$URL" == *google* ]] && log "Si sale el aviso de cookies de Google, acéptalo desde el visor (solo la primera vez: la sesión se guarda)."
    exec "$RUN" "${OPTS[@]}" --web "$URL"
    ;;

  *)
    echo "Uso: $0 [opciones de run.sh] {touch|josm|worldwind|gears|web [URL]}"
    echo "  web   -> Google Maps (o la URL que indiques) como aplicación; motor con --engine cog|chromium|firefox"
    exit 1
    ;;
esac