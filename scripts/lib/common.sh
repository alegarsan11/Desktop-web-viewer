#!/usr/bin/env bash
# common.sh — funciones compartidas por install.sh, run.sh y las pruebas.
# Se carga con `source`; solo define funciones y variables (sin efectos secundarios).
# shellcheck disable=SC2034  # variables usadas por los scripts que cargan este fichero

DV_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
DV_VERSIONS="$DV_ROOT/scripts/versions.env"
# shellcheck source=../versions.env
source "$DV_VERSIONS"

DV_USER=desktop-viewer
DV_ETC=/etc/desktop-viewer
DV_UDEV_RULE=/etc/udev/rules.d/70-desktop-viewer.rules

log()  { printf '\033[1;34m[*]\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33m[!]\033[0m %s\n' "$*" >&2; }
die()  { printf '\033[1;31m[x]\033[0m %s\n' "$*" >&2; exit 1; }

# ---------- Distribución ----------

# distro_family ID ID_LIKE -> debian | suse | arch | unknown
distro_family() {
  local id="${1:-}" like="${2:-}"
  case " $id $like " in
    *" arch "*)                                     echo arch ;;
    *" debian "*|*" ubuntu "*)                      echo debian ;;
    *" suse "*|*" opensuse"*|*" sles "*|*" sled "*) echo suse ;;
    *)                                              echo unknown ;;
  esac
}

# os_release KEY [fichero] -> valor de /etc/os-release
os_release() {
  local key="$1" file="${2:-/etc/os-release}"
  [[ -r "$file" ]] || return 0
  # shellcheck disable=SC1090
  ( set +u; . "$file"; eval "printf '%s' \"\${$key:-}\"" )
}

# version_ge A B -> éxito si A >= B (orden de versiones de sort -V)
version_ge() {
  [[ "$(printf '%s\n%s\n' "$2" "$1" | sort -V | head -n1)" == "$2" ]]
}

# distro_supported ID VERSION_ID -> éxito si está soportada; si no, imprime el motivo
distro_supported() {
  local id="$1" ver="${2:-}"
  case "$id" in
    arch|archarm|endeavouros|manjaro) return 0 ;;
    opensuse-tumbleweed|opensuse-slowroll) return 0 ;;
    debian)
      # testing/sid no tienen VERSION_ID: se aceptan
      [[ -z "$ver" ]] || version_ge "$ver" "$DEBIAN_MIN" || { echo "Debian $ver < $DEBIAN_MIN (cage/GStreamer demasiado antiguos)"; return 1; } ;;
    ubuntu)
      version_ge "$ver" "$UBUNTU_MIN" || { echo "Ubuntu $ver < $UBUNTU_MIN (trae cage < $CAGE_MIN)"; return 1; } ;;
    opensuse-leap|sles|sled)
      version_ge "$ver" "$LEAP_MIN" || { echo "$id $ver < $LEAP_MIN"; return 1; } ;;
    *)
      local fam; fam="$(distro_family "$id" "$(os_release ID_LIKE)")"
      [[ "$fam" != unknown ]] || { echo "distribución '$id' no soportada (Debian/Ubuntu, openSUSE o Arch)"; return 1; } ;;
  esac
  return 0
}

