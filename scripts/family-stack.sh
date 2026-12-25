#!/usr/bin/env bash
# A real server and a test identity provider (Dex) on this machine, for the
# device test of a family on two phones: the emulator reaches both under
# 10.0.2.2, its name for this machine, over plain http.
#
#   scripts/family-stack.sh up      start Dex and the server, make Ada its administrator
#   scripts/family-stack.sh look F  check the server's files against the words in F
#   scripts/family-stack.sh down    stop both
#
# The server is the one that `cargo build -p lafamilia-server` makes; Dex
# runs from deploy/compose.dev.yml, in a project of its own so that a
# `make dev` stack is left alone. Everything the server keeps goes to
# $FAMILY_STACK_DIR (target/family-stack), so that `look` can read it. This
# is for tests: the people are Dex's made-up Ada and Grace, password
# "password". 10.0.2.2 is added to this machine's loopback, which needs sudo.
set -euo pipefail

cd "$(dirname "$0")/.."
dir="${FAMILY_STACK_DIR:-$PWD/target/family-stack}"
binary="${LAFAMILIA_SERVER_BIN:-$PWD/target/debug/lafamilia-server}"
address=10.0.2.2
export LAFAMILIA_PUBLIC_URL="http://$address:8787"
export DEX_ISSUER="http://$address:5556/dex"
# Both answer on 10.0.2.2 for what runs here and on the loopback for the
# emulator, whose 10.0.2.2 ends at this machine's 127.0.0.1: so on every
# address of this machine. Run it on a machine that is not open to others.
export DEV_DEX_LISTEN="0.0.0.0:5556"
compose=(docker compose --project-name lafamilia-family-test --file deploy/compose.dev.yml)

fail() { echo "$1" >&2; exit 1; }

up() {
  [ -x "$binary" ] || fail "no server at $binary: run cargo build -p lafamilia-server"
  # One that still runs would keep the port, and its files would go under it.
  down
  ip addr show dev lo | grep -q "inet $address/" || sudo ip addr add "$address/32" dev lo
  rm -rf "$dir"
  mkdir -p "$dir/data"
  chmod 700 "$dir/data"

  "${compose[@]}" up --detach dex
  for _ in $(seq 1 60); do
    curl -fsS "$DEX_ISSUER/.well-known/openid-configuration" >/dev/null 2>&1 && break
    sleep 1
  done
  curl -fsS "$DEX_ISSUER/.well-known/openid-configuration" >/dev/null || fail "Dex does not answer at $DEX_ISSUER"

  cat >"$dir/lafamilia.toml" <<EOF
name = "Family test"
public_url = "$LAFAMILIA_PUBLIC_URL"

[[oidc]]
id = "dex"
name = "Dex (test)"
issuer = "$DEX_ISSUER"
client_id = "lafamilia"
client_secret_env = "DEX_CLIENT_SECRET"
EOF
  LAFAMILIA_CONFIG="$dir/lafamilia.toml" LAFAMILIA_DATA_DIR="$dir/data" LAFAMILIA_LISTEN="0.0.0.0:8787" \
    LAFAMILIA_ALLOW_HTTP=true DEX_CLIENT_SECRET=dev-only-secret \
    setsid "$binary" serve >"$dir/server.log" 2>&1 &
  echo $! >"$dir/server.pid"
  for _ in $(seq 1 60); do
    curl -fsS "$LAFAMILIA_PUBLIC_URL/readyz" >/dev/null 2>&1 && break
    sleep 1
  done
  curl -fsS "$LAFAMILIA_PUBLIC_URL/readyz" >/dev/null || { cat "$dir/server.log" >&2; fail "the server is not ready"; }
  claim
  echo "The server is at $LAFAMILIA_PUBLIC_URL, Dex at $DEX_ISSUER; Ada administers the server."
}

# The setup link of the server's log, opened as a person would: sign in as Ada
# at Dex, and she is the administrator.
claim() {
  local link jar page
  link="$(grep -o 'http://[^ ]*/setup?token=lfs_[A-Za-z0-9_-]*' "$dir/server.log" | tail -n 1)"
  [ -n "$link" ] || fail "the server's log has no setup link"
  jar="$(mktemp)"
  page="$(mktemp)"
  local token="${link##*token=}" login
  login="$(curl -sS -L --max-redirs 12 -b "$jar" -c "$jar" -o /dev/null -w '%{url_effective}' \
    "$LAFAMILIA_PUBLIC_URL/setup/claim?provider=dex&token=$token")"
  case "$login" in */dex/auth/local/login*) ;; *) fail "the claim ended at $login" ;; esac
  curl -sS -L --max-redirs 12 -b "$jar" -c "$jar" -o "$page" \
    --data-urlencode "login=ada@example.org" --data-urlencode "password=password" "$login"
  grep -q "Ada Lovelace" "$page" || { cat "$page" >&2; fail "Ada did not become the administrator"; }
  rm -f "$jar" "$page"
}

# Every line of FILE is "clear WORD" or "hidden WORD". The server is to hold the
# first kind in its files (so that the search is known to find what is there)
# and none of the second, in the database, its write-ahead log or anywhere else.
look() {
  local file="${1:?name the file of words}" kind word found bad=0
  [ -d "$dir/data" ] || fail "no server data in $dir/data"
  while read -r kind word; do
    [ -n "$word" ] || continue
    found="$(grep -rlaF -- "$word" "$dir/data" | sed "s|^$dir/data/||" | tr '\n' ' ' || true)"
    case "$kind" in
      clear) if [ -n "$found" ]; then echo "ok: the server shows \"$word\" in $found"; else echo "WRONG: \"$word\" is nowhere, so the search proves nothing"; bad=1; fi ;;
      hidden) if [ -z "$found" ]; then echo "ok: \"$word\" is in no file of the server"; else echo "WRONG: \"$word\" is in $found"; bad=1; fi ;;
      *) fail "unknown kind $kind" ;;
    esac
  done <"$file"
  ls -l "$dir/data" | sed 's/^/  /'
  return $bad
}

down() {
  if [ -f "$dir/server.pid" ]; then kill "$(cat "$dir/server.pid")" 2>/dev/null || true; rm -f "$dir/server.pid"; fi
  "${compose[@]}" down --volumes 2>/dev/null || true
}

case "${1:-}" in
  up) up ;;
  look) look "${2:-}" ;;
  down) down ;;
  *) fail "usage: $0 up | look FILE | down" ;;
esac
