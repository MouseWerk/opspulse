#!/usr/bin/env bash
# Oberflächentests gegen eine frische lokale Instanz mit Fake-Agent und Podman-Attrappe.
#
#   tools/e2e/run.sh                 alle Specs (Layout, Überlagerungen, axe, Pixel, ...)
#   tools/e2e/run.sh e2e/a11y.spec.ts --project ...   Argumente gehen an Playwright
#   UPDATE_SNAPSHOTS=1 tools/e2e/run.sh e2e/visual.spec.ts   Baselines neu schreiben
#   SKIP_BUILD=1 tools/e2e/run.sh    ohne Neubau von Frontend und Rust
#
# Ändert nichts am Host: der Fake-Agent liefert feste Daten und lehnt jede verändernde Anfrage
# ab, Server und Datenbank leben in einem temporären Verzeichnis und werden danach gelöscht.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

PORT="${OPSPULSE_E2E_PORT:-7499}"
DOCKER_PORT="${OPSPULSE_E2E_DOCKER_PORT:-2399}"
STATE="frontend/e2e/.state"
# Kurzer, relativer Pfad: Unix-Sockets vertragen nur gut 100 Zeichen.
SOCK="$STATE/e2e-agent.sock"
DATA="$(mktemp -d)"
PASS_INIT="init-$(openssl rand -hex 12)"
PASS="e2e-$(openssl rand -hex 12)"
mkdir -p "$STATE"

pids=()
cleanup() {
  for p in "${pids[@]:-}"; do [ -n "$p" ] && kill "$p" 2>/dev/null || true; done
  wait 2>/dev/null || true
  rm -rf "$DATA" "$SOCK"
}
trap cleanup EXIT INT TERM

if [ -z "${SKIP_BUILD:-}" ]; then
  echo "== Frontend bauen"
  (cd frontend && { [ -d node_modules ] || npm ci --no-audit --no-fund; } && npm run build >/dev/null)
  echo "== Server und Fake-Agent bauen"
  cargo build -q -p opspulse-server -p opspulse-fake-agent
fi

echo "== Fake-Agent starten"
./target/debug/opspulse-fake-agent --socket "$SOCK" --docker-listen "127.0.0.1:$DOCKER_PORT" >"$STATE/fake-agent.log" 2>&1 &
pids+=($!)

echo "== Server starten (Port $PORT)"
OPSPULSE_LISTEN="127.0.0.1:$PORT" \
OPSPULSE_DATA_DIR="$DATA" \
OPSPULSE_AGENT_SOCKET="$SOCK" \
OPSPULSE_PODMAN_SOCKET="tcp://127.0.0.1:$DOCKER_PORT" \
OPSPULSE_SECRET_KEY="$(openssl rand -base64 32)" \
OPSPULSE_COOKIE_SECURE=false \
OPSPULSE_ADMIN_USERNAME=admin \
OPSPULSE_ADMIN_PASSWORD="$PASS_INIT" \
OPSPULSE_LOG_FORMAT=pretty \
./target/debug/opspulse-server >"$STATE/server.log" 2>&1 &
pids+=($!)

BASE="http://127.0.0.1:$PORT"
for _ in $(seq 1 60); do
  curl -fsS "$BASE/healthz" >/dev/null 2>&1 && break
  sleep 0.5
done
curl -fsS "$BASE/healthz" >/dev/null || { echo "Server antwortet nicht, siehe $STATE/server.log"; exit 1; }

echo "== Pflichtwechsel des Startpassworts"
JAR="$DATA/cookies"
CSRF="$(curl -fsS -c "$JAR" -H 'Content-Type: application/json' \
  -d "{\"username\":\"admin\",\"password\":\"$PASS_INIT\"}" "$BASE/api/v1/auth/login" | sed -n 's/.*"csrf_token":"\([^"]*\)".*/\1/p')"
curl -fsS -b "$JAR" -H 'Content-Type: application/json' -H "X-CSRF-Token: $CSRF" \
  -d "{\"current_password\":\"$PASS_INIT\",\"new_password\":\"$PASS\"}" "$BASE/api/v1/auth/password" >/dev/null

echo "== Playwright"
cd frontend
extra=()
[ -n "${UPDATE_SNAPSHOTS:-}" ] && extra+=(--update-snapshots)
OPSPULSE_E2E_URL="$BASE" OPSPULSE_E2E_USER=admin OPSPULSE_E2E_PASSWORD="$PASS" \
  npx playwright test ${extra[@]+"${extra[@]}"} "$@"
