# La Familia with its own Keycloak

For a family without an identity provider: one command brings up the server
and a Keycloak that is already set up for it (realm `lafamilia`, a client
`lafamilia`, German and English, no self-registration, brute-force
protection). You need Docker, `openssl`, a reverse proxy for https and two
addresses, for example `https://family.example.org` (the server) and
`https://id.example.org` (Keycloak).

## Start

```sh
cd deploy
keycloak/setup.sh https://family.example.org https://id.example.org
docker compose --file compose.keycloak.yml --env-file keycloak/.env up --detach
```

`setup.sh` writes `keycloak/.env` with random secrets and
`keycloak/server.toml` with the provider (git ignores both), and
prints the password of Keycloak's first administrator once. It refuses to
overwrite an existing file.

Point the reverse proxy at `127.0.0.1:8787` for the server and at
`127.0.0.1:8080` for Keycloak; both ports are bound to the machine itself.
Keycloak needs the `X-Forwarded-*` headers, which most proxies send. The
server contacts Keycloak under its public address, so that name must resolve
from the machine too.

## The first person

1. Open `https://id.example.org/admin`, sign in as `admin` and choose the
   realm `lafamilia` (not `master`).
2. Under Users, add a user with a username, an email address and a name, then
   under Credentials set a password.

Everyone in the family gets a user this way; there is no registration page.
You can add people later in the same place. Passwords have at least 12
characters; a wrong one several times locks the account for a while. For a
second factor, set "Configure OTP" under Required user actions.

Keycloak's own administration (`/admin`, realm `master`) is for you alone.
Let the reverse proxy refuse `/admin` and `/realms/master` from outside your
own network, and give the `admin` account a second factor too.

## The setup link

The first start of the server writes a setup link to its log:

```sh
docker compose --file compose.keycloak.yml --env-file keycloak/.env logs server
```

Open it, sign in with the user you made and you are the administrator. The
provider is already known to the server; the page then shows the code that
phones scan to connect.

## Back up

Two volumes hold everything: `data` (the server's database and keys) and
`postgres` (Keycloak). The server's data is backed up while the stack runs,
with the server's own command (what it holds, where to keep it and how to
restore it: [`docs/self-hosting.md`](../../docs/self-hosting.md#daily-backups)):

```sh
docker compose --file compose.keycloak.yml --env-file keycloak/.env exec -T server lafamilia-server backup - > lafamilia-data.tar.zst
```

Keycloak's database is copied with the stack stopped:

```sh
docker compose --file compose.keycloak.yml --env-file keycloak/.env stop
docker run --rm --volume deploy_postgres:/v --volume "$PWD":/b alpine tar czf /b/lafamilia-postgres.tgz -C /v .
docker compose --file compose.keycloak.yml --env-file keycloak/.env start
```

(The volume name starts with the compose project name, `deploy` when you run
from this directory; `docker volume ls` shows it.) Keep `keycloak/.env`
with the backup: the client secret in it must match the one in the database.
The realm file is read only when the realm does not exist yet; later changes
are made in Keycloak itself.

## Trying it on one machine

Without https the server refuses the provider. For a test on one machine only,
set `LAFAMILIA_ALLOW_HTTP=true` in `keycloak/.env` and use plain http
addresses that both the host and the containers can resolve. Never do this
for a real family.
