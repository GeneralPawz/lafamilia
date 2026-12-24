#!/usr/bin/env bash
# Starts both shipped compose files the way docs/self-hosting.md says, waits
# until every container is healthy and the server has printed its setup link,
# and takes them down again. Needs Docker; takes no real address.
set -euo pipefail
cd "$(dirname "$0")/../deploy"

if [ -e keycloak/.env ] || [ -e keycloak/server.toml ]; then
  echo "deploy/keycloak is set up here already; not touching it. Use a fresh clone." >&2
  exit 1
fi

export LAFAMILIA_PORT=18787 KEYCLOAK_PORT=18080

try() { # name, then the arguments that choose the compose file
  local name="$1" compose
  shift
  compose=(docker compose --project-name "lafamilia-check-$name" "$@")
  running=("${compose[@]}")
  if ! "${compose[@]}" up --detach --build --wait --wait-timeout 240; then
    "${compose[@]}" logs --tail 40 >&2
    return 1
  fi
  curl --fail --silent --show-error "http://127.0.0.1:$LAFAMILIA_PORT/healthz" >/dev/null
  # Read whole: grep -q would close the pipe on Docker early.
  if ! grep "https://family.example.org/setup?token=" <<<"$("${compose[@]}" logs server 2>&1)" >/dev/null; then
    echo "$name: the server printed no setup link" >&2
    return 1
  fi
  "${compose[@]}" down --volumes >/dev/null 2>&1
  running=()
  echo "$name: starts, is healthy, and prints the setup link"
}

running=()
clean() {
  [ "${#running[@]}" -eq 0 ] || "${running[@]}" down --volumes >/dev/null 2>&1 || true
  rm -f keycloak/.env keycloak/server.toml
}
trap clean EXIT

LAFAMILIA_PUBLIC_URL=https://family.example.org try plain --file compose.yml
./keycloak/setup.sh https://family.example.org https://id.example.org >/dev/null
try keycloak --file compose.keycloak.yml --env-file keycloak/.env
