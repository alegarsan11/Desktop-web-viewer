#!/usr/bin/env bash
# install.sh - instala desktop-viewer en Debian/Ubuntu, openSUSE y Arch, y verifica que todo está bien.
#
# Uso (como usuario normal; pide sudo cuando hace falta):
#   scripts/install.sh                  paquetes + binario fijado + usuario/udev/uinput (base para run.sh)
#   scripts/install.sh --systemd        además unidades systemd y /etc/desktop-viewer (producción)
#   scripts/install.sh --build          compila el binario con el toolchain fijado en vez de descargarlo
#   scripts/install.sh --check          solo diagnóstico, no instala nada
#   scripts/install.sh --check-packages solo comprueba que los paquetes existen en los repositorios (CI)
#   --no-packages   no toca los paquetes del sistema      --enable   habilita y arranca desktop-viewer.target
#   --prefix DIR    destino del binario (por defecto /usr/local)
#   --web           instala también el motor para webs como aplicación (DV_URL): cog, o chromium en Arch
#
# Versiones fijadas y sha256: scripts/versions.env

set -euo pipefail
# shellcheck source=lib/common.sh
source "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/lib/common.sh"

PREFIX=/usr/local
SUDO=()
TMP=""

usage() { sed -n '2,14p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; }

cleanup() { [[ -n "$TMP" ]] && rm -rf "$TMP"; return 0; }

# arch_suffix $(uname -m) -> sufijo de las variables/artefactos
arch_suffix() {
  case "${1:-}" in
    x86_64|amd64)  echo X86_64 ;;
    aarch64|arm64) echo AARCH64 ;;
    *)             return 1 ;;
  esac
}

# release_sha ARCH -> sha256 fijado de la release (vacío si aún no se publicó)
release_sha() { local v="DV_SHA256_$1"; echo "${!v:-}"; }

install_packages() {
  local fam="$1"; shift
  local -a cmd=()
  case "$fam" in
    debian) "${SUDO[@]}" apt-get update -q; cmd=(apt-get install -y --no-install-recommends) ;;
    arch)   cmd=(pacman -S --needed --noconfirm) ;;
    suse)   cmd=(zypper --non-interactive install --no-recommends) ;;
    *)      die "No sé instalar paquetes en esta distribución" ;;
  esac
  log "Instalando paquetes: $*"
  "${SUDO[@]}" "${cmd[@]}" "$@"
}

# check_packages FAMILIA PAQUETE... -> comprueba que existen en los repositorios (sin instalar)
check_packages() {
  local fam="$1"; shift
  local p miss=0
  [[ "$fam" == debian ]] && "${SUDO[@]}" apt-get update -qq >/dev/null
  for p in "$@"; do
    case "$fam" in
      debian) apt-cache show "$p" >/dev/null 2>&1 ;;
      arch)   pacman -Si "$p" >/dev/null 2>&1 ;;
      suse)   zypper -n --no-refresh info "$p" 2>/dev/null | grep -q '^Version' ;;
    esac && ok "paquete $p" || { bad "paquete $p no existe en los repositorios"; miss=1; }
  done
  return "$miss"
}

download_release() {
  local suffix="$1" sha="$2" dest="$3"
  local arch; arch="$(uname -m)"
  local file="desktop-viewer-${DV_VERSION}-${arch}-linux.tar.gz"
  local url="https://github.com/${DV_REPO}/releases/download/v${DV_VERSION}/${file}"
  log "Descargando desktop-viewer $DV_VERSION ($arch)…"
  curl -fsSL --retry 3 -o "$TMP/$file" "$url" || die "No pude descargar $url"
  echo "$sha  $TMP/$file" | sha256sum -c --quiet - || die "sha256 de $file no coincide con versions.env: no se instala."
  tar -xzf "$TMP/$file" -C "$TMP" desktop-viewer
  install -m 0755 "$TMP/desktop-viewer" "$dest"
}

