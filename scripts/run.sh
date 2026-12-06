#!/usr/bin/env bash
# run.sh - lanza en primer plano cage headless con una aplicación + el servicio de streaming (desarrollo/pruebas).
# En producción se usan las unidades systemd (scripts/install.sh --systemd).
#
# Uso:
#   scripts/run.sh [opciones] -- APLICACIÓN [ARGS...]
#   scripts/run.sh [opciones] --web URL                   (una web como aplicación: sin barra ni pestañas)
#   scripts/run.sh --web https://www.openstreetmap.org --engine chromium
#   scripts/run.sh -- weston-terminal
#   scripts/run.sh -- ./josm-tested.jar                    (un .jar se lanza con java -jar, siempre por X11)
#   scripts/run.sh --bind 0.0.0.0:8090 -- chromium --ozone-platform=wayland https://example.org
#
# Opciones:
#   --config F       configuración del servicio (por defecto config/dev.toml: HTTP en 127.0.0.1:8090)
#   --bind DIR:PTO   sobrescribe server.bind (0.0.0.0:PUERTO para probar desde otra máquina)
#   --shared-input   ejecuta como tu usuario aunque estés en el grupo 'input' (cage verá tu teclado y ratón)
#   --render DEV     GPU para renderizar (p. ej. /dev/dri/renderD129)
#   --web URL        muestra URL a pantalla completa como aplicación, con sesión persistente (también: -- URL)
#   --engine E       motor para --web: auto (cog → chromium → firefox), cog, chromium o firefox
# Variables: DV_X11_ONLY=1 fuerza X11 · RUST_LOG=debug más trazas · DV_BIN=binario a usar
#
# Siempre verifica el entorno antes de arrancar y se detiene si falta algo.

set -euo pipefail
# shellcheck source=lib/common.sh
source "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/lib/common.sh"

usage() { sed -n '2,23p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; }

CONFIG="$DV_ROOT/config/dev.toml"
BIND=""
SHARED=0
RENDER="${WLR_RENDER_DRM_DEVICE:-}"
DV_URL=""
DV_WEB_ENGINE="${DV_WEB_ENGINE:-auto}"
PIDS=()
AS=()
RUNDIR=""
LOGDIR="${XDG_STATE_HOME:-$HOME/.local/state}/desktop-viewer"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --config)       CONFIG="$(readlink -f "${2:?}")"; shift ;;
    --bind)         BIND="${2:?}"; shift ;;
    --shared-input) SHARED=1 ;;
    --render)       RENDER="${2:?}"; shift ;;
    --web)          DV_URL="${2:?--web necesita una URL}"; shift ;;
    --engine)       DV_WEB_ENGINE="${2:?--engine necesita auto, cog, chromium o firefox}"; shift ;;
    -h|--help)      usage; exit 0 ;;
    --)             shift; break ;;
    *)              break ;;
  esac
  shift
