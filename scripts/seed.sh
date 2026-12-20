#!/usr/bin/env bash
# Fills the running development server with a family to look at: a household
# with a member in every role and a pin board with notes from several of
# them. It goes the app's own way throughout: each person signs in through
# Dex, joins by invitation and writes through the sync endpoint.
#
# Safe to run again: who is a member stays one, and the notes keep their ids.
#
# Needs LAFAMILIA_PUBLIC_URL (as in local.env), curl, jq and openssl. Ada
# must administer the server (open the setup link that `make dev` prints).
set -euo pipefail

server="${LAFAMILIA_PUBLIC_URL:?set LAFAMILIA_PUBLIC_URL}"
client="lafamilia-android"
redirect="io.generalpawz.lafamilia.dev:/oauth"
household_name="Familie Lovelace"

b64url() { openssl base64 -A | tr '+/' '-_' | tr -d '='; }
fail() { echo "$1" >&2; exit 1; }

# Signs a test person in as the app does and prints their access token.
sign_in() {
  local jar verifier challenge state url next origin code post=0
  jar="$(mktemp)"
  verifier="$(openssl rand 32 | b64url)"
  challenge="$(printf '%s' "$verifier" | openssl dgst -sha256 -binary | b64url)"
  state="$(openssl rand 16 | b64url)"
  url="$server/v1/auth/app/authorize?response_type=code&client_id=$client&redirect_uri=$redirect&state=$state&code_challenge=$challenge&code_challenge_method=S256"
  for _ in $(seq 1 14); do
    if [ "$post" = 1 ]; then
      next="$(curl -sS -o /dev/null -D - -b "$jar" -c "$jar" --data-urlencode "login=$1" --data-urlencode "password=password" "$url")"
      post=0
    else
      next="$(curl -sS -o /dev/null -D - -b "$jar" -c "$jar" "$url")"
    fi
    next="$(printf '%s' "$next" | tr -d '\r' | sed -n 's/^[Ll]ocation: //p' | tail -n 1)"
    if [ -z "$next" ]; then
      case "$url" in */dex/auth/local/login*) post=1; continue ;; *) break ;; esac
    fi
    origin="$(printf '%s' "$url" | sed -E 's|^(https?://[^/]+).*|\1|')"
    case "$next" in /*) url="$origin$next" ;; *) url="$next" ;; esac
    case "$url" in http://* | https://*) ;; *) break ;; esac
  done
  rm -f "$jar"
  code="$(printf '%s' "$url" | sed -n 's/.*[?&]code=\([^&]*\).*/\1/p')"
  [ -n "$code" ] || fail "$1 could not sign in (ended at ${url%%\?*})"
  curl -sS "$server/v1/auth/app/token" -d grant_type=authorization_code -d "client_id=$client" \
    -d "code=$code" --data-urlencode "redirect_uri=$redirect" -d "code_verifier=$verifier" | jq -er .access_token
}

# api TOKEN METHOD PATH [JSON]
api() {
  curl -sS --fail-with-body -X "$2" -H "Authorization: Bearer $1" ${4:+-H "Content-Type: application/json" -d "$4"} "$server$3"
}

ada="$(sign_in ada@example.org)"
household="$(api "$ada" GET /v1/households | jq -c '.households[0] // empty')"
if [ -z "$household" ]; then
  household="$(api "$ada" POST /v1/households "$(jq -nc --arg name "$household_name" '{name: $name}')")" ||
    fail "Ada could not found a household: does she administer the server? $household"
  echo "founded $household_name"
fi
id="$(printf '%s' "$household" | jq -r .id)"
space="$(printf '%s' "$household" | jq -r '.spaces[] | select(.kind == "household") | .id')"

declare -A token=([ada]="$ada")
for entry in grace:adult alan:teen katherine:child emmy:guest; do
  who="${entry%%:*}" role="${entry##*:}"
  token[$who]="$(sign_in "$who@example.org")"
  if api "${token[$who]}" GET /v1/households | jq -e --arg id "$id" 'any(.households[]; .id == $id)' >/dev/null; then
    continue
  fi
  code="$(api "$ada" POST "/v1/households/$id/invitations" "{\"role\":\"$role\"}" | jq -r .code)"
  api "${token[$who]}" POST /v1/invitations/accept "$(jq -nc --arg code "$code" '{code: $code}')" >/dev/null
  echo "$who joined as $role"
done

# note NUMBER WHO NAME HOURS_AGO TEXT: a note on the board, written by its author.
now="$(date +%s)"
note() {
  local millis=$(((now - $4 * 3600) * 1000)) ops
  ops="$(jq -nc --arg record "seed-note-$1" --arg text "$5" --arg author "$3" --argjson created "$millis" \
    --arg space "$space" --arg stamp "$(printf '%012x' "$millis")" --arg device "$(printf '%016x' "$((0x5eed0000 + $1))")" '
    [["kind", "note"], ["text", $text], ["author", $author], ["created", $created]] | to_entries
    | map({record: $record, stamp: "\($stamp)-\("0000000\(.key)")-\($device)", op: "set", field: .value[0], value: .value[1]})
    | {space: $space, cursor: 0, ops: .}')"
  api "${token[$2]}" POST /v1/sync "$ops" >/dev/null
}
note 1 ada "Ada Lovelace" 70 "Der Schornsteinfeger kommt am Donnerstag zwischen 8 und 10 Uhr. Bitte den Keller freiräumen."
note 2 grace "Grace Hopper" 49 "WLAN für Gäste: steht am Kühlschrank."
note 3 alan "Alan Turing" 27 "Wer hat mein Fahrradschloss gesehen?"
note 4 katherine "Katherine Johnson" 20 "Ich brauche bis Freitag 5 Euro für den Klassenausflug!"
note 5 grace "Grace Hopper" 6 "Sonntag Brunch bei Oma Emmy, 11 Uhr. Wir bringen den Kuchen mit."
note 6 ada "Ada Lovelace" 1 "Die Spülmaschine ist repariert. Tabs sind im Schrank unter der Spüle, zweites Fach von links."

api "$ada" GET /v1/households | jq -r --arg id "$id" \
  '.households[] | select(.id == $id) | "\(.name): " + ([.members[] | "\(.name) (\(.role))"] | join(", "))'
echo "six notes are on the board"
