#!/usr/bin/env bash
# Fills the running development server with the demo family: a household with
# a member in every role and the records of demo/family.json. It goes the
# app's own way throughout: each person signs in through Dex, joins by
# invitation and writes through the sync endpoint.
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
  local jar page verifier challenge state url next origin code token post=0
  jar="$(mktemp)"
  page="$(mktemp)"
  verifier="$(openssl rand 32 | b64url)"
  challenge="$(printf '%s' "$verifier" | openssl dgst -sha256 -binary | b64url)"
  state="$(openssl rand 16 | b64url)"
  url="$server/v1/auth/app/authorize?response_type=code&client_id=$client&redirect_uri=$redirect&state=$state&code_challenge=$challenge&code_challenge_method=S256"
  for _ in $(seq 1 14); do
    if [ "$post" = 1 ]; then
      next="$(curl -sS -o "$page" -D - -b "$jar" -c "$jar" --data-urlencode "login=$1" --data-urlencode "password=password" "$url")"
      post=0
    else
      next="$(curl -sS -o "$page" -D - -b "$jar" -c "$jar" "$url")"
    fi
    next="$(printf '%s' "$next" | tr -d '\r' | sed -n 's/^[Ll]ocation: //p' | tail -n 1)"
    origin="$(printf '%s' "$url" | sed -E 's|^(https?://[^/]+).*|\1|')"
    if [ -z "$next" ]; then
      case "$url" in */dex/auth/local/login*) post=1; continue ;; esac
      # The page that asks "Sign in on this phone?": say yes, as the person
      # would, from the same browser.
      token="$(sed -n 's/.*name="token" value="\([^"]*\)".*/\1/p' "$page")"
      [ -n "$token" ] || break
      next="$(curl -sS -o /dev/null -D - -b "$jar" -c "$jar" -H "Origin: $origin" \
        --data-urlencode "token=$token" --data-urlencode "decision=approve" "$server/v1/auth/app/consent" |
        tr -d '\r' | sed -n 's/^[Ll]ocation: //p' | tail -n 1)"
      [ -n "$next" ] || break
    fi
    case "$next" in /*) url="$origin$next" ;; *) url="$next" ;; esac
    case "$url" in http://* | https://*) ;; *) break ;; esac
  done
  rm -f "$jar" "$page"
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

# The family's records are in demo/family.json, which the app's screenshots
# show too. Each has an author (`by`), an age in hours, and its fields; in
# those, {"$ago": 5} is the time five hours ago in milliseconds and
# {"$date": 3} the day three days from now, {"$person": "ada"} her id here,
# and {"$photo": "pasta"} the name the server knows demo/photos/pasta.jpg by.
records="$(dirname "$0")/../demo/family.json"
now="$(date +%s)"
people="$(for who in "${!token[@]}"; do api "${token[$who]}" GET /v1/me | jq -c --arg who "$who" '{($who): .person_id}'; done | jq -sc add)"
photos="{}"
for file in "$(dirname "$0")"/../demo/photos/*.jpg; do
  hash="$(sha256sum "$file" | cut -d' ' -f1)"
  curl -sS --fail-with-body -X PUT -H "Authorization: Bearer $ada" --data-binary "@$file" "$server/v1/spaces/$space/blobs/$hash"
  photos="$(jq -c --arg name "$(basename "$file" .jpg)" --arg hash "$hash" '.[$name] = $hash' <<<"$photos")"
done
for who in "${!token[@]}"; do
  # As operations with the stamps their author's phone would have given
  # them, in portions the server takes.
  jq -c --arg who "$who" --arg space "$space" --argjson now "$now" --argjson people "$people" --argjson photos "$photos" '
    def hex($digits): . as $n | [range($digits)] | reverse
      | map(($n / pow(16; .) | floor) % 16) | map("0123456789abcdef"[.:. + 1]) | add;
    def device: reduce explode[] as $c (7; (. * 31 + $c) % 4294967296);
    def value: if type == "array" then map(value)
      elif type != "object" then .
      elif has("$person") then $people[.["$person"]]
      elif has("$photo") then $photos[.["$photo"]]
      elif has("$ago") then ($now - .["$ago"] * 3600) * 1000
      elif has("$date") then $now + .["$date"] * 86400 | strflocaltime("%Y-%m-%d")
      else . end;
    [.[] | select(.by == $who)
      # The id of an emergency card names its person.
      | (.id | if startswith("emergency-") then "emergency-" + $people[ltrimstr("emergency-")] else . end) as $id
      | (($now - .hours * 3600) * 1000 | hex(12)) as $at
      | .fields | to_entries | to_entries[]
      | {record: $id, stamp: "\($at)-\(.key | hex(8))-\($id | device | hex(16))", op: "set", field: .value.key, value: (.value.value | value)}]
    | _nwise(200) | {space: $space, cursor: 0, ops: .}' "$records" |
    while read -r ops; do api "${token[$who]}" POST /v1/sync "$ops" >/dev/null; done
done

api "$ada" GET /v1/households | jq -r --arg id "$id" \
  '.households[] | select(.id == $id) | "\(.name): " + ([.members[] | "\(.name) (\(.role))"] | join(", "))'
echo "$(jq length "$records") records written"
