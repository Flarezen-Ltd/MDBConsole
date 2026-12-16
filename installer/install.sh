#!/usr/bin/env bash
# MDBConsole installer — MariaDB Management Console (installs the `mdbpanel` service).
#
#   curl -fsSL <release-url>/install.sh | sudo bash
#
# Environment overrides:
#   MDBPANEL_BINARY=/path/to/mdbpanel   install from a local binary instead of downloading
#   MDBPANEL_ADMIN_EMAIL=you@example.com  email the first administrator signs in with (asked for when omitted)
#   MDBPANEL_VERSION=v0.1.0             release to download (default: latest)
#   MDBPANEL_PORT=34567                 panel port (default: random free port 20000-60000)
#   MDBPANEL_REPO=owner/repo            GitHub repo hosting the releases
#   MDBPANEL_TOKEN=ghp_xxx              GitHub token, only for a private mirror of the releases
set -Eeuo pipefail

REPO="${MDBPANEL_REPO:-Flarezen-Ltd/MDBConsole}"
# NOTE: /etc/os-release defines VERSION too, so the release to install must not be called VERSION.
REL_VERSION="${MDBPANEL_VERSION:-latest}"
BIN_PATH="/usr/local/bin/mdbpanel"
CONF_DIR="/etc/mdbpanel"
CONF_FILE="$CONF_DIR/config.toml"
DATA_DIR="/var/lib/mdbpanel"
LOG_DIR="/var/log/mdbpanel"
UNIT_FILE="/etc/systemd/system/mdbpanel.service"

c_reset=$'\e[0m'; c_bold=$'\e[1m'; c_green=$'\e[32m'; c_red=$'\e[31m'; c_cyan=$'\e[36m'; c_yellow=$'\e[33m'
ISSUES_URL="https://github.com/${REPO}/issues/new"
LOG=/var/log/mdbpanel-install.log
{ umask 077; : >"$LOG"; } 2>/dev/null || LOG=/tmp/mdbpanel-install.log
log()   { printf '[%s] %s\n' "$(date -u +%FT%TZ)" "$*" >>"$LOG" 2>/dev/null || true; }
info()  { echo "${c_cyan}==>${c_reset} $*"; log "$*"; }
ok()    { echo "${c_green}✔${c_reset} $*"; log "OK: $*"; }
warn()  { echo "${c_yellow}!${c_reset} $*"; log "WARN: $*"; }
die() {
  log "FAILED: $*"
  echo "${c_red}✘ $*${c_reset}" >&2
  echo >&2
  echo "  The installer log was saved to: ${c_bold}$LOG${c_reset}" >&2
  echo "  Please open an issue and attach it (it contains no passwords):" >&2
  echo "    ${c_bold}$ISSUES_URL${c_reset}" >&2
  echo "  Useful to include: OS ($(. /etc/os-release 2>/dev/null; echo "${PRETTY_NAME:-unknown}")), architecture ($(uname -m)), and the last lines of the log." >&2
  exit 1
}
trap 'die "Installation failed at line $LINENO"' ERR

DOCS_URL="https://mdbconsole.com/docs/"
STEP=0; TOTAL=6
step() { STEP=$((STEP+1)); echo; echo "${c_bold}${c_cyan}[$STEP/$TOTAL]${c_reset} ${c_bold}$*${c_reset}"; }

banner() {
  echo "${c_green}${c_bold}"
  cat <<'ART'
  __  __ ____  ____   ____                      _
 |  \/  |  _ \| __ ) / ___|___  _ __  ___  ___ | | ___
 | |\/| | | | |  _ \| |   / _ \| '_ \/ __|/ _ \| |/ _ \
 | |  | | |_| | |_) | |__| (_) | | | \__ \ (_) | |  __/
 |_|  |_|____/|____/ \____\___/|_| |_|___/\___/|_|\___|
ART
  echo "${c_reset}${c_bold}  MariaDB Management Console${c_reset}   Monitor. Manage. Replicate. Recover."
  echo "  ${DOCS_URL}"
}

