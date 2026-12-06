#!/usr/bin/env bash
# install.sh - instala dependencias y MediaMTX en Debian/Ubuntu, openSUSE y Arch.
#
# Uso:
#   ./install.sh                  instala paquetes (sudo) y MediaMTX en /usr/local/bin
#   ./install.sh --user           MediaMTX en ~/.local/bin (sigue necesitando sudo para los paquetes)
#   ./install.sh --check          solo diagnostica, no instala nada
#   ./install.sh --skip-mediamtx  no toca MediaMTX
#   ./install.sh --force          reinstala MediaMTX aunque ya exista
#
# Variables: MEDIAMTX_VERSION=latest|vX.Y.Z

set -euo pipefail

REPO="bluenviron/mediamtx"
MEDIAMTX_VERSION="${MEDIAMTX_VERSION:-latest}"
SUDO=()
PKGS=()
FAILS=0
WARNS=0
TMP=""

log()  { printf '\033[1;34m[*]\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33m[!]\033[0m %s\n' "$*" >&2; }
die()  { printf '\033[1;31m[x]\033[0m %s\n' "$*" >&2; exit 1; }

usage() { sed -n '2,12p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; }

# distro_family ID ID_LIKE -> debian | suse | arch | unknown
distro_family() {
  local id="${1:-}" like="${2:-}"
  case " $id $like " in
    *" arch "*)                                   echo arch ;;
    *" debian "*|*" ubuntu "*)                    echo debian ;;
    *" suse "*|*" opensuse"*|*" sles "*|*" sled "*) echo suse ;;
    *)                                            echo unknown ;;
  esac
}

# mediamtx_arch $(uname -m) -> sufijo del asset de la release
mediamtx_arch() {
  case "${1:-}" in
    x86_64|amd64)  echo amd64 ;;
    aarch64|arm64) echo arm64v8 ;;
    armv7l)        echo armv7 ;;
    armv6l)        echo armv6 ;;
    *)             return 1 ;;
  esac
}

set_packages() {
  case "$1" in
    debian)
      PKGS=(weston xwayland pipewire pipewire-bin wireplumber jq curl ca-certificates tar iproute2
            python3 python3-xlib python3-aiohttp mesa-utils
            gstreamer1.0-tools gstreamer1.0-plugins-base gstreamer1.0-plugins-good
            gstreamer1.0-plugins-bad gstreamer1.0-plugins-ugly gstreamer1.0-pipewire gstreamer1.0-rtsp)
      command -v java >/dev/null || PKGS+=(default-jre)
      ;;
    arch)
      PKGS=(weston xorg-xwayland pipewire wireplumber jq curl tar iproute2
            python python-xlib python-aiohttp mesa-utils
            gstreamer gst-plugins-base gst-plugins-good gst-plugins-bad gst-plugins-ugly gst-plugin-pipewire)
      command -v java >/dev/null || PKGS+=(jre-openjdk)
      ;;
    suse)
      PKGS=(weston xwayland pipewire pipewire-tools wireplumber jq curl tar iproute2
            python3 python3-python-xlib python3-aiohttp Mesa-demo-x
            gstreamer gstreamer-plugins-base gstreamer-plugins-good gstreamer-plugins-bad
            gstreamer-plugins-ugly gstreamer-plugin-pipewire)
      command -v java >/dev/null || PKGS+=(java-17-openjdk)
      ;;
  esac
}

install_packages() {
  local family="$1"; shift
  local -a cmd=()
  case "$family" in
    debian) "${SUDO[@]}" apt-get update; cmd=(apt-get install -y) ;;
    arch)   cmd=(pacman -S --needed --noconfirm) ;;
    suse)   cmd=(zypper --non-interactive install) ;;
  esac
  if "${SUDO[@]}" "${cmd[@]}" "$@"; then return 0; fi
  warn "La instalación en bloque falló; reintento paquete a paquete..."
  local p
  for p in "$@"; do
    "${SUDO[@]}" "${cmd[@]}" "$p" || warn "No se pudo instalar: $p"
  done
}

find_mediamtx() {
  if command -v mediamtx >/dev/null 2>&1; then command -v mediamtx
  elif [[ -x "$HOME/.local/bin/mediamtx" ]]; then echo "$HOME/.local/bin/mediamtx"
  else return 1; fi
}

