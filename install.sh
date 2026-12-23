#!/usr/bin/env bash
# Installs opal into ~/.opal/bin and adds it to PATH.
#
# opalx.dev/install.sh redirects to this file on master (website/vercel.json),
# so the raw.githubusercontent.com URL keeps working too:
#   curl -fsSL https://opalx.dev/install.sh | bash
#
# Pin a version instead of the latest release. The variable goes on bash, the
# command that reads it; in front of curl it would be ignored:
#   curl -fsSL https://opalx.dev/install.sh | OPAL_VERSION=v0.3.1 bash
#
# v1 targets macOS, Linux, and WSL2 only (WSL2 reports as Linux via uname,
# so the linux-x64/linux-arm64 assets cover it directly). Native Windows is
# a v2 target and is not built here.

set -euo pipefail

REPO="saintparish4/opal"
BIN_NAME="opal"
INSTALL_DIR="${OPAL_INSTALL_DIR:-$HOME/.opal/bin}"
VERSION="${OPAL_VERSION:-latest}"
# Set by main(), read by the EXIT trap; declared here (rather than left to
# spring into existence on first assignment) so the trap's `rm` is always
# defined under `set -u`, even if the script dies before main() gets to it.
tmp=""
staged=""

log() { printf 'opal: %s\n' "$1"; }
die() {
  printf 'opal: error: %s\n' "$1" >&2
  exit 1
}

detect_asset() {
  local os arch
  case "$(uname -s)" in
    Linux) os=linux ;;
    Darwin) os=macos ;;
    *) die "unsupported OS: $(uname -s). opal v1 supports macOS, Linux, and WSL2 only — see https://github.com/${REPO}#install" ;;
  esac
  case "$(uname -m)" in
    x86_64 | amd64) arch=x64 ;;
    aarch64 | arm64) arch=arm64 ;;
    *) die "unsupported architecture: $(uname -m)" ;;
  esac
  printf '%s-%s' "$os" "$arch"
}

release_url() {
  local file="$1"
  if [ "$VERSION" = "latest" ]; then
    printf 'https://github.com/%s/releases/latest/download/%s' "$REPO" "$file"
  else
    printf 'https://github.com/%s/releases/download/%s/%s' "$REPO" "$VERSION" "$file"
  fi
}

# A release can go out without a platform: Apple Silicon's build waits on
# machines GitHub has been short of. Names the newest release that has one,
# read from the archive's URL in GitHub's list, where a pre-release's tag has
# a hyphen.
die_not_built() {
  local asset="$1" archive="$2" last
  last="$(curl -fsSL "https://api.github.com/repos/${REPO}/releases?per_page=50" 2>/dev/null |
    grep -o "/releases/download/v[0-9.]*/${archive}\"" | sed -n '1s|.*/\(v[0-9.]*\)/.*|\1|p' || true)"
  if [ -n "$last" ]; then
    die "this release (${VERSION}) has no build for ${asset}. The newest that does is ${last}:
  curl -fsSL https://opalx.dev/install.sh | OPAL_VERSION=${last} bash"
  fi
  die "this release (${VERSION}) has no build for ${asset}. See https://github.com/${REPO}/releases for one that does"
}

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  else
    die "neither sha256sum nor shasum is available — cannot verify the download"
  fi
}

host_libc() {
  local version
  if version="$(getconf GNU_LIBC_VERSION 2>/dev/null)"; then
    printf '%s' "$version"
    return 0
  fi
  # musl's ldd prints its banner and exits 1, so the status says nothing.
  case "$(ldd --version 2>&1 || true)" in
    *musl*) printf 'musl' ;;
  esac
}

# Running the binary is the only check that can't drift from what a release
# actually needs: the Linux assets link against glibc, and on an older glibc
# or on musl the loader rejects them. A version floor written here would go
# stale the first time the release build image changes.
check_runs() {
  local bin="$1" output libc hint=""
  if output="$("$bin" --version 2>&1)"; then
    printf '%s' "$output"
    return 0
  fi
  if [ "$(uname -s)" = "Linux" ]; then
    libc="$(host_libc)"
    hint="
This system has ${libc:-an unrecognized libc}. The Linux binaries need a recent glibc and don't run on musl."
  fi
  die "the downloaded ${BIN_NAME} doesn't run on this system, so nothing was installed:
$(printf '%s\n' "$output" | sed 's/^/  /')${hint}
See https://github.com/${REPO}#install"
}

add_to_path() {
  local rc marker line
  marker="# added by opal's install.sh"
  line="export PATH=\"$INSTALL_DIR:\$PATH\""

  case "${SHELL:-}" in
    */zsh) rc="$HOME/.zshrc" ;;
    */bash) rc="$HOME/.bashrc" ;;
    *) rc="$HOME/.profile" ;;
  esac

  if [ -f "$rc" ] && grep -qF "$marker" "$rc" 2>/dev/null; then
    return 0
  fi
  {
    printf '\n%s\n%s\n' "$marker" "$line"
  } >>"$rc"
  log "added $INSTALL_DIR to PATH in $rc"
}

main() {
  local asset archive smaller sum expected actual version

  asset="$(detect_asset)"
  archive="${BIN_NAME}-${asset}.tar.gz"

  # Script-scoped, not local: the EXIT trap fires after main() returns, once
  # bash has already discarded any local variables, so a local tmp here would
  # be unbound by the time the trap tries to read it.
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp" "$staged"' EXIT

  curl -fsSL "$(release_url "SHA256SUMS")" -o "$tmp/SHA256SUMS" ||
    die "download failed — is ${VERSION} a real release? https://github.com/${REPO}/releases"
  # `|| true`: a platform that isn't listed is no match, which is an answer
  # and not a failure for `set -e` to stop at.
  expected="$(grep -F "  ${archive}" "$tmp/SHA256SUMS" | awk '{print $1}' || true)"
  [ -n "$expected" ] || die_not_built "$asset" "$archive"
  # The same files, a third smaller. Releases up to 0.5.0 don't have one, and
  # not every system has xz.
  if command -v xz >/dev/null 2>&1; then
    smaller="${BIN_NAME}-${asset}.tar.xz"
    sum="$(grep -F "  ${smaller}" "$tmp/SHA256SUMS" | awk '{print $1}' || true)"
    if [ -n "$sum" ]; then
      archive="$smaller"
      expected="$sum"
    fi
  fi
  log "downloading ${archive} (${VERSION})"
  curl -fsSL "$(release_url "$archive")" -o "$tmp/$archive" ||
    die "downloading ${archive} failed"
  actual="$(sha256_of "$tmp/$archive")"
  [ "$expected" = "$actual" ] ||
    die "checksum mismatch for ${archive}: expected ${expected}, got ${actual}"
  log "checksum verified"

  mkdir -p "$INSTALL_DIR"
  case "$archive" in
    *.xz) xz -dc "$tmp/$archive" | tar -xf - -C "$tmp" ;;
    *) tar -xzf "$tmp/$archive" -C "$tmp" ;;
  esac
  # Staged beside its destination, not run from $tmp: /tmp is often mounted
  # noexec, and a rename within one directory replaces an existing opal
  # only once the new one has been shown to start.
  staged="$INSTALL_DIR/.$BIN_NAME.new.$$"
  install -m 755 "$tmp/$BIN_NAME" "$staged"
  version="$(check_runs "$staged")"
  mv -f "$staged" "$INSTALL_DIR/$BIN_NAME"

  add_to_path

  log "installed to $INSTALL_DIR/$BIN_NAME"
  log "$version"
  log "open a new shell, or run: export PATH=\"$INSTALL_DIR:\$PATH\""
}

main "$@"
