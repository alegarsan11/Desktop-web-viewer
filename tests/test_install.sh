#!/usr/bin/env bash
# Pruebas de las funciones puras de install.sh (sin instalar nada).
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

expect arch    "$(distro_family arch "")"                         "arch"
expect arch    "$(distro_family manjaro arch)"                    "manjaro"
expect debian  "$(distro_family debian "")"                       "debian"
expect debian  "$(distro_family ubuntu debian)"                   "ubuntu"
expect suse    "$(distro_family opensuse-tumbleweed "opensuse suse")" "tumbleweed"
expect suse    "$(distro_family opensuse-leap "suse opensuse")"   "leap"
expect suse    "$(distro_family sles suse)"                       "sles"
expect unknown "$(distro_family fedora "rhel")"                   "fedora"

expect amd64   "$(mediamtx_arch x86_64)"                          "arch x86_64"
expect arm64v8 "$(mediamtx_arch aarch64)"                         "arch aarch64"
expect armv7   "$(mediamtx_arch armv7l)"                          "arch armv7l"
expect fallo   "$(mediamtx_arch riscv64 || echo fallo)"           "arch no soportada"

exit "$FAIL"
