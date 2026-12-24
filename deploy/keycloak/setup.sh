#!/usr/bin/env bash
# Writes deploy/keycloak/.env and server.toml for compose.keycloak.yml: the two
# public addresses and fresh random secrets. Refuses to overwrite an existing file.
#
#   deploy/keycloak/setup.sh https://family.example.org https://id.example.org
set -euo pipefail

if [ "$#" -ne 2 ]; then
  echo "usage: $0 <https address of the server> <https address of Keycloak>" >&2
  exit 2
fi
server="${1%/}"
keycloak="${2%/}"
for url in "$server" "$keycloak"; do
  case "$url" in
    https://*/* | https://) echo "$url must be an address without a path, like https://family.example.org" >&2; exit 2 ;;
    https://?*) ;;
    *) echo "$url must be an https address" >&2; exit 2 ;;
  esac
done
if [ "$server" = "$keycloak" ]; then
  echo "the server and Keycloak need two different addresses" >&2
  exit 2
fi

file="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/.env"
if [ -e "$file" ]; then
  echo "$file exists already; not overwriting it. Remove it first to start over." >&2
  exit 1
fi

secret() { openssl rand -hex 24; }
admin_password="$(secret)"

umask 077
cat >"$file" <<ENV
LAFAMILIA_PUBLIC_URL=$server
KEYCLOAK_PUBLIC_URL=$keycloak
POSTGRES_PASSWORD=$(secret)
LAFAMILIA_CLIENT_SECRET=$(secret)
KC_BOOTSTRAP_ADMIN_USERNAME=admin
KC_BOOTSTRAP_ADMIN_PASSWORD=$admin_password
ENV

# What the server has to know about the provider. No secret is in it, and the
# server's own user in the container has to read it.
provider="$(dirname "$file")/server.toml"
cat >"$provider" <<TOML
[[oidc]]
id = "keycloak"
name = "Keycloak"
issuer = "$keycloak/realms/lafamilia"
client_id = "lafamilia"
client_secret_env = "KEYCLOAK_CLIENT_SECRET"
TOML
chmod 644 "$provider"

echo "Wrote $file (readable by you only) and $provider."
echo "Keycloak administrator, for the first sign-in at $keycloak/admin:"
echo "  user      admin"
echo "  password  $admin_password"
