#!/usr/bin/env bash
# hypr-computer one-command installer.
#
#   curl -fsSL malik-na.github.io/hypr-computer | bash
#
# It downloads the release's binaries for this machine (no Rust toolchain, no
# Python), puts them in ~/.local/lib/hypr-computer, enables the systemd user
# socket that starts the daemon on an agent's first connection, runs the
# self-check, links ~/.local/bin/hypr-computer, and registers the shim with
# your agents. It uses no sudo.
#
# Options (pass after `bash -s --`):
#   --yes            don't ask for confirmation (for agents / unattended use)
#   --dry-run        print what would happen, change nothing
#   --no-system      accepted for older installers; this one changes no system package
#   --clients=LIST   comma list of clients to register: claude,codex,opencode,gemini,cursor
#                    default: each of those whose config folder exists; "none" to skip
#   --ref=TAG        install this release instead of the latest
#   --update         update an existing install (what `hypr-computer update` runs):
#                    implies --yes and --clients=none
set -euo pipefail

# Everything runs inside main(): bash reads a script lazily, and an update
# rewrites this very file, so it must be fully parsed before anything runs.
main() {
RELEASES="${HYPR_COMPUTER_RELEASES:-https://github.com/malik-na/hypr-computer/releases}"
DOCS="https://github.com/malik-na/hypr-computer/blob/main/docs/clients.md"
LIB="$HOME/.local/lib/hypr-computer"
UNITS="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
BIN="$HOME/.local/bin"
BINARIES=(hypr-computer hypr-computer-daemon hypr-computer-shim hypr-computer-screen)
YES=0 DRY=0 CLIENTS="auto" UPDATE=0 REF=""
for arg in "$@"; do
  case "$arg" in
    --yes|-y) YES=1 ;;
    --dry-run) DRY=1 ;;
    --no-system) ;;
    --clients=*) CLIENTS="${arg#*=}" ;;
    --update) UPDATE=1 YES=1 ;;
    --ref=*) REF="${arg#*=}" ;;
    # From a v0.8 installer handing over.
    --dir=*|--from=*) ;;
    -h|--help) sed -n '2,/^[^#]/s/^# \{0,1\}//p' "$0" 2>/dev/null || echo "see $RELEASES"; exit 0 ;;
    *) echo "unknown option: $arg" >&2; exit 2 ;;
  esac
done
[ "$UPDATE" = 1 ] && [ "$CLIENTS" = auto ] && CLIENTS=none

step() { printf '\n\033[1;34m==>\033[0m \033[1m%s\033[0m\n' "$*"; }
info() { printf '    %s\n' "$*"; }
warn() { printf '    \033[33m%s\033[0m\n' "$*"; }
die()  { printf '\033[31merror:\033[0m %s\n' "$*" >&2; exit 1; }

case "${HOME:-}" in /*) ;; *) die "HOME isn't set to an absolute path" ;; esac
[ "$(id -u)" != 0 ] || die "run it as yourself, not as root: it installs for your user only"
export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"

step "Checking this machine"
ARCH=$(uname -m)
case "$ARCH" in x86_64|aarch64) ;; *) die "there are no hypr-computer binaries for $ARCH (only x86_64 and aarch64)" ;; esac
info "Linux on $ARCH"
if ver=$(hyprctl version 2>/dev/null | sed -n 's/^Hyprland \([0-9.]*\).*/\1/p' | head -1) && [ -n "$ver" ]; then
  info "Hyprland $ver"
else
  warn "Hyprland isn't reachable from here: agents still get their own screens, but you can watch them live only in Hyprland"
fi
command -v curl >/dev/null || die "curl is needed to download the release"
command -v systemctl >/dev/null || die "hypr-computer's daemon starts through your systemd user manager, and systemctl isn't here"

detect() {
  local found=()
  { [ -f "$HOME/.claude.json" ] || [ -d "$HOME/.claude" ]; } && found+=(claude)
  [ -d "${CODEX_HOME:-$HOME/.codex}" ] && found+=(codex)
  [ -d "${XDG_CONFIG_HOME:-$HOME/.config}/opencode" ] && found+=(opencode)
  [ -d "$HOME/.gemini" ] && found+=(gemini)
  [ -d "$HOME/.cursor" ] && found+=(cursor)
  (IFS=,; echo "${found[*]:-}")
}
[ "$CLIENTS" = "auto" ] && CLIENTS=$(detect)
[ "$CLIENTS" = "none" ] && CLIENTS=""

ASSET="hypr-computer-linux-$ARCH.tar.gz"
if [ -n "$REF" ]; then URL="$RELEASES/download/$REF/$ASSET"; else URL="$RELEASES/latest/download/$ASSET"; fi

printf '\n\033[1m%s\033[0m\n' "hypr-computer will:"
info "1. download ${REF:-the latest release} for $ARCH into $LIB"
info "2. enable the systemd user socket hypr-computer.socket (no sudo)"
info "3. run a self-check (it clicks nothing and types no text)"
info "4. register the MCP server with: ${CLIENTS:-no clients}"
if [ "$DRY" = 1 ]; then info "[dry-run] nothing was changed"; exit 0; fi
if [ "$YES" = 0 ]; then
  [ -r /dev/tty ] || die "no terminal to confirm on; re-run with --yes"
  printf '\nContinue? [Y/n] '; read -r ans </dev/tty || ans=n
  case "${ans:-y}" in y|Y|yes) ;; *) echo "aborted"; exit 1 ;; esac
fi

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

