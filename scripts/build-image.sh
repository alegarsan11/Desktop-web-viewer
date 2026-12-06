#!/usr/bin/env bash
# build-image.sh - construye la imagen embebida x86_64 (Buildroot + br2-external de este repositorio).
#
# Uso:
#   scripts/build-image.sh                 descarga Buildroot fijado, prepara Rust fijado y construye (1-2 h la primera vez)
#   scripts/build-image.sh --menuconfig    ajustar la configuración (se guarda con: make savedefconfig en el directorio de salida)
#   scripts/build-image.sh --qemu          arranca la imagen construida en QEMU (https://localhost:8443/)
#   scripts/build-image.sh --clean         borra la salida (conserva las descargas)
# Variables: DV_BR_OUTPUT (salida, por defecto buildroot/output) · DV_BR_CACHE (descargas, buildroot/.cache) · JOBS
#
# Versiones (Buildroot y Rust) y sus sha256: scripts/versions.env

set -euo pipefail
# shellcheck source=install.sh
source "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/install.sh"   # common.sh + ensure_rust (sin ejecutar main)

usage() { sed -n '2,13p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; }

CACHE="${DV_BR_CACHE:-$DV_ROOT/buildroot/.cache}"
OUT="${DV_BR_OUTPUT:-$DV_ROOT/buildroot/output}"
BR_SRC="$CACHE/buildroot-$BUILDROOT_VERSION"
DEFCONFIG=desktop_viewer_x86_64_defconfig

check_host_tools() {
  local miss=() t
  for t in make gcc g++ bash patch perl python3 rsync cpio unzip bc file wget tar xz gzip bzip2 which sed; do
    command -v "$t" >/dev/null 2>&1 || miss+=("$t")
  done
  [[ ${#miss[@]} -eq 0 ]] || die "Faltan herramientas de Buildroot en el host: ${miss[*]}"
  ok "herramientas del host para Buildroot"
}

fetch_buildroot() {
  [[ -n "$BUILDROOT_VERSION" && -n "$BUILDROOT_SHA256" ]] || die "BUILDROOT_VERSION/BUILDROOT_SHA256 vacíos en versions.env"
  if [[ -f "$BR_SRC/Makefile" ]]; then ok "Buildroot $BUILDROOT_VERSION ($BR_SRC)"; return; fi
  mkdir -p "$CACHE"
  local tar="$CACHE/buildroot-$BUILDROOT_VERSION.tar.xz"
  if [[ ! -f "$tar" ]]; then
    log "Descargando Buildroot $BUILDROOT_VERSION…"
    curl -fsSL --retry 3 -o "$tar.part" "https://buildroot.org/downloads/buildroot-$BUILDROOT_VERSION.tar.xz"
    mv "$tar.part" "$tar"
  fi
  echo "$BUILDROOT_SHA256  $tar" | sha256sum -c --quiet - || { rm -f "$tar"; die "sha256 de Buildroot incorrecto"; }
  tar -xf "$tar" -C "$CACHE"
  ok "Buildroot $BUILDROOT_VERSION verificado"
}

prepare_rust() {
  TMP="$(mktemp -d)"; trap cleanup EXIT
  ensure_rust
  command -v rustup >/dev/null && export RUSTUP_TOOLCHAIN="$RUST_TOOLCHAIN"   # el .mk compila fuera de service/
  local v; v="$(rustc --version | awk '{print $2}')"
  [[ "$v" == "$RUST_TOOLCHAIN" ]] || die "rustc $v ≠ $RUST_TOOLCHAIN"
  ok "Rust $v"
  # Buildroot compila sin red: las dependencias se descargan antes (exactas, según Cargo.lock)
  (cd "$DV_ROOT/service" && cargo fetch --locked --quiet)
  ok "dependencias de Rust descargadas (Cargo.lock)"
}

brmake() {
  make -C "$BR_SRC" O="$OUT" BR2_EXTERNAL="$DV_ROOT/buildroot" BR2_DL_DIR="$CACHE/dl" \
       DV_CARGO="$(command -v cargo)" "$@"
}

run_qemu() {
  local img="$OUT/images/disk.img"
  [[ -f "$img" ]] || die "No hay imagen: construye primero (scripts/build-image.sh)"
  command -v qemu-system-x86_64 >/dev/null || die "Falta qemu-system-x86_64"
  local ovmf
  for ovmf in /usr/share/edk2/x64/OVMF_CODE.4m.fd /usr/share/OVMF/OVMF_CODE.fd /usr/share/qemu/ovmf-x86_64.bin \
              /usr/share/edk2-ovmf/x64/OVMF_CODE.fd /usr/share/ovmf/x64/OVMF.fd; do
    [[ -f "$ovmf" ]] && break
  done
  [[ -f "$ovmf" ]] || die "No encuentro el firmware UEFI de QEMU (paquete edk2-ovmf / ovmf)"
  local fwd="hostfwd=tcp::8443-:8443" p
  for p in $(seq 50000 50010); do fwd+=",hostfwd=udp::$p-:$p"; done
  log "QEMU: https://localhost:8443/  (Ctrl+A X para salir)"
  exec qemu-system-x86_64 -enable-kvm -m 2048 -smp 2 -drive "if=pflash,format=raw,readonly=on,file=$ovmf" \
    -drive "file=$img,if=virtio,format=raw" -device virtio-gpu-pci -netdev "user,id=n0,$fwd" \
    -device virtio-net-pci,netdev=n0 -nographic
}

main() {
  case "${1:-}" in
    -h|--help)    usage; exit 0 ;;
    --qemu)       run_qemu ;;
    --clean)      rm -rf "$OUT"; log "Borrado $OUT"; exit 0 ;;
    --menuconfig) fetch_buildroot; [[ -f "$OUT/.config" ]] || brmake "$DEFCONFIG"; brmake menuconfig; exit 0 ;;
    "")           ;;
    *)            usage; die "Opción desconocida: $1" ;;
  esac
  check_host_tools
  fetch_buildroot
  prepare_rust
  [[ -f "$OUT/.config" ]] || brmake "$DEFCONFIG"
  log "Construyendo (la primera vez tarda 1-2 h)…"
  brmake -j"${JOBS:-$(nproc)}"
  log "Imagen: $OUT/images/disk.img   ·   probar: scripts/build-image.sh --qemu"
  log "Grabar en un disco: sudo dd if=$OUT/images/disk.img of=/dev/sdX bs=4M conv=fsync status=progress"
}

main "$@"