# Run a slow command with a live spinner, elapsed time and the last line it printed, so a long
# package install never looks stuck. Output is kept in a log and shown if the command fails.
run_step() {
  local msg=$1; shift
  local log; log="$(mktemp)"
  local start=$SECONDS pid frames='|/-\' i=0 last=""
  "$@" >"$log" 2>&1 &
  pid=$!
  while kill -0 "$pid" 2>/dev/null; do
    last="$(tail -n1 "$log" 2>/dev/null | tr -d '\r' | cut -c1-56)"
    if [[ -t 1 ]]; then
      printf '\r\e[K  %s %s (%ss)  %s%s%s' "${frames:i%4:1}" "$msg" "$((SECONDS-start))" "$c_yellow" "$last" "$c_reset"
      i=$((i+1)); sleep 0.2
    else
      sleep 5; echo "  ... $msg ($((SECONDS-start))s)"
    fi
  done
  local rc=0; wait "$pid" || rc=$?
  { echo "--- $msg (exit $rc) ---"; tail -n 200 "$log"; } >>"$LOG" 2>/dev/null || true
  [[ -t 1 ]] && printf '\r\e[K'
  if [[ $rc -ne 0 ]]; then
    echo "${c_red}  ✘ $msg failed (exit $rc). Last output:${c_reset}" >&2
    tail -n 15 "$log" >&2
    rm -f "$log"; die "Installation stopped."
  fi
  rm -f "$log"
  ok "$msg ($((SECONDS-start))s)"
}

banner

[[ $EUID -eq 0 ]] || die "Please run as root (sudo)."

# ---------------------------------------------------------------- OS detection
[[ -r /etc/os-release ]] || die "Cannot detect OS (/etc/os-release missing)."
. /etc/os-release
OS_ID="${ID:-}"; OS_VER="${VERSION_ID:-}"; OS_MAJOR="${OS_VER%%.*}"
case "$OS_ID" in
  ubuntu)
    FAMILY=debian
    [[ "$OS_VER" =~ ^(22\.04|24\.04|26\.04)$ ]] || warn "Ubuntu $OS_VER is not officially supported (22.04/24.04/26.04)."
    ;;
  almalinux|rocky|rhel)
    FAMILY=rhel
    [[ "$OS_MAJOR" =~ ^(8|9|10)$ ]] || warn "$PRETTY_NAME is not officially supported (8/9/10)."
    ;;
  *) die "Unsupported OS: ${PRETTY_NAME:-$OS_ID}. Supported: Ubuntu, AlmaLinux." ;;
esac
case "$(uname -m)" in
  x86_64|amd64) ARCH=x86_64 ;;
  aarch64|arm64) ARCH=aarch64 ;;
  *) die "Unsupported architecture: $(uname -m)" ;;
esac
command -v systemctl >/dev/null || die "systemd is required."
info "Detected ${PRETTY_NAME} (${ARCH})"
log "installer for release ${REL_VERSION}, kernel $(uname -r), shell ${BASH_VERSION}"

