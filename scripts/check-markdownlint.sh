#!/usr/bin/env bash
# Local Markdown lint check using rumdl, mirroring CI (.github/workflows/markdownlint.yml).
#
# Usage:
#   bash scripts/check-markdownlint.sh                 # check all *.md under repo root
#   bash scripts/check-markdownlint.sh [path...]       # check specific file(s) / dir(s)
#   bash scripts/check-markdownlint.sh --fix [path...] # auto-fix where possible
#
# CI pins rumdl v0.4.2 and verifies its SHA256 before execution. This script uses
# a matching `rumdl` on PATH if present, or downloads and caches the SHA256-verified
# release archive under ${XDG_CACHE_HOME:-$HOME/.cache}/allaganeye/rumdl/.
# No Node.js runtime is required.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
cd "${REPO_ROOT}"

RUMDL_VERSION="0.4.2" # CI (.github/workflows/markdownlint.yml) と揃える
HINT="See docs/markdownlint-guide.md for ignore pattern rules and typical fixes (MD028 / MD056 / MD060)."

compute_sha256() {
  local target="$1"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "${target}" | awk '{print $1}' | tr '[:upper:]' '[:lower:]'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "${target}" | awk '{print $1}' | tr '[:upper:]' '[:lower:]'
  else
    echo "ERROR: neither sha256sum nor shasum is available to verify rumdl." >&2
    return 1
  fi
}

matches_version() {
  local bin_path="$1"
  local actual=""
  actual="$("${bin_path}" --version 2>/dev/null || true)"
  actual="${actual%$'\r'}"
  [[ "${actual}" == "rumdl ${RUMDL_VERSION}" ]]
}

resolve_rumdl_bin() {
  local os_name=""
  local arch_name=""
  local archive=""
  local expected_sha=""
  local bin_name="rumdl"
  local is_zip=0
  local cache_root=""
  local cache_dir=""
  local cached_bin=""
  local path_bin=""

  if command -v rumdl >/dev/null 2>&1; then
    path_bin="$(command -v rumdl)"
    if matches_version "${path_bin}"; then
      printf '%s\n' "${path_bin}"
      return 0
    fi
  fi

  os_name="$(uname -s)"
  arch_name="$(uname -m)"
  case "${os_name}:${arch_name}" in
    Linux:x86_64 | Linux:amd64)
      archive="rumdl-v${RUMDL_VERSION}-x86_64-unknown-linux-gnu.tar.gz"
      expected_sha="7aca5b15811abc34ce1a235d73b0936900a37dd09b639604f874f7d350610a92"
      ;;
    Linux:aarch64 | Linux:arm64)
      archive="rumdl-v${RUMDL_VERSION}-aarch64-unknown-linux-gnu.tar.gz"
      expected_sha="3e5ba8a7dca71787cb3e1154e13957bc115f07e2254c7b1f755ac0bf37216291"
      ;;
    Darwin:x86_64)
      archive="rumdl-v${RUMDL_VERSION}-x86_64-apple-darwin.tar.gz"
      expected_sha="d3791b32dfd07b471e38d2a560a520009e641e074adc84960ae999efba75093d"
      ;;
    Darwin:arm64 | Darwin:aarch64)
      archive="rumdl-v${RUMDL_VERSION}-aarch64-apple-darwin.tar.gz"
      expected_sha="955132f6a20e44fcfb1bac4b1ae53996e463b00679ee27fb752f4f70c70531b6"
      ;;
    MINGW*:x86_64 | MSYS*:x86_64 | CYGWIN*:x86_64)
      archive="rumdl-v${RUMDL_VERSION}-x86_64-pc-windows-msvc.zip"
      expected_sha="c11b9f638c954cdc8701276519f95d8eee8a753cfb243c824e108e14d3a4915c"
      bin_name="rumdl.exe"
      is_zip=1
      ;;
    *)
      echo "ERROR: unsupported platform for rumdl auto-download: ${os_name}:${arch_name}" >&2
      return 1
      ;;
  esac

  cache_root="${XDG_CACHE_HOME:-${HOME}/.cache}"
  cache_dir="${cache_root}/allaganeye/rumdl/v${RUMDL_VERSION}"
  cached_bin="${cache_dir}/${bin_name}"

  if [[ -x "${cached_bin}" ]] && matches_version "${cached_bin}"; then
    printf '%s\n' "${cached_bin}"
    return 0
  fi

  mkdir -p "${cache_dir}"
  (
    tmp_dir="$(mktemp -d)"
    trap 'rm -rf "$tmp_dir"' EXIT
    archive_path="${tmp_dir}/${archive}"
    url="https://github.com/rvben/rumdl/releases/download/v${RUMDL_VERSION}/${archive}"

    curl -fsSL -o "${archive_path}" "${url}"
    actual_sha="$(compute_sha256 "${archive_path}")"
    if [[ "${actual_sha}" != "${expected_sha}" ]]; then
      echo "ERROR: SHA256 mismatch for ${archive}: expected ${expected_sha}, got ${actual_sha}" >&2
      exit 1
    fi

    if [[ "${is_zip}" -eq 1 ]]; then
      unzip -q "${archive_path}" -d "${tmp_dir}"
    else
      tar -xzf "${archive_path}" -C "${tmp_dir}"
    fi

    extracted_bin=""
    if [[ -f "${tmp_dir}/${bin_name}" ]]; then
      extracted_bin="${tmp_dir}/${bin_name}"
    else
      extracted_bin="$(find "${tmp_dir}" -type f -name "${bin_name}" -print | awk 'NR==1{print; exit}')"
    fi
    if [[ -z "${extracted_bin}" || ! -f "${extracted_bin}" ]]; then
      echo "ERROR: ${bin_name} was not found inside ${archive}" >&2
      exit 1
    fi

    staged_bin="${cache_dir}/${bin_name}.tmp.$$"
    cp "${extracted_bin}" "${staged_bin}"
    if [[ "${is_zip}" -eq 0 ]]; then
      chmod +x "${staged_bin}"
    fi
    mv -f "${staged_bin}" "${cached_bin}"
  )

  if ! matches_version "${cached_bin}"; then
    echo "ERROR: downloaded rumdl did not report version ${RUMDL_VERSION}" >&2
    return 1
  fi
  printf '%s\n' "${cached_bin}"
}

RUMDL_BIN="$(resolve_rumdl_bin)"

FIX_MODE=0
TARGETS=()
for arg in "$@"; do
  if [[ "${arg}" == "--fix" ]]; then
    FIX_MODE=1
  else
    TARGETS+=("${arg}")
  fi
done
if [[ ${#TARGETS[@]} -eq 0 ]]; then
  TARGETS=(".")
fi

set +e
if [[ "${FIX_MODE}" -eq 1 ]]; then
  "${RUMDL_BIN}" check --fix "${TARGETS[@]}"
else
  "${RUMDL_BIN}" check "${TARGETS[@]}"
fi
rc=$?
set -e
if [[ "${rc}" -ne 0 ]]; then
  echo "${HINT}" >&2
fi
exit "${rc}"
