#!/usr/bin/env bash
# Replace the local development database with a consistent copy of production.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

# Production settings are kept in the local, gitignored .env rather than here.
setting() {
  local name="$1"
  printf '%s' "${!name:-$(sed -n "s/^${name}=//p" "$repo_root/.env" 2>/dev/null | tail -n 1 || true)}"
}

prod_host="$(setting GATEY_PROD_HOST)"
prod_container="$(setting GATEY_PROD_CONTAINER)"
if [[ -z "$prod_host" ]]; then
  echo "Set GATEY_PROD_HOST (for example root@gatey.example.lan) in .env or the environment." >&2
  exit 1
fi

# With GATEY_PROD_CONTAINER set, Gatey runs in that Incus container on the SSH host.
remote_shell="bash -s"
if [[ -n "$prod_container" ]]; then
  remote_shell="incus exec $(printf '%q' "$prod_container") -- bash -s"
fi

local_backup="$(mktemp "${TMPDIR:-/tmp}/gatey-local-sync.XXXXXX")"
trap 'rm -f "$local_backup"' EXIT

echo "Copying the database from ${prod_host}${prod_container:+ (container ${prod_container})}…"
ssh "$prod_host" "$remote_shell" >"$local_backup" <<'REMOTE'
set -euo pipefail
backup="$(mktemp /tmp/gatey-local-sync.XXXXXX)"
trap 'rm -f "$backup"' EXIT
sqlite3 /var/lib/gatey/gatey.sqlite ".backup '$backup'" >&2
cat "$backup"
REMOTE

if [[ ! -s "$local_backup" || "$(sqlite3 "$local_backup" 'PRAGMA integrity_check;')" != "ok" ]]; then
  echo "Downloaded database is empty or failed SQLite integrity_check." >&2
  exit 1
fi

mkdir -p "$repo_root/data"
sqlite3 "$local_backup" ".backup '$repo_root/data/gatey.sqlite'"
echo "Local Gatey database synchronized from production. Restart Gatey if it is already running."