ensure_rust() {
  # Toolchain exacto: el del sistema solo vale si es justo la versión fijada.
  if command -v cargo >/dev/null && [[ "$(rustc --version 2>/dev/null | awk '{print $2}')" == "$RUST_TOOLCHAIN" ]]; then
    log "Rust $RUST_TOOLCHAIN del sistema"
    return 0
  fi
  export PATH="$HOME/.cargo/bin:$PATH"
  if ! command -v rustup >/dev/null; then
    local suffix sha triple
    suffix="$(arch_suffix "$(uname -m)")" || die "Arquitectura no soportada para compilar: $(uname -m)"
    sha="RUSTUP_SHA256_$suffix"; sha="${!sha}"
    triple="$(uname -m)-unknown-linux-gnu"
    log "Instalando rustup $RUSTUP_VERSION (verificado con sha256) en ~/.cargo"
    curl -fsSL --retry 3 -o "$TMP/rustup-init" "https://static.rust-lang.org/rustup/archive/${RUSTUP_VERSION}/${triple}/rustup-init"
    echo "$sha  $TMP/rustup-init" | sha256sum -c --quiet - || die "sha256 de rustup-init incorrecto"
    chmod +x "$TMP/rustup-init"
    "$TMP/rustup-init" -y --no-modify-path --profile minimal --default-toolchain none >/dev/null
  fi
  rustup toolchain install "$RUST_TOOLCHAIN" --profile minimal >/dev/null
}

build_binary() {
  local dest="$1"
  ensure_rust
  log "Compilando desktop-viewer (cargo build --release --locked)…"
  # rust-toolchain.toml del proyecto selecciona la versión fijada
  (cd "$DV_ROOT/service" && cargo build --release --locked --quiet)
  install -m 0755 "$DV_ROOT/service/target/release/desktop-viewer" "$dest"
}

install_binary() {
  local build="$1"
  local suffix sha bin="$TMP/desktop-viewer.bin"
  suffix="$(arch_suffix "$(uname -m)")" || die "Arquitectura no soportada: $(uname -m)"
  sha="$(release_sha "$suffix")"
  if [[ "$build" == 1 ]]; then
    build_binary "$bin"
  elif [[ -n "$sha" ]]; then
    download_release "$suffix" "$sha" "$bin"
  else
    warn "La release $DV_VERSION aún no tiene sha256 en versions.env: se compila desde el código."
    build_binary "$bin"
  fi
  "${SUDO[@]}" install -D -m 0755 "$bin" "$PREFIX/bin/desktop-viewer"
  log "Binario: $PREFIX/bin/desktop-viewer ($("$PREFIX/bin/desktop-viewer" --version))"
}

