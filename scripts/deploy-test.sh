#!/usr/bin/env bash
# Build and deploy to the test server.
#   TEST_HOST=root@1.2.3.4 scripts/deploy-test.sh [--skip-build]
# First run performs a full install; later runs just swap the binary.
set -Eeuo pipefail
cd "$(dirname "$0")/.."
HOST="${TEST_HOST:?set TEST_HOST=root@<ip>}"
KEY="${TEST_KEY:-$HOME/.ssh/mariadb_panel_test}"
SSH=(ssh -i "$KEY" -o StrictHostKeyChecking=accept-new "$HOST")

[[ "${1:-}" == "--skip-build" ]] || scripts/build.sh x86_64

echo "==> Uploading"
scp -i "$KEY" -q dist/mdbpanel-x86_64-linux dist/install.sh "$HOST:/tmp/"

if "${SSH[@]}" 'test -f /etc/mdbpanel/config.toml'; then
  echo "==> Updating binary"
  "${SSH[@]}" 'install -m 0755 /tmp/mdbpanel-x86_64-linux /usr/local/bin/mdbpanel && systemctl restart mdbpanel && sleep 1 && systemctl is-active mdbpanel'
else
  echo "==> Fresh install"
  "${SSH[@]}" 'MDBPANEL_BINARY=/tmp/mdbpanel-x86_64-linux bash /tmp/install.sh'
fi