done
# Una URL sola tras -- equivale a --web
[[ -z "$DV_URL" && $# -eq 1 && "$1" =~ ^(https?|file):// ]] && { DV_URL="$1"; shift; }
case "$DV_WEB_ENGINE" in auto|cog|chromium|firefox) ;; *) die "--engine: auto, cog, chromium o firefox" ;; esac
if [[ -n "$DV_URL" ]]; then
  [[ $# -eq 0 ]] || die "Usa --web URL o una aplicación tras --, no ambas"
  [[ "$DV_URL" =~ ^(https?|file):// ]] || die "--web: la URL debe empezar por https://, http:// o file://"
  APP=(web: "$DV_URL" "[$DV_WEB_ENGINE]")
  DV_APP=""
else
  [[ $# -gt 0 ]] || { usage; die "Falta la aplicación (tras --) o --web URL"; }
  APP=("$@")
  DV_APP="$(printf '%q ' "${APP[@]}")"
  [[ "${APP[0]}" == *.jar ]] && APP[0]="$(readlink -f "${APP[0]}")" && DV_APP="$(printf '%q ' "${APP[@]}")"
fi

# Puerto (para comprobar que está libre y mostrar la URL)
bind_addr="${BIND:-$(sed -n 's/^bind *= *"\(.*\)"/\1/p' "$CONFIG" | head -n1)}"
bind_addr="${bind_addr:-0.0.0.0:8443}"
PORT="${bind_addr##*:}"
scheme=https; grep -qE '^tls *= *false' "$CONFIG" && scheme=http

# ¿Con qué usuario? Si el tuyo está en 'input', cage leería tu teclado/ratón reales: se usa el usuario aislado.
RUN_USER="$(id -un)"
if [[ "$SHARED" == 0 ]] && in_group "$RUN_USER" input; then
  RUN_USER="$DV_USER"
fi

BIN="$(dv_bin)" || die "No encuentro el binario desktop-viewer: scripts/install.sh (o cargo build en service/)"
export DV_BIN="$BIN"
DV_RUN_USER="$RUN_USER" DV_CONFIG="$CONFIG" DV_APP="$DV_APP" DV_URL="$DV_URL" DV_WEB_ENGINE="$DV_WEB_ENGINE" DV_PORT="$PORT" doctor run \
  || die "Corrige lo anterior y vuelve a lanzar (scripts/install.sh lo instala todo)."

cleanup() {
  local i
  for ((i=${#PIDS[@]}-1; i>=0; i--)); do kill "${PIDS[i]}" 2>/dev/null || true; done
  wait 2>/dev/null || true
  if [[ -n "$RUNDIR" ]]; then "${AS[@]}" rm -rf "$RUNDIR" 2>/dev/null || sudo rm -rf "$RUNDIR" 2>/dev/null || true; fi
  log "Parado. Log del compositor y la app: $LOGDIR/compositor.log"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

mkdir -p "$LOGDIR"
if [[ "$RUN_USER" == "$DV_USER" ]]; then
  log "Tu usuario está en el grupo 'input': cage y el servicio se ejecutan como '$DV_USER' (pide sudo)"
  sudo -v
  AS=(sudo -u "$DV_USER" --)
  # Directorio corto (los sockets Unix admiten 108 bytes) y legible solo por desktop-viewer
  RUNDIR="/run/desktop-viewer-dev-$$"
  sudo install -d -o "$DV_USER" -g "$DV_USER" -m 0750 "$RUNDIR"
  # Binario, lanzador y configuración se copian: tu $HOME puede no ser accesible para desktop-viewer
  sudo install -o "$DV_USER" -m 0755 "$BIN" "$RUNDIR/desktop-viewer"
  sudo install -o "$DV_USER" -m 0755 "$DV_ROOT/scripts/lib/dv-compositor" "$RUNDIR/dv-compositor"
  sudo install -o "$DV_USER" -m 0755 "$DV_ROOT/scripts/lib/dv-webapp" "$RUNDIR/dv-webapp"
  sudo install -o "$DV_USER" -m 0640 "$CONFIG" "$RUNDIR/config.toml"
  for a in "${APP[@]}" "${DV_URL#file://}"; do   # también la página de una URL file://
    if [[ -e "$a" ]] && ! sudo -u "$DV_USER" test -r "$a"; then
      die "'$a' no es legible para $DV_USER: cópialo a /opt o /tmp, o usa --shared-input"
    fi
  done
  RUN_HOME=/var/lib/desktop-viewer
else
  RUNDIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/dv-$$"
  install -d -m 0700 "$RUNDIR"
  install -m 0755 "$BIN" "$RUNDIR/desktop-viewer"
  install -m 0755 "$DV_ROOT/scripts/lib/dv-compositor" "$RUNDIR/dv-compositor"
  install -m 0755 "$DV_ROOT/scripts/lib/dv-webapp" "$RUNDIR/dv-webapp"
  install -m 0640 "$CONFIG" "$RUNDIR/config.toml"
  RUN_HOME="$HOME"
  [[ "$SHARED" == 1 ]] && warn "--shared-input: la aplicación remota también recibirá tu teclado y ratón reales"
fi

# ---------- Una sola instancia ----------
if others="$(pgrep -x desktop-viewer)"; then
  die "Ya hay otro desktop-viewer en marcha (PID $(echo $others)): sus dispositivos virtuales se confundirían con los nuevos. Páralo antes (o: sudo systemctl stop desktop-viewer.target)."
fi

# ---------- Cursor ----------
# El servicio oculta el cursor retirando el puntero virtual cuando no se usa el ratón, y lo vuelve a crear al usarlo.
# Un X11 de escritorio que aún no ignore los dispositivos virtuales (xorg.conf.d se aplica al arrancar X) vería
# cada puntero nuevo como un ratón más: en ese caso el puntero se deja fijo (cursor siempre visible).
X11_IGNORE_CONF=/etc/X11/xorg.conf.d/90-desktop-viewer-ignore.conf
x11_ignores_virtual() {
  local pid start
  [[ -f "$X11_IGNORE_CONF" ]] || return 1
  pid="$(pgrep -o -x Xorg || pgrep -o -x X)" || return 1
  start=$(( $(date +%s) - $(ps -o etimes= -p "$pid") ))
  (( start > $(stat -c %Y "$X11_IGNORE_CONF") ))
}
HIDE_ARGS=()
X11_IGNORES=0
if [[ "$SHARED" -eq 0 && -n "${DISPLAY:-}" ]]; then
  if x11_ignores_virtual; then
    X11_IGNORES=1
  else
    HIDE_ARGS=(--hide-cursor-after 0)
    warn "Cursor siempre visible: tu sesión X11 arrancó antes que $X11_IGNORE_CONF. Cierra y abre sesión para que se oculte solo."
  fi
fi

# ---------- Servicio (primero: crea los dispositivos uinput; la captura espera a cage sola) ----------
log "Arrancando el servicio ($BIN)"
"${AS[@]}" env -i PATH="$PATH" HOME="$RUN_HOME" XDG_RUNTIME_DIR="$RUNDIR" WAYLAND_DISPLAY=wayland-0 \
  RUST_LOG="${RUST_LOG:-info}" "$RUNDIR/desktop-viewer" --config "$RUNDIR/config.toml" run ${BIND:+--bind "$BIND"} "${HIDE_ARGS[@]}" &
PIDS+=($!)
for _ in $(seq 1 75); do
  curl -fsk -o /dev/null "$scheme://127.0.0.1:$PORT/api/health" && break
  kill -0 "${PIDS[0]}" 2>/dev/null || die "el servicio terminó al arrancar"
  sleep 0.2
done

# ---------- Aislar la entrada virtual de tu escritorio X11 ----------
# Los dispositivos uinput son globales: el X11 de tu escritorio también los ve y movería tu ratón.
# Se desactivan por id (los nombres se repiten si hay restos de otra ejecución) y se comprueba: si alguno
# queda activo, se para todo (fallo cerrado).
x11_isolate() {
  local ids=() id left=()
  if [[ "$X11_IGNORES" == 1 ]]; then
    # xorg.conf.d activo: X no debe ver ninguno (los punteros que se creen después tampoco)
    sleep 1
    mapfile -t ids < <(xinput list 2>/dev/null | grep -oP 'desktop-viewer (touchscreen|pointer|keyboard)\s+id=\K[0-9]+')
    [[ ${#ids[@]} -eq 0 ]] || die "Tu X11 ve los dispositivos virtuales aunque $X11_IGNORE_CONF debería ignorarlos: paro para no mover tu ratón"
    ok "tu escritorio X11 ignora la entrada virtual (xorg.conf.d)"
    return 0
  fi
  for _ in $(seq 1 25); do
    mapfile -t ids < <(xinput list 2>/dev/null | grep -oP 'desktop-viewer (touchscreen|pointer|keyboard)\s+id=\K[0-9]+')
    [[ ${#ids[@]} -ge 3 ]] && break
    sleep 0.2
  done
  [[ ${#ids[@]} -gt 0 ]] || { warn "X11 no ve los dispositivos virtuales (ya ignorados por xorg.conf.d)"; return 0; }
  for id in "${ids[@]}"; do xinput disable "$id" 2>/dev/null || true; done
  for id in "${ids[@]}"; do
    [[ "$(xinput list-props "$id" 2>/dev/null | awk -F'\t' '/Device Enabled/{print $3}')" == 0 ]] || left+=("$id")
  done
  [[ ${#left[@]} -eq 0 ]] || die "No pude desactivar en tu escritorio X11 los dispositivos virtuales (ids ${left[*]}): paro para no mover tu ratón"
  ok "entrada virtual desactivada en tu escritorio X11 (${#ids[@]} dispositivos)"
}
if [[ "$SHARED" -eq 0 && -n "${DISPLAY:-}" ]]; then
  command -v xinput >/dev/null 2>&1 || { fam="$(distro_family "$(os_release ID)" "$(os_release ID_LIKE)")"
    die "Falta xinput para aislar la entrada de tu escritorio X11  →  $(install_hint "$fam" "$(pkg "$fam" xinput)")"; }
  x11_isolate
elif [[ "$SHARED" -eq 0 && "${XDG_SESSION_TYPE:-}" == wayland ]]; then
  warn "Tu escritorio es Wayland: no se puede impedir que reciba la entrada virtual. Usa una sesión X11, otra máquina o una VM."
fi

# ---------- Compositor + aplicación ----------
# Después del servicio: la app arranca viendo ya la pantalla táctil virtual (Chromium, por ejemplo,
# solo activa la API táctil de las páginas si la había al arrancar).
log "Arrancando cage con: ${APP[*]}"
"${AS[@]}" env -i PATH="$PATH" HOME="$RUN_HOME" XDG_RUNTIME_DIR="$RUNDIR" LANG="${LANG:-C.UTF-8}" \
  DV_APP="$DV_APP" DV_URL="$DV_URL" DV_WEB_ENGINE="$DV_WEB_ENGINE" DV_X11_ONLY="${DV_X11_ONLY:-${X11_ONLY:-0}}" WLR_RENDER_DRM_DEVICE="$RENDER" \
  "$RUNDIR/dv-compositor" >"$LOGDIR/compositor.log" 2>&1 &
PIDS+=($!)
for _ in $(seq 1 75); do
  "${AS[@]}" test -S "$RUNDIR/wayland-0" && break
  kill -0 "${PIDS[1]}" 2>/dev/null || { tail -n 20 "$LOGDIR/compositor.log" >&2; die "cage terminó al arrancar"; }
  sleep 0.2
done
"${AS[@]}" test -S "$RUNDIR/wayland-0" || { tail -n 20 "$LOGDIR/compositor.log" >&2; die "cage no creó su socket"; }

host_ip="$(ip -4 route get 1.1.1.1 2>/dev/null | awk '{for(i=1;i<=NF;i++) if($i=="src") print $(i+1)}' || true)"
log "Visor:    $scheme://127.0.0.1:$PORT/   ·   depuración: ?debug=1"
[[ "$bind_addr" == 0.0.0.0:* && -n "$host_ip" ]] && log "En la LAN: $scheme://$host_ip:$PORT/"
log "Ctrl+C para parar."
wait -n "${PIDS[@]}" || true
warn "Un proceso terminó; parando el resto."