install_mediamtx() {
  local user_mode="$1" force="$2" existing
  if existing="$(find_mediamtx)" && [[ "$force" != 1 ]]; then
    log "MediaMTX ya instalado: $existing"
    return 0
  fi
  local arch tag file base
  arch="$(mediamtx_arch "$(uname -m)")" || die "Arquitectura no soportada: $(uname -m)"
  tag="$MEDIAMTX_VERSION"
  if [[ "$tag" == latest ]]; then
    tag="$(curl -fsSL "https://api.github.com/repos/$REPO/releases/latest" | jq -r .tag_name)"
  fi
  [[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "Versión de MediaMTX no válida: '$tag'"
  file="mediamtx_${tag}_linux_${arch}.tar.gz"
  base="https://github.com/$REPO/releases/download/$tag"

  TMP="$(mktemp -d)"
  mkdir -p "$TMP/out"
  log "Descargando MediaMTX $tag ($arch)..."
  curl -fsSL -o "$TMP/$file" "$base/$file"
  curl -fsSL -o "$TMP/checksums.sha256" "$base/checksums.sha256" \
    || die "No se pudo descargar checksums.sha256; no instalo un binario sin verificar."
  (cd "$TMP" && grep -E "[ *]${file}\$" checksums.sha256 | sha256sum -c -) \
    || die "Checksum de $file incorrecto o ausente."
  tar -xzf "$TMP/$file" -C "$TMP/out" mediamtx

  if [[ "$user_mode" == 1 ]]; then
    mkdir -p "$HOME/.local/bin"
    install -m 0755 "$TMP/out/mediamtx" "$HOME/.local/bin/mediamtx"
    log "MediaMTX instalado en ~/.local/bin/mediamtx (weston/unido.sh lo encuentra aunque no esté en el PATH)"
  else
    "${SUDO[@]}" install -m 0755 "$TMP/out/mediamtx" /usr/local/bin/mediamtx
    log "MediaMTX instalado en /usr/local/bin/mediamtx"
  fi
}

ok()   { printf '  \033[1;32mOK\033[0m     %s\n' "$*"; }
bad()  { printf '  \033[1;31mFALTA\033[0m  %s\n' "$*"; FAILS=$((FAILS+1)); }
note() { printf '  \033[1;33mAVISO\033[0m  %s\n' "$*"; WARNS=$((WARNS+1)); }

doctor() {
  FAILS=0; WARNS=0
  log "Diagnóstico del entorno"
  local b m
  for b in weston gst-launch-1.0 gst-inspect-1.0 pw-dump jq python3 ip; do
    if command -v "$b" >/dev/null 2>&1; then ok "$b"; else bad "$b"; fi
  done
  if m="$(find_mediamtx)"; then ok "mediamtx ($m)"; else bad "mediamtx"; fi
  if command -v java >/dev/null 2>&1; then ok "java"; else note "java (solo necesario para apps Java)"; fi

  if command -v gst-inspect-1.0 >/dev/null 2>&1; then
    local e
    for e in pipewiresrc videoconvert videorate h264parse rtspclientsink; do
      if gst-inspect-1.0 "$e" >/dev/null 2>&1; then ok "gst: $e"; else bad "gst: $e"; fi
    done
    if gst-inspect-1.0 x264enc >/dev/null 2>&1; then ok "gst: x264enc"
    else note "gst: x264enc no disponible (openSUSE: está en Packman). Usa ENCODER=vah264enc o nvh264enc"; fi
  fi

  if python3 -c 'import Xlib, aiohttp' 2>/dev/null; then ok "python: Xlib, aiohttp"
  else note "python: faltan Xlib/aiohttp (sin ellos no hay control desde el navegador)"; fi

  if command -v weston >/dev/null 2>&1; then
    local major
    major="$(weston --version 2>/dev/null | grep -oE '[0-9]+' | head -n1 || true)"
    if [[ -n "$major" && "$major" -ge 12 ]]; then ok "weston $major (>= 12)"
    else bad "weston ${major:-?} < 12: sin backend PipeWire (Debian 12 trae la 11)"; fi
    if [[ -n "$(find /usr/lib /usr/lib64 -name 'pipewire-backend.so' -print -quit 2>/dev/null)" ]]; then
      ok "weston: backend pipewire"
    else
      note "no encuentro pipewire-backend.so; comprueba que tu Weston incluye el backend PipeWire"
    fi
  fi

  local node found=0
  for node in /dev/dri/renderD*; do
    [[ -e "$node" ]] || continue
    found=1
    if [[ -r "$node" && -w "$node" ]]; then ok "GPU $node accesible"
    else note "sin acceso a $node: añade tu usuario al grupo render/video (sudo usermod -aG render,video \$USER) y reinicia sesión"; fi
  done
  [[ "$found" == 1 ]] || note "no hay nodos /dev/dri/renderD* (¿sin GPU o sin drivers?)"

  if (( FAILS == 0 )); then log "Todo listo. Lanza:  weston/unido.sh glxgears"
  else warn "$FAILS requisito(s) sin cumplir (ver FALTA arriba)."; fi
  (( FAILS == 0 ))
}

main() {
  local check_only=0 user_mode=0 skip_mtx=0 force=0
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --check) check_only=1 ;;
      --user) user_mode=1 ;;
      --skip-mediamtx) skip_mtx=1 ;;
      --force) force=1 ;;
      -h|--help) usage; return 0 ;;
      *) usage; die "Opción desconocida: $1" ;;
    esac
    shift
  done

  [[ "$(uname -s)" == Linux ]] || die "Solo Linux."
  if [[ "$check_only" == 1 ]]; then doctor; return; fi

  [[ -r /etc/os-release ]] || die "No encuentro /etc/os-release"
  local family
  # shellcheck disable=SC1091
  family="$(distro_family "$(. /etc/os-release; echo "${ID:-}")" "$(. /etc/os-release; echo "${ID_LIKE:-}")")"
  if [[ "$family" == unknown ]]; then
    die "Distribución no soportada (Debian/Ubuntu, openSUSE/SLES, Arch)."
  fi
  log "Distribución detectada: familia $family"

  if [[ $EUID -ne 0 ]]; then
    command -v sudo >/dev/null 2>&1 || die "Necesitas sudo (o ejecuta como root)."
    SUDO=(sudo)
  fi

  trap '[[ -n "$TMP" ]] && rm -rf "$TMP"' EXIT
  set_packages "$family"
  log "Instalando paquetes..."
  install_packages "$family" "${PKGS[@]}"

  [[ "$skip_mtx" == 1 ]] || install_mediamtx "$user_mode" "$force"
  doctor || true
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then main "$@"; fi
