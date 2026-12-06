#!/usr/bin/env bash
# Pruebas de las funciones puras de install.sh y lib/common.sh (sin instalar nada).
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=../scripts/install.sh
source "$HERE/../scripts/install.sh"

FAIL=0
expect() {
  local want="$1" got="$2" what="$3"
  if [[ "$got" == "$want" ]]; then echo "ok   $what"
  else echo "FAIL $what: esperado '$want', obtenido '$got'"; FAIL=1; fi
}
yes_no() { if "$@" >/dev/null; then echo si; else echo no; fi; }

# --- Familias ---
expect arch    "$(distro_family arch "")"                             "familia arch"
expect arch    "$(distro_family manjaro arch)"                        "familia manjaro"
expect debian  "$(distro_family debian "")"                           "familia debian"
expect debian  "$(distro_family ubuntu debian)"                       "familia ubuntu"
expect suse    "$(distro_family opensuse-tumbleweed "opensuse suse")" "familia tumbleweed"
expect suse    "$(distro_family opensuse-leap "suse opensuse")"       "familia leap"
expect suse    "$(distro_family sles suse)"                           "familia sles"
expect unknown "$(distro_family fedora "rhel")"                       "familia fedora"

# --- Versiones ---
expect si "$(yes_no version_ge 1.28.9 1.22)"   "1.28.9 >= 1.22"
expect no "$(yes_no version_ge 1.20.3 1.22)"   "1.20.3 < 1.22"
expect si "$(yes_no version_ge 0.3.1 0.2.0)"   "cage 0.3.1 >= 0.2.0"
expect no "$(yes_no version_ge 0.1.5 0.2.0)"   "cage 0.1.5 < 0.2.0"
expect si "$(yes_no version_ge 26.04 26.04)"   "26.04 >= 26.04"

# --- Distribuciones soportadas ---
expect si "$(yes_no distro_supported debian 13)"               "debian 13"
expect no "$(yes_no distro_supported debian 12)"               "debian 12 no"
expect si "$(yes_no distro_supported debian "")"               "debian testing"
expect no "$(yes_no distro_supported ubuntu 24.04)"            "ubuntu 24.04 no (cage 0.1.5)"
expect si "$(yes_no distro_supported ubuntu 26.04)"            "ubuntu 26.04"
expect si "$(yes_no distro_supported opensuse-tumbleweed "")"  "tumbleweed"
expect no "$(yes_no distro_supported opensuse-leap 15.6)"      "leap 15.6 no"
expect si "$(yes_no distro_supported opensuse-leap 16.0)"      "leap 16.0"
expect si "$(yes_no distro_supported arch "")"                 "arch"

# --- Paquetes ---
expect gstreamer1.0-nice  "$(pkg debian gst-nice)"   "libnice debian"
expect gstreamer-libnice  "$(pkg suse gst-nice)"     "libnice suse"
expect libnice            "$(pkg arch gst-nice)"     "libnice arch"
expect xorg-xwayland      "$(pkg arch xwayland)"     "xwayland arch"
expect cog                "$(pkg debian web)"        "motor web debian (cog)"
expect cog                "$(pkg suse web)"          "motor web suse (cog)"
expect chromium           "$(pkg arch web)"          "motor web arch (cog en AUR)"
expect gst-plugin-va      "$(pkg arch gst-va)"       "va arch"
expect ""                 "$(pkg debian gst-va)"     "va debian (en plugins-bad)"
expect "build-essential pkgconf" "$(pkgs debian build | head -n2 | paste -sd' ')" "build debian"
expect 0 "$(pkgs suse "${DV_RUNTIME_COMPONENTS[@]}" | grep -c '^$' || true)" "sin paquetes vacíos"
expect 1 "$(pkgs arch cage cage | wc -l)"            "sin duplicados"
expect "sudo zypper install a b" "$(install_hint suse a b)" "pista zypper"

# --- Arquitecturas y versiones fijadas ---
expect X86_64  "$(arch_suffix x86_64)"                      "arch x86_64"
expect AARCH64 "$(arch_suffix aarch64)"                     "arch aarch64"
expect fallo   "$(arch_suffix riscv64 || echo fallo)"       "arch no soportada"
expect 64 "${#RUSTUP_SHA256_X86_64}"                        "sha256 de rustup fijado"
toolchain="$(sed -n 's/^channel = "\(.*\)"/\1/p' "$HERE/../service/rust-toolchain.toml")"
expect "$RUST_TOOLCHAIN" "$toolchain"                       "rust-toolchain.toml = versions.env"
crate="$(sed -n 's/^version = "\(.*\)"/\1/p' "$HERE/../service/Cargo.toml" | head -n1)"
expect "$DV_VERSION" "$crate"                               "Cargo.toml = DV_VERSION"
mkver="$(sed -n 's/^DESKTOP_VIEWER_VERSION = //p' "$HERE/../buildroot/package/desktop-viewer/desktop-viewer.mk")"
expect "$DV_VERSION" "$mkver"                               "buildroot .mk = DV_VERSION"
expect 64 "${#BUILDROOT_SHA256}"                            "sha256 de Buildroot fijado"

# --- os-release ---
tmp="$(mktemp)"; printf 'ID=opensuse-leap\nVERSION_ID="16.0"\nID_LIKE="suse opensuse"\n' > "$tmp"
expect opensuse-leap "$(os_release ID "$tmp")"         "os_release ID"
expect 16.0          "$(os_release VERSION_ID "$tmp")" "os_release VERSION_ID"
rm -f "$tmp"

exit "$FAIL"