# ---------------------------------------------------------------- packages
step "Installing base packages (can take a minute on a fresh server)"
# A half-finished or cleaned package cache (for example "No such file or directory: …/kernel-core-….rpm")
# is a common cause of failures on fresh servers, so retry once after cleaning it.
install_deb_pkgs() {
  apt-get install -y -qq curl ca-certificates gnupg ufw iproute2 \
    || { echo "Retrying after refreshing package lists…"; apt-get clean; apt-get update -qq; apt-get install -y -qq curl ca-certificates gnupg ufw iproute2; }
}
install_rhel_pkgs() {
  dnf install -y curl ca-certificates firewalld iproute policycoreutils-python-utils \
    || { echo "Retrying after cleaning the dnf cache…"; dnf clean all; rm -rf /var/cache/dnf/*; dnf install -y curl ca-certificates firewalld iproute policycoreutils-python-utils; }
}
if [[ $FAMILY == debian ]]; then
  export DEBIAN_FRONTEND=noninteractive
  run_step "Refreshing package lists" apt-get update -qq
  run_step "Installing curl, ufw and friends" install_deb_pkgs
else
  run_step "Installing curl, firewalld and friends" install_rhel_pkgs
fi

# ---------------------------------------------------------------- binary
step "Getting MDBConsole"
if [[ -n "${MDBPANEL_BINARY:-}" ]]; then
  [[ -f "$MDBPANEL_BINARY" ]] || die "MDBPANEL_BINARY not found: $MDBPANEL_BINARY"
  install -m 0755 "$MDBPANEL_BINARY" "$BIN_PATH"
else
  NAME="mdbpanel-$ARCH-linux"
  TMP="$(mktemp -d)"
  if [[ -n "${MDBPANEL_TOKEN:-}" ]]; then
    # Private repository: resolve asset ids through the API.
    command -v python3 >/dev/null || die "python3 is required when MDBPANEL_TOKEN is set."
    if [[ $REL_VERSION == latest ]]; then REL_URL="https://api.github.com/repos/$REPO/releases/latest"
    else REL_URL="https://api.github.com/repos/$REPO/releases/tags/$REL_VERSION"; fi
    info "Fetching release metadata ($REPO)"
    curl -fsSL -H "Authorization: Bearer $MDBPANEL_TOKEN" -H "Accept: application/vnd.github+json" "$REL_URL" -o "$TMP/release.json"
    asset_url() { python3 -c 'import json,sys; n=sys.argv[2]; print(next(a["url"] for a in json.load(open(sys.argv[1]))["assets"] if a["name"]==n))' "$TMP/release.json" "$1"; }
    for f in "$NAME" "$NAME.sha256"; do
      curl -fsSL -H "Authorization: Bearer $MDBPANEL_TOKEN" -H "Accept: application/octet-stream" "$(asset_url "$f")" -o "$TMP/$f"
    done
    mv "$TMP/$NAME" "$TMP/mdbpanel"; mv "$TMP/$NAME.sha256" "$TMP/mdbpanel.sha256"
  else
    if [[ $REL_VERSION == latest ]]; then
      URL="https://github.com/$REPO/releases/latest/download/$NAME"
    else
      URL="https://github.com/$REPO/releases/download/$REL_VERSION/$NAME"
    fi
    run_step "Downloading MDBConsole ($REL_VERSION, $ARCH)" curl -fsSL "$URL" -o "$TMP/mdbpanel"
    curl -fsSL "$URL.sha256" -o "$TMP/mdbpanel.sha256"
  fi
  (cd "$TMP" && echo "$(cut -d' ' -f1 mdbpanel.sha256)  mdbpanel" | sha256sum -c --quiet) || die "Checksum mismatch"
  install -m 0755 "$TMP/mdbpanel" "$BIN_PATH"
  rm -rf "$TMP"
fi
ok "Installed $("$BIN_PATH" --version)"

# ---------------------------------------------------------------- port
port_in_use() { ss -Htln "sport = :$1" | grep -q .; }
if [[ -f $CONF_FILE ]]; then
  PORT="$(sed -nE 's/^port *= *([0-9]+).*/\1/p' "$CONF_FILE" | head -1)"
  info "Existing installation found, keeping port $PORT"
elif [[ -n "${MDBPANEL_PORT:-}" ]]; then
  PORT="$MDBPANEL_PORT"
  port_in_use "$PORT" && die "Port $PORT is already in use."
else
  for _ in $(seq 1 50); do
    PORT=$(( 20000 + RANDOM % 40000 ))
    port_in_use "$PORT" || break
  done
fi

# ---------------------------------------------------------------- init
step "Setting up the panel"
mkdir -p "$CONF_DIR" "$DATA_DIR" "$LOG_DIR"
chmod 700 "$CONF_DIR" "$DATA_DIR"
EMAIL_RE='^[^[:space:]@,;<>"]+@[^[:space:]@,;<>"]+\.[^[:space:]@,;<>"]+$'
ADMIN_EMAIL="${MDBPANEL_ADMIN_EMAIL:-}"
if [[ ! -f $CONF_FILE && -z $ADMIN_EMAIL && -r /dev/tty ]]; then
  # `curl | bash` has no stdin, so ask on the terminal.
  for _ in 1 2 3; do
    read -r -p "Email address for the first administrator (you sign in with it): " ADMIN_EMAIL </dev/tty || true
    [[ $ADMIN_EMAIL =~ $EMAIL_RE ]] && break
    warn "That does not look like an email address."; ADMIN_EMAIL=""
  done
fi
if [[ -n $ADMIN_EMAIL && ! $ADMIN_EMAIL =~ $EMAIL_RE ]]; then die "MDBPANEL_ADMIN_EMAIL is not a valid email address."; fi
INIT_ARGS=(--port "$PORT" --data-dir "$DATA_DIR" --json)
[[ -n $ADMIN_EMAIL ]] && INIT_ARGS+=(--email "$ADMIN_EMAIL")
INIT_JSON="$("$BIN_PATH" --config "$CONF_FILE" init "${INIT_ARGS[@]}")"
ADMIN_USER="$(sed -nE 's/.*"username":"([^"]*)".*/\1/p' <<<"$INIT_JSON")"
ADMIN_PASS="$(sed -nE 's/.*"password":"([^"]*)".*/\1/p' <<<"$INIT_JSON")"
ok "Panel initialised"

# ---------------------------------------------------------------- firewall
step "Configuring the firewall"
detect_ssh_ports() {
  local p
  p="$(ss -Htlnp 2>/dev/null | awk '/"sshd"/ {n=split($4,a,":"); print a[n]}' | sort -u)"
  [[ -z $p ]] && p="$(sshd -T 2>/dev/null | awk '/^port /{print $2}' | sort -u)"
  [[ -z $p ]] && p=22
  echo "$p"
}
SSH_PORTS="$(detect_ssh_ports)"
info "Configuring firewall (SSH: $(echo $SSH_PORTS | tr '\n' ' '), panel: $PORT)"
if [[ $FAMILY == debian ]]; then
  for p in $SSH_PORTS; do ufw allow "$p/tcp" comment 'SSH' >/dev/null; done
  ufw allow "$PORT/tcp" comment 'mdbpanel' >/dev/null
  ufw default deny incoming >/dev/null
  ufw default allow outgoing >/dev/null
  ufw --force enable >/dev/null
else
  systemctl enable --now firewalld >/dev/null 2>&1
  for p in $SSH_PORTS; do firewall-cmd --permanent --add-port="$p/tcp" >/dev/null; done
  firewall-cmd --permanent --add-port="$PORT/tcp" >/dev/null
  firewall-cmd --reload >/dev/null
  if command -v semanage >/dev/null && [[ "$(getenforce 2>/dev/null)" != Disabled ]]; then
    semanage port -a -t http_port_t -p tcp "$PORT" 2>/dev/null || semanage port -m -t http_port_t -p tcp "$PORT" 2>/dev/null || true
  fi
fi
ok "Firewall active"

# ---------------------------------------------------------------- systemd
step "Starting the service"
cat >"$UNIT_FILE" <<UNIT
[Unit]
Description=MDBConsole - MariaDB Management Console (mdbpanel)
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
ExecStart=$BIN_PATH --config $CONF_FILE serve
Restart=always
RestartSec=3
LimitNOFILE=65536
Environment=RUST_LOG=mdbpanel=info,tower_http=warn

[Install]
WantedBy=multi-user.target
UNIT
systemctl daemon-reload
systemctl enable mdbpanel >/dev/null 2>&1
systemctl restart mdbpanel

wait_healthy() {
  for _ in $(seq 1 30); do
    curl -fsk "https://127.0.0.1:$PORT/api/health" >/dev/null 2>&1 && return 0
    sleep 1
  done
  echo "Panel did not start. Check: journalctl -u mdbpanel"
  return 1
}
run_step "Waiting for the panel to come up" wait_healthy || true
curl -fsk "https://127.0.0.1:$PORT/api/health" >/dev/null 2>&1 || die "Panel did not start. Check: journalctl -u mdbpanel"
ok "mdbpanel service is running"

# ---------------------------------------------------------------- summary
step "Done"
PUBLIC_IP="$(curl -fs4 --max-time 5 https://api.ipify.org 2>/dev/null || true)"
[[ -z $PUBLIC_IP ]] && PUBLIC_IP="$(ip -4 route get 1.1.1.1 2>/dev/null | awk '{for(i=1;i<=NF;i++) if($i=="src") print $(i+1)}')"

echo
echo "${c_bold}${c_green}  MDBConsole installed successfully!${c_reset}"
echo "  ──────────────────────────────────────────────"
echo "  Panel URL : ${c_bold}https://${PUBLIC_IP}:${PORT}${c_reset}"
if [[ -n $ADMIN_PASS ]]; then
  if [[ $ADMIN_USER == *@* ]]; then
    echo "  Email     : ${c_bold}${ADMIN_USER}${c_reset}"
  else
    echo "  Login     : ${c_bold}${ADMIN_USER}${c_reset}  (you will be asked to add your email after signing in)"
  fi
  echo "  Password  : ${c_bold}${ADMIN_PASS}${c_reset}"
else
  echo "  Login     : existing credentials (reset with: mdbpanel reset-password)"
fi
echo "  ──────────────────────────────────────────────"
echo "  Docs      : ${c_bold}${DOCS_URL}${c_reset}"
echo "  Lost access?  ${DOCS_URL}cli/#reset-password"
echo "  Next      : sign in, then open MariaDB Server to install MariaDB."
echo "  ──────────────────────────────────────────────"
echo "  Monitor. Manage. Replicate. Recover."
echo "  The certificate is self-signed; your browser will ask you to accept it."
[[ -n $ADMIN_PASS ]] && echo "  Save these credentials now — the password is not shown again."
echo