# ---------- Paquetes ----------
# pkg FAMILIA COMPONENTE -> nombre del paquete en esa distribución
pkg() {
  local fam="$1" c="$2"
  case "$fam:$c" in
    debian:cage|arch:cage|suse:cage)                 echo cage ;;
    debian:xwayland|suse:xwayland)                   echo xwayland ;;
    arch:xwayland)                                   echo xorg-xwayland ;;
    debian:gst-core)                                 echo gstreamer1.0-tools ;;
    arch:gst-core|suse:gst-core)                     echo gstreamer ;;
    debian:gst-base)                                 echo gstreamer1.0-plugins-base ;;
    arch:gst-base)                                   echo gst-plugins-base ;;
    suse:gst-base)                                   echo gstreamer-plugins-base ;;
    debian:gst-good)                                 echo gstreamer1.0-plugins-good ;;
    arch:gst-good)                                   echo gst-plugins-good ;;
    suse:gst-good)                                   echo gstreamer-plugins-good ;;
    debian:gst-bad)                                  echo gstreamer1.0-plugins-bad ;;
    arch:gst-bad)                                    echo gst-plugins-bad ;;
    suse:gst-bad)                                    echo gstreamer-plugins-bad ;;
    debian:gst-ugly)                                 echo gstreamer1.0-plugins-ugly ;;
    arch:gst-ugly)                                   echo gst-plugins-ugly ;;
    suse:gst-ugly)                                   echo gstreamer-plugins-ugly ;;
    debian:gst-nice)                                 echo gstreamer1.0-nice ;;
    arch:gst-nice)                                   echo libnice ;;
    suse:gst-nice)                                   echo gstreamer-libnice ;;
    arch:gst-va)                                     echo gst-plugin-va ;;
    debian:gst-va|suse:gst-va)                       echo "" ;;  # incluido en plugins-bad
    debian:va-intel)                                 echo intel-media-va-driver ;;
    arch:va-intel|suse:va-intel)                     echo intel-media-driver ;;
    *:acl)                                           echo acl ;;
    *:curl)                                          echo curl ;;
    *:openssl)                                       echo openssl ;;
    debian:ca-certs|suse:ca-certs)                   echo ca-certificates ;;
    arch:ca-certs)                                   echo ca-certificates ;;
    *:iproute)                                       echo iproute2 ;;
    debian:xinput|suse:xinput)                       echo xinput ;;
    arch:xinput)                                     echo xorg-xinput ;;
    debian:web|suse:web)                             echo cog ;;          # WPE WebKit (DV_URL)
    arch:web)                                        echo chromium ;;     # cog solo está en AUR
    debian:java)                                     echo default-jre ;;
    arch:java)                                       echo jre-openjdk ;;
    suse:java)                                       echo java-21-openjdk ;;
    debian:build)                                    echo "build-essential pkgconf libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev libgstreamer-plugins-bad1.0-dev" ;;
    arch:build)                                      echo "base-devel pkgconf" ;;
    suse:build)                                      echo "gcc pkgconf-pkg-config gstreamer-devel gstreamer-plugins-base-devel gstreamer-plugins-bad-devel" ;;
    *)                                               echo "" ;;
  esac
}

# Componentes imprescindibles en tiempo de ejecución.
# x264enc: Debian/Arch (plugins-ugly). En openSUSE no está en los repos OSS (Packman): ahí se usa VA-API.
DV_RUNTIME_COMPONENTS=(cage xwayland gst-core gst-base gst-good gst-bad gst-ugly gst-nice gst-va acl curl openssl ca-certs iproute)

# pkgs FAMILIA COMPONENTE... -> lista de paquetes (sin vacíos ni duplicados)
pkgs() {
  local fam="$1"; shift
  local c p out=()
  for c in "$@"; do
    for p in $(pkg "$fam" "$c"); do
      [[ " ${out[*]} " == *" $p "* ]] || out+=("$p")
    done
  done
  printf '%s\n' "${out[@]}"
}

# install_hint FAMILIA PAQUETE... -> orden para instalarlos
install_hint() {
  local fam="$1"; shift
  case "$fam" in
    debian) echo "sudo apt install $*" ;;
    arch)   echo "sudo pacman -S --needed $*" ;;
    suse)   echo "sudo zypper install $*" ;;
    *)      echo "instala: $*" ;;
  esac
}

# ---------- Utilidades ----------

# dv_bin -> ruta del binario desktop-viewer (instalado o compilado en el repositorio)
dv_bin() {
  local c
  for c in "${DV_BIN:-}" "$(command -v desktop-viewer 2>/dev/null)" \
           "$DV_ROOT/service/target/release/desktop-viewer" "$DV_ROOT/service/target/debug/desktop-viewer"; do
    [[ -n "$c" && -x "$c" ]] && { echo "$c"; return 0; }
  done
  return 1
}

# cage_version -> "0.3.1"
cage_version() { cage -v 2>&1 | grep -oE '[0-9]+\.[0-9]+(\.[0-9]+)?' | head -n1; }
gst_version()  { gst-inspect-1.0 --version 2>/dev/null | grep -oE '[0-9]+\.[0-9]+\.[0-9]+' | head -n1; }

# in_group USUARIO GRUPO
in_group() { id -nG "$1" 2>/dev/null | tr ' ' '\n' | grep -qx "$2"; }

# port_free PUERTO
port_free() { ! ss -ltnH "sport = :$1" 2>/dev/null | grep -q .; }

# ---------- Diagnóstico ----------
# doctor MODO
#   MODO = install (tras instalar) | run (antes de arrancar) | systemd (despliegue de producción)
# Variables opcionales: DV_RUN_USER (quién ejecutará cage/servicio), DV_CONFIG, DV_APP, DV_URL, DV_WEB_ENGINE, DV_PORT
# Devuelve error si falta algo imprescindible. Cada fallo indica cómo arreglarlo.
FAILS=0; WARNS=0
ok()   { printf '  \033[1;32mOK\033[0m     %s\n' "$*"; }
bad()  { printf '  \033[1;31mFALTA\033[0m  %s\n' "$*"; FAILS=$((FAILS+1)); }
note() { printf '  \033[1;33mAVISO\033[0m  %s\n' "$*"; WARNS=$((WARNS+1)); }

