#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
prod_host="${GATEY_PROD_HOST:-$(sed -n 's/^GATEY_PROD_HOST=//p' "$repo_root/.env" 2>/dev/null | tail -n 1 || true)}"
if [[ -z "$prod_host" ]]; then
  echo "Set GATEY_PROD_HOST (for example root@gatey.example.lan) in .env or the environment." >&2
  exit 1
fi

target_triple="${GATEY_LINUX_TARGET:-x86_64-unknown-linux-musl}"
bin_path="$repo_root/target/$target_triple/release/gatey"

echo "1. Building embedded Vite SPA…"
npm --prefix "$repo_root/web" ci --no-audit --no-fund
npm --prefix "$repo_root/web" run build

echo "2. Building static Linux x86_64 binary ($target_triple)…"
if command -v cargo-zigbuild >/dev/null 2>&1; then
  cargo zigbuild --release --target "$target_triple"
else
  cargo build --release --target "$target_triple"
fi

if [[ ! -f "$bin_path" ]]; then
  echo "Expected binary at $bin_path was not produced." >&2
  exit 1
fi

remote_tmp="/tmp/gatey.new.$$"
echo "3. Uploading single binary to $prod_host…"
scp "$bin_path" "$prod_host:$remote_tmp"

ssh "$prod_host" bash -s -- "$remote_tmp" <<'REMOTE'
set -euo pipefail
remote_tmp="$1"
install_bin="/opt/gatey/gatey"
backup_bin="/opt/gatey/gatey.prev"
db="/var/lib/gatey/gatey.sqlite"
backup_dir="/var/lib/gatey/backups"

install -d -o gatey -g gatey -m 755 /opt/gatey
install -d -o gatey -g gatey -m 700 "$backup_dir"
backup_db="$backup_dir/gatey-$(date -u +%Y%m%dT%H%M%SZ).sqlite"

rollback() {
  echo "Health check failed; rolling back binary and database…" >&2
  systemctl stop gatey.service || true
  if [[ -f "$backup_bin" ]]; then mv -f "$backup_bin" "$install_bin"; fi
  if [[ -f "$backup_db" ]]; then runuser -u gatey -- sqlite3 "$backup_db" ".restore '$db'"; fi
  systemctl start gatey.service || true
}

systemctl stop gatey.service || true
if [[ -f "$db" ]]; then
  runuser -u gatey -- sqlite3 "$db" ".backup '$backup_db'"
  chmod 600 "$backup_db"
  echo "Database backup: $backup_db"
fi

if [[ -f "$install_bin" ]]; then cp -f "$install_bin" "$backup_bin"; fi
install -o gatey -g gatey -m 755 "$remote_tmp" "$install_bin"
rm -f "$remote_tmp"

# Disable legacy v1 systemd timers if still present
systemctl disable --now gatey-party-scheduler.timer gatey-access-history-scheduler.timer 2>/dev/null || true

systemctl start gatey.service
healthy=0
for _ in {1..15}; do
  if curl --fail --silent http://127.0.0.1:3002/healthz >/dev/null || curl --fail --silent http://127.0.0.1:3000/healthz >/dev/null; then
    healthy=1
    break
  fi
  sleep 1
done

if [[ "$healthy" -ne 1 ]]; then
  rollback
  journalctl -u gatey.service -n 50 --no-pager >&2
  exit 1
fi

rm -f "$backup_bin"
echo "Gatey v2 deployed and healthy."
REMOTE
