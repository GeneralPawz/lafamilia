#!/usr/bin/env bash
# Signs in against the running development server the way the app does, with
# Dex's test person in place of a human at a browser: authorize, sign in at
# Dex, redeem the code, ask who is signed in, refresh, sign out.
#
# Needs LAFAMILIA_PUBLIC_URL (as in local.env), curl and openssl.
set -euo pipefail

server="${LAFAMILIA_PUBLIC_URL:?set LAFAMILIA_PUBLIC_URL}"
client="lafamilia-android"
redirect="io.generalpawz.lafamilia.dev:/oauth"
jar="$(mktemp)"
page="$(mktemp)"
trap 'rm -f "$jar" "$page"' EXIT

b64url() { openssl base64 -A | tr '+/' '-_' | tr -d '='; }
field() { sed -n "s/.*\"$1\":\"\([^\"]*\)\".*/\1/p"; }
param() { sed -n "s/.*[?&]$1=\([^&]*\).*/\1/p"; }
step() { printf '%-44s' "$1"; }
ok() { echo "ok"; }
fail() { echo "FAILED"; echo "$1" >&2; exit 1; }

verifier="$(openssl rand 32 | b64url)"
challenge="$(printf '%s' "$verifier" | openssl dgst -sha256 -binary | b64url)"
state="$(openssl rand 16 | b64url)"

# Follows redirects by hand, as a browser would, until one leaves http(s):
# that one is the answer for the app. The last page is kept in $page.
url="$server/v1/auth/app/authorize?response_type=code&client_id=$client&redirect_uri=$redirect&state=$state&code_challenge=$challenge&code_challenge_method=S256"
follow() {
  local next origin
  for _ in $(seq 1 12); do
    # The header as it was sent: curl's own idea of the next address would
    # rewrite the app's scheme.
    next="$(curl -sS -o "$page" -D - -b "$jar" -c "$jar" "$@" "$url" | tr -d '\r' | sed -n 's/^[Ll]ocation: //p' | tail -n 1)"
    set --
    [ -n "$next" ] || return 0
    origin="$(printf '%s' "$url" | sed -E 's|^(https?://[^/]+).*|\1|')"
    case "$next" in /*) url="$origin$next" ;; *) url="$next" ;; esac
    case "$url" in http://* | https://*) ;; *) return 0 ;; esac
  done
  fail "too many redirects"
}

# The page that asks "Sign in on this phone?": presses its "Sign in" as the
# person would, from the same browser (the cookie jar), and goes on to the
# address the server sends the browser to.
consent() {
  local token origin
  token="$(sed -n 's/.*name="token" value="\([^"]*\)".*/\1/p' "$page")"
  [ -n "$token" ] || fail "no consent page at $url"
  origin="$(printf '%s' "$server" | sed -E 's|^(https?://[^/]+).*|\1|')"
  url="$(curl -sS -o /dev/null -D - -b "$jar" -c "$jar" -H "Origin: $origin" \
    --data-urlencode "token=$token" --data-urlencode "decision=approve" "$server/v1/auth/app/consent" |
    tr -d '\r' | sed -n 's/^[Ll]ocation: //p' | tail -n 1)"
}

step "the app's request leads to Dex's sign-in"
follow
case "$url" in */dex/auth/local/login*) ok ;; *) fail "ended at $url" ;; esac

step "Dex signs the test person in"
follow --data-urlencode "login=ada@example.org" --data-urlencode "password=password"
case "$url" in http://* | https://*) consent ;; esac
case "$url" in "$redirect"\?*) ok ;; *) fail "ended at $url" ;; esac

step "the answer carries our state and a code"
code="$(printf '%s' "$url" | param code)"
[ "$(printf '%s' "$url" | param state)" = "$state" ] && [ -n "$code" ] && ok || fail "$url"

step "the code buys tokens"
tokens="$(curl -sS "$server/v1/auth/app/token" -d grant_type=authorization_code -d "client_id=$client" \
  -d "code=$code" --data-urlencode "redirect_uri=$redirect" -d "code_verifier=$verifier")"
access="$(printf '%s' "$tokens" | field access_token)"
refresh="$(printf '%s' "$tokens" | field refresh_token)"
[ -n "$access" ] && [ -n "$refresh" ] && ok || fail "$tokens"

step "the server knows who is signed in"
me="$(curl -sS -H "Authorization: Bearer $access" "$server/v1/me")"
[ "$(printf '%s' "$me" | field name)" = "Ada Lovelace" ] && ok || fail "$me"

step "the code does not work twice"
again="$(curl -sS "$server/v1/auth/app/token" -d grant_type=authorization_code -d "client_id=$client" \
  -d "code=$code" --data-urlencode "redirect_uri=$redirect" -d "code_verifier=$verifier")"
[ "$(printf '%s' "$again" | field error)" = "invalid_grant" ] && ok || fail "$again"

step "signing in again and refreshing"
url="$server/v1/auth/app/authorize?response_type=code&client_id=$client&redirect_uri=$redirect&state=$state&code_challenge=$challenge&code_challenge_method=S256"
follow
case "$url" in */dex/auth/local/login*) follow --data-urlencode "login=ada@example.org" --data-urlencode "password=password" ;; esac
case "$url" in http://* | https://*) consent ;; esac
code="$(printf '%s' "$url" | param code)"
tokens="$(curl -sS "$server/v1/auth/app/token" -d grant_type=authorization_code -d "client_id=$client" \
  -d "code=$code" --data-urlencode "redirect_uri=$redirect" -d "code_verifier=$verifier")"
refresh="$(printf '%s' "$tokens" | field refresh_token)"
tokens="$(curl -sS "$server/v1/auth/app/token" -d grant_type=refresh_token -d "client_id=$client" -d "refresh_token=$refresh")"
access="$(printf '%s' "$tokens" | field access_token)"
refresh="$(printf '%s' "$tokens" | field refresh_token)"
[ -n "$access" ] && [ -n "$refresh" ] && ok || fail "$tokens"

step "signing out ends the sign-in"
curl -sS -o /dev/null "$server/v1/auth/app/revoke" -d "token=$refresh" -d "client_id=$client"
status="$(curl -sS -o /dev/null -w '%{http_code}' -H "Authorization: Bearer $access" "$server/v1/me")"
[ "$status" = "401" ] && ok || fail "the server answered $status"

echo "The development server signs people in."