step "Downloading ${REF:-the latest release}"
curl -fsSL "$URL" -o "$TMP/$ASSET" || die "can't download $URL"
mkdir "$TMP/new"
tar xzf "$TMP/$ASSET" -C "$TMP/new" || die "$ASSET isn't a release archive"
for f in "${BINARIES[@]}" install.sh; do
  [ -f "$TMP/new/$f" ] || die "$ASSET has no $f; please report it at https://github.com/malik-na/hypr-computer/issues"
done
info "$("$TMP/new/hypr-computer" version 2>/dev/null || echo "an unknown version") for $ARCH"

step "Installing in $LIB"
install_files "$TMP/new"
install_units

step "Self-check"
if ! "$LIB/hypr-computer" check | sed 's/^/    /'; then
  die "self-check failed. Fix the FAIL lines above, then re-run the install."
fi

step "The hypr-computer command"
mkdir -p "$BIN"
ln -sfn "$LIB/hypr-computer" "$BIN/hypr-computer"
info "$BIN/hypr-computer (update, check, watch, stop, resume, take, give, allow, profile, log, version)"
case ":$PATH:" in *":$BIN:"*) ;; *) warn "$BIN is not on your PATH; add it to use the command" ;; esac

FAILED=()
if [ -n "$CLIENTS" ]; then
  IFS=, read -r -a list <<<"$CLIENTS"
  for c in "${list[@]}"; do
    step "Registering with $c"
    register "$c" || { warn "could not register with $c; add the snippet from $DOCS by hand"; FAILED+=("$c"); }
  done
fi

# Claude Code plugin installs keep their own copy; bring it up to date too.
if agent claude plugin list 2>/dev/null | grep -q "hypr-computer@hypr-computer"; then
  step "Claude Code plugin"
  agent claude plugin marketplace update hypr-computer >/dev/null || warn "can't update the hypr-computer marketplace"
  agent claude plugin update hypr-computer@hypr-computer | sed 's/^/    /' || warn "can't update the Claude Code plugin"
fi

step "Done"
info "hypr-computer $("$LIB/hypr-computer" version) in $LIB. Update any time with: hypr-computer update"
[ -n "$CLIENTS" ] && info "Restart ${CLIENTS//,/, } to load the hypr-computer tools."
[ "${#FAILED[@]}" -gt 0 ] && warn "Needs manual setup: ${FAILED[*]}"
info "Other clients (VS Code, Zed, Goose, Cline, Windsurf): $DOCS"
}

# Puts the release in `$1` in $LIB: each file through a temp file and a
# rename, so a running daemon keeps its old binary and nothing is half written.
install_files() {
  local from=$1 f mode tmp
  mkdir -p "$LIB"
  for f in "${BINARIES[@]}" install.sh; do
    mode=0755; [ "$f" = install.sh ] && mode=0644
    if [ -f "$LIB/$f" ] && cmp -s "$from/$f" "$LIB/$f"; then chmod "$mode" "$LIB/$f"; continue; fi
    tmp=$(mktemp "$LIB/.$f.XXXXXX")
    cp "$from/$f" "$tmp" && chmod "$mode" "$tmp" && mv -f "$tmp" "$LIB/$f"
  done
  info "${BINARIES[*]} and install.sh"
}

SOCKET_UNIT='[Unit]
Description=hypr-computer daemon socket
Documentation=https://github.com/malik-na/hypr-computer

[Socket]
ListenStream=%t/hypr-computer/daemon.sock
SocketMode=0600
DirectoryMode=0700
RemoveOnStop=yes

[Install]
WantedBy=sockets.target
'

# Started only by the socket, on the first agent connection. It ends with the
# graphical session, so the next one starts with that session's environment.
SERVICE_UNIT='[Unit]
Description=hypr-computer daemon
Documentation=https://github.com/malik-na/hypr-computer
PartOf=graphical-session.target

[Service]
ExecStart=%h/.local/lib/hypr-computer/hypr-computer-daemon
Restart=on-failure
'

# Writes the units and enables the socket. The service is the socket's to start.
install_units() {
  mkdir -p "$UNITS"
  printf '%s' "$SOCKET_UNIT" > "$UNITS/hypr-computer.socket"
  printf '%s' "$SERVICE_UNIT" > "$UNITS/hypr-computer.service"
  systemctl --user daemon-reload || die "can't reach your systemd user manager (systemctl --user)"
  systemctl --user enable --now hypr-computer.socket || die "can't enable and start hypr-computer.socket"
  info "hypr-computer.socket listens; the daemon starts on the first agent connection"
}

# A mise "lazy" shim on PATH downloads the whole agent the moment it runs, so
# agent CLIs run only through agent(), which checks with `mise which` first.
has_agent() {
  local p; p=$(command -v "$1") || return 1
  case "$p" in
    */mise/shims/*) mise which "$1" >/dev/null 2>&1 ;;
    *) return 0 ;;
  esac
}
agent() { has_agent "$1" || return 127; "$@"; }

SHIM_OF() { printf '%s' "$LIB/hypr-computer-shim"; }

register() {
  case "$1" in
    claude)
      has_agent claude || { warn "claude is not installed; skipped (install it, then re-run this command)"; return 0; }
      # Re-adding is the one way the CLI offers to change a server, and it
      # never connects to it (`mcp list` and `get` would start a session).
      agent claude mcp remove --scope user hypr-computer >/dev/null 2>&1 || true
      agent claude mcp add --scope user hypr-computer -- "$(SHIM_OF)" | sed 's/^/    /' ;;
    codex|opencode|gemini|cursor) "$LIB/hypr-computer" register "$1" 2>&1 | sed 's/^/    /' ;;
    *) warn "unknown client '$1'"; return 1 ;;
  esac
}

main "$@"
exit