doctor() {
  local mode="${1:-run}"
  FAILS=0; WARNS=0
  local id ver fam why
  id="$(os_release ID)"; ver="$(os_release VERSION_ID)"
  fam="$(distro_family "$id" "$(os_release ID_LIKE)")"
  local run_user="${DV_RUN_USER:-$(id -un)}"
  log "Comprobando el entorno ($mode) · $id ${ver:-rolling} · usuario de ejecución: $run_user"

  if why="$(distro_supported "$id" "$ver")"; then ok "distribución $id ${ver:-rolling}"
  else bad "$why"; fi

  # --- Binarios del sistema ---
  local b
  if command -v cage >/dev/null 2>&1; then
    local cv; cv="$(cage_version)"
    if [[ -n "$cv" ]] && version_ge "$cv" "$CAGE_MIN"; then ok "cage $cv (>= $CAGE_MIN)"
    else bad "cage ${cv:-?} < $CAGE_MIN  →  $(install_hint "$fam" "$(pkg "$fam" cage)")"; fi
  else bad "cage  →  $(install_hint "$fam" "$(pkg "$fam" cage)")"; fi
  command -v Xwayland >/dev/null 2>&1 && ok "Xwayland" || bad "Xwayland (apps X11/Java)  →  $(install_hint "$fam" "$(pkg "$fam" xwayland)")"

  if command -v gst-inspect-1.0 >/dev/null 2>&1; then
    local gv; gv="$(gst_version)"
    if [[ -n "$gv" ]] && version_ge "$gv" "$GST_MIN"; then ok "GStreamer $gv (>= $GST_MIN)"
    else bad "GStreamer ${gv:-?} < $GST_MIN"; fi
    local el comp
    for el in appsrc:gst-base videoconvert:gst-base rtph264pay:gst-good h264parse:gst-bad webrtcbin:gst-bad \
              dtlssrtpenc:gst-bad sctpenc:gst-bad nicesrc:gst-nice; do
      comp="${el#*:}"; el="${el%%:*}"
      if gst-inspect-1.0 --exists "$el" 2>/dev/null; then ok "gst: $el"
      else bad "gst: $el  →  $(install_hint "$fam" "$(pkg "$fam" "$comp")")"; fi
    done
  else
    local -a gp; mapfile -t gp < <(pkgs "$fam" gst-core gst-base gst-good gst-bad gst-nice)
    bad "GStreamer (gst-inspect-1.0)  →  $(install_hint "$fam" "${gp[@]}")"
  fi

  # --- Binario del servicio ---
  local bin
  if bin="$(dv_bin)"; then
    local bv; bv="$(env -u DV_CONFIG "$bin" --version 2>/dev/null | awk '{print $2}' || true)"
    if [[ "$bv" == "$DV_VERSION" ]]; then ok "desktop-viewer $bv ($bin)"
    else bad "desktop-viewer $bv ≠ versión fijada $DV_VERSION ($bin)  →  scripts/install.sh"; fi
    if command -v gst-inspect-1.0 >/dev/null 2>&1; then
      local encs; encs="$(env -u DV_CONFIG "$bin" probe-encoders 2>/dev/null | awk '/^OK/{print $2}' | paste -sd' ' || true)"
      if [[ -n "$encs" ]]; then ok "codificadores H.264: $encs"
        [[ "$encs" == *vah264enc* || "$encs" == *nvh264enc* || "$encs" == *v4l2h264enc* ]] \
          || note "solo codificación por software ($encs): instala VA-API → $(install_hint "$fam" "$(pkgs "$fam" gst-va va-intel | paste -sd' ')")"
      else bad "ningún codificador H.264 funciona  →  $(install_hint "$fam" "$(pkgs "$fam" gst-ugly gst-va va-intel | paste -sd' ')")"; fi
    fi
    if [[ -n "${DV_CONFIG:-}" ]]; then
      # La de producción se comprueba como el usuario del servicio: solo él puede leer la clave TLS y el secreto
      local cerr; local -a as=()
      [[ "$mode" == run ]] || as=("${SUDO[@]}" setpriv --reuid="$run_user" --regid="$run_user" --init-groups)
      if cerr="$("${as[@]}" env -u DV_CONFIG "$bin" --config "$DV_CONFIG" check-config 2>&1)"; then ok "configuración $DV_CONFIG"
      else bad "configuración $DV_CONFIG: ${cerr##*Error: }"; fi
    fi
  else
    bad "binario desktop-viewer  →  scripts/install.sh  (o --build para compilarlo)"
  fi

  # --- Entrada: uinput y aislamiento ---
  if [[ -e /dev/uinput ]]; then
    if [[ "$run_user" == "$(id -un)" ]]; then
      [[ -w /dev/uinput ]] && ok "/dev/uinput escribible" || bad "/dev/uinput no escribible por $run_user  →  scripts/install.sh (regla udev)"
    elif getfacl -p /dev/uinput 2>/dev/null | grep -q "^group:$DV_USER:rw"; then ok "/dev/uinput accesible para $DV_USER (ACL)"
    else bad "/dev/uinput sin ACL para $DV_USER  →  sudo udevadm trigger --sysname-match=uinput (o reinstala)"; fi
  else
    bad "/dev/uinput no existe  →  sudo modprobe uinput (install.sh lo deja cargado al arrancar)"
  fi
  [[ -f "$DV_UDEV_RULE" ]] && ok "regla udev ($DV_UDEV_RULE)" || bad "regla udev  →  scripts/install.sh"
  getent passwd "$DV_USER" >/dev/null && ok "usuario $DV_USER" || bad "usuario $DV_USER  →  scripts/install.sh"
  if [[ "$run_user" != "$DV_USER" ]] && in_group "$run_user" input; then
    note "$run_user está en el grupo 'input': cage leería también el teclado/ratón reales (run.sh usa el usuario $DV_USER)"
  fi

  # --- GPU ---
  local node found=0
  for node in /dev/dri/renderD*; do
    [[ -e "$node" ]] || continue
    found=1
    local grp; grp="$(stat -c %G "$node")"
    if [[ "$run_user" == "$(id -un)" && -r "$node" && -w "$node" ]] || in_group "$run_user" "$grp"; then ok "GPU $node (grupo $grp)"
    else note "sin acceso a $node para $run_user  →  sudo usermod -aG $grp $run_user"; fi
  done
  [[ "$found" == 1 ]] || note "no hay /dev/dri/renderD* (sin GPU: renderizado y codificación por software)"

  # --- Aplicación ---
  if [[ "${DV_APP:-}" == *.jar* || "${DV_APP:-}" == java* ]]; then
    command -v java >/dev/null 2>&1 && ok "java" || bad "java (la app es Java)  →  $(install_hint "$fam" "$(pkg "$fam" java)")"
  fi
  if [[ -n "${DV_URL:-}" ]]; then
    local e found_e="" want="${DV_WEB_ENGINE:-auto}"
    for e in cog chromium chromium-browser google-chrome-stable firefox; do
      command -v "$e" >/dev/null 2>&1 || continue
      case "$want:$e" in auto:*|cog:cog|chromium:chrom*|chromium:google-chrome*|firefox:firefox) found_e="$e"; break ;; esac
    done
    if [[ -z "$found_e" ]]; then
      bad "motor web '$want' para DV_URL  →  $(install_hint "$fam" "$(pkg "$fam" web)") (o scripts/install.sh --web)"
    elif [[ "$found_e" == cog ]]; then ok "motor web: cog (WPE WebKit)"
    else
      ok "motor web: $found_e"
      [[ "$want" == auto ]] && note "cog (WPE WebKit) es más ligero para DV_URL$([[ "$fam" == arch ]] && echo ': en Arch está en AUR (cog)' || echo "  →  $(install_hint "$fam" cog)")"
    fi
  fi

  # --- Modo ---
  case "$mode" in
    run)
      if [[ -n "${DV_PORT:-}" ]]; then
        port_free "$DV_PORT" && ok "puerto $DV_PORT libre" || bad "puerto $DV_PORT ocupado (¿desktop-viewer.target activo? systemctl stop desktop-viewer.target)"
      fi
      if [[ -n "${DISPLAY:-}" ]]; then
        command -v xinput >/dev/null 2>&1 && ok "xinput (aislar la entrada virtual de tu sesión X11)" \
          || bad "sin xinput: run.sh no puede aislar tu escritorio X11  →  $(install_hint "$fam" "$(pkg "$fam" xinput)")"
      fi
      if [[ -n "${WAYLAND_DISPLAY:-}" ]]; then
        note "escritorio Wayland: también recibirá los toques virtuales (usa una VM, otra máquina o una sesión X11)"
      fi
      ;;
    systemd)
      local u
      for u in desktop-viewer.target desktop-viewer.service desktop-viewer-compositor.service desktop-viewer-tls.service; do
        [[ -f "/etc/systemd/system/$u" ]] && ok "unidad $u" || bad "unidad $u  →  scripts/install.sh --systemd"
      done
      [[ -r "$DV_ETC/app.env" ]] && ok "$DV_ETC/app.env" || bad "$DV_ETC/app.env  →  scripts/install.sh --systemd"
      ;;
  esac

  if (( FAILS == 0 )); then log "Todo listo ($WARNS aviso(s))."
  else warn "$FAILS requisito(s) sin cumplir (ver FALTA arriba)."; fi
  (( FAILS == 0 ))
}