# Usuario aislado, udev, uinput y lanzador: lo necesitan tanto run.sh como systemd.
install_base() {
  log "Usuario $DV_USER, regla udev y módulo uinput"
  "${SUDO[@]}" install -D -m 0644 "$DV_ROOT/systemd/desktop-viewer.sysusers" /etc/sysusers.d/desktop-viewer.conf
  "${SUDO[@]}" systemd-sysusers /etc/sysusers.d/desktop-viewer.conf
  "${SUDO[@]}" install -d -o "$DV_USER" -g "$DV_USER" -m 0750 /var/lib/desktop-viewer
  "${SUDO[@]}" install -D -m 0644 "$DV_ROOT/udev/70-desktop-viewer.rules" "$DV_UDEV_RULE"
  "${SUDO[@]}" install -D -m 0644 "$DV_ROOT/systemd/desktop-viewer.modules-load" /etc/modules-load.d/desktop-viewer.conf
  "${SUDO[@]}" modprobe uinput
  "${SUDO[@]}" udevadm control --reload
  "${SUDO[@]}" udevadm trigger --subsystem-match=misc --sysname-match=uinput --action=add
  "${SUDO[@]}" udevadm settle
  "${SUDO[@]}" install -D -m 0755 "$DV_ROOT/scripts/lib/dv-compositor" "$PREFIX/lib/desktop-viewer/dv-compositor"
  "${SUDO[@]}" install -D -m 0755 "$DV_ROOT/scripts/lib/dv-webapp" "$PREFIX/lib/desktop-viewer/dv-webapp"
  "${SUDO[@]}" install -d -m 0755 "$PREFIX/share/doc/desktop-viewer"
  "${SUDO[@]}" install -m 0644 "$DV_ROOT"/docs/*.md "$PREFIX/share/doc/desktop-viewer/"
  if [[ -d /etc/X11 ]] && command -v Xorg >/dev/null 2>&1; then
    # Que el escritorio X11 local (si lo hay) no reciba los toques virtuales
    "${SUDO[@]}" install -D -m 0644 "$DV_ROOT/config/xorg/90-desktop-viewer-ignore.conf" /etc/X11/xorg.conf.d/90-desktop-viewer-ignore.conf
    note "Xorg ignorará la entrada virtual tras reiniciar la sesión gráfica"
  fi
}

gen_tls() {
  local dir="$DV_ETC/tls"
  if "${SUDO[@]}" test -f "$dir/cert.pem"; then log "Certificado TLS existente: $dir/cert.pem"; return; fi
  local host ip
  host="$(hostname)"
  ip="$(ip -4 route get 1.1.1.1 2>/dev/null | awk '{for(i=1;i<=NF;i++) if($i=="src") print $(i+1)}' || true)"
  log "Generando certificado autofirmado para $host ${ip:+/ $ip} (sustitúyelo por uno de tu organización)"
  "${SUDO[@]}" install -d -m 0750 -g "$DV_USER" "$dir"
  "${SUDO[@]}" openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 825 \
    -subj "/CN=$host" -addext "subjectAltName=DNS:$host,DNS:localhost${ip:+,IP:$ip},IP:127.0.0.1" \
    -keyout "$dir/key.pem" -out "$dir/cert.pem" 2>/dev/null
  "${SUDO[@]}" chown "root:$DV_USER" "$dir/key.pem" "$dir/cert.pem"
  "${SUDO[@]}" chmod 0640 "$dir/key.pem"
  "${SUDO[@]}" chmod 0644 "$dir/cert.pem"
}

install_systemd() {
  log "Configuración en $DV_ETC y unidades systemd"
  "${SUDO[@]}" install -d -m 0755 "$DV_ETC"
  "${SUDO[@]}" test -f "$DV_ETC/config.toml" || "${SUDO[@]}" install -m 0644 "$DV_ROOT/config/config.example.toml" "$DV_ETC/config.toml"
  "${SUDO[@]}" test -f "$DV_ETC/app.env"     || "${SUDO[@]}" install -m 0644 "$DV_ROOT/config/app.env.example" "$DV_ETC/app.env"
  gen_tls
  local u
  for u in desktop-viewer.target desktop-viewer.service desktop-viewer-compositor.service desktop-viewer-tls.service; do
    sed -e "s|@BINDIR@|$PREFIX/bin|g" -e "s|@LIBEXECDIR@|$PREFIX/lib/desktop-viewer|g" \
        -e "s|@DOCDIR@|$PREFIX/share/doc/desktop-viewer|g" "$DV_ROOT/systemd/$u" > "$TMP/$u"
    "${SUDO[@]}" install -m 0644 "$TMP/$u" "/etc/systemd/system/$u"
  done
  "${SUDO[@]}" systemctl daemon-reload
}

main() {
  local check=0 check_pkgs=0 build=0 systemd=0 packages=1 enable=0 web=0
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --check)          check=1 ;;
      --check-packages) check_pkgs=1 ;;
      --build)          build=1 ;;
      --systemd)        systemd=1 ;;
      --enable)         systemd=1; enable=1 ;;
      --no-packages)    packages=0 ;;
      --web)            web=1 ;;
      --prefix)         PREFIX="${2:?--prefix necesita un directorio}"; shift ;;
      -h|--help)        usage; exit 0 ;;
      *)                usage; die "Opción desconocida: $1" ;;
    esac
    shift
  done

  local id ver fam why
  id="$(os_release ID)"; ver="$(os_release VERSION_ID)"
  fam="$(distro_family "$id" "$(os_release ID_LIKE)")"
  [[ $EUID -eq 0 ]] || SUDO=(sudo)

  if [[ "$check" == 1 ]]; then
    local mode=install
    [[ -f /etc/systemd/system/desktop-viewer.service ]] && mode=systemd
    if [[ -f "$DV_ETC/config.toml" ]]; then DV_CONFIG="$DV_ETC/config.toml" DV_RUN_USER="$DV_USER" doctor "$mode"
    else DV_RUN_USER="$DV_USER" doctor "$mode"; fi
    exit $?
  fi

  why="$(distro_supported "$id" "$ver")" || die "$why"
  log "Distribución: $id ${ver:-rolling} (familia $fam)"
  mapfile -t RUNTIME < <(pkgs "$fam" "${DV_RUNTIME_COMPONENTS[@]}")
  mapfile -t BUILD < <(pkgs "$fam" build)
  if [[ "$web" == 1 ]]; then
    if [[ "$id" == ubuntu ]]; then warn "Ubuntu no empaqueta cog y su chromium/firefox son snap: instálalo con snap (o usa Debian)"
    else mapfile -t -O "${#RUNTIME[@]}" RUNTIME < <(pkgs "$fam" web); fi
  fi

  if [[ "$check_pkgs" == 1 ]]; then
    local -a extra; mapfile -t extra < <(pkgs "$fam" java xinput libinput-tools va-intel)
    [[ "$id" == ubuntu ]] || mapfile -t -O "${#extra[@]}" extra < <(pkgs "$fam" web)   # Ubuntu: sin cog ni chromium deb
    check_packages "$fam" "${RUNTIME[@]}" "${BUILD[@]}" "${extra[@]}"
    exit $?
  fi

  TMP="$(mktemp -d)"; trap cleanup EXIT
  local suffix; suffix="$(arch_suffix "$(uname -m)")" || die "Arquitectura no soportada: $(uname -m)"
  [[ -n "$(release_sha "$suffix")" ]] || build=1   # sin release publicada hay que compilar

  if [[ "$packages" == 1 ]]; then
    if [[ "$build" == 1 ]]; then install_packages "$fam" "${RUNTIME[@]}" "${BUILD[@]}"
    else install_packages "$fam" "${RUNTIME[@]}"; fi
  fi
  install_binary "$build"
  install_base
  if [[ "$systemd" == 1 ]]; then
    install_systemd
    if [[ "$enable" == 1 ]]; then
      "${SUDO[@]}" systemctl enable --now desktop-viewer.target
    fi
  fi

  # Siempre: verificación final
  local mode=install; [[ "$systemd" == 1 ]] && mode=systemd
  if [[ "$systemd" == 1 ]]; then DV_CONFIG="$DV_ETC/config.toml" DV_RUN_USER="$DV_USER" doctor "$mode" || exit 1
  else DV_RUN_USER="$DV_USER" doctor "$mode" || exit 1; fi
  if [[ "$systemd" == 1 ]]; then
    log "Siguiente paso: edita $DV_ETC/app.env (DV_APP) y $DV_ETC/config.toml; luego:"
    log "  sudo systemctl enable --now desktop-viewer.target   ·   journalctl -fu desktop-viewer"
  else
    log "Prueba en primer plano:  scripts/run.sh -- weston-terminal"
  fi
}

# Permite `source install.sh` en las pruebas sin ejecutar nada
if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then main "$@"; fi
