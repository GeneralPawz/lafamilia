# Hosting La Familia yourself

This guide takes you from an empty machine to a phone that is signed in, and
then through the things you do afterwards: backups, a restore drill, updates.
The examples use `family.example.org` for your server and `id.example.org`
for your identity provider; use your own names.

## What you need

- A machine that stays on: a small server, a mini PC, a Raspberry Pi 4 or
  better. The server is one process with one SQLite file; a family needs
  little more than 1 GB of memory and a few GB of disk.
- Docker with the compose plugin (or Rust, see [from source](#from-source)).
- A name that reaches the machine and **https**. The phones refuse plain
  http, and so does the server. You get https from a reverse proxy
  ([Caddy](#https-with-caddy), [nginx](#https-with-nginx)) or from
  [Tailscale](#https-with-tailscale-serve).
- An **identity provider**: the place where your family's accounts live, with
  OpenID Connect. La Familia has no passwords of its own. Keycloak, Authentik
  and Authelia work; so does anything else that speaks OpenID Connect. If you
  have none, the [bundled Keycloak](#with-the-bundled-keycloak) is one command.

Get the code on the machine:

```sh
git clone https://github.com/GeneralPawz/lafamilia.git
cd lafamilia/deploy
```

## Start the server

### With an identity provider you have

Register La Familia at your provider first, as a client of type "OpenID
Connect, authorization code". Whatever the provider calls it, it needs these:

| Setting | Value |
| --- | --- |
| Redirect URI | `https://family.example.org/v1/auth/callback/keycloak` (the last part is the short name you give the provider on the setup page; `keycloak` is its default) |
| Scopes | `openid`, `profile`, `email` |
| Flow | Authorization code, with PKCE (S256) |
| Client authentication | A secret (confidential client, the secret sent in the Authorization header: "client_secret_basic"), or none (public client) |

In **Keycloak**: Clients, Create client, "OpenID Connect", turn on "Client
authentication" for a secret, tick "Standard flow" only, add the redirect URI
above. The issuer is `https://id.example.org/realms/<realm>`.

In **Authentik**: Applications, Create with Provider, an "OAuth2/OpenID
Provider", client type confidential, the redirect URI above (strict), the
scopes `openid`, `email` and `profile`. The issuer is the "OpenID
Configuration Issuer" of the provider, which ends with a slash:
`https://auth.example.org/application/o/lafamilia/`. Enter it exactly as
shown; the server compares it byte for byte.

In **Authelia**, in `configuration.yml`:

```yaml
identity_providers:
  oidc:
    clients:
      - client_id: lafamilia
        client_name: La Familia
        client_secret: '$pbkdf2-sha512$…'   # made with `authelia crypto hash generate`
        public: false
        authorization_policy: one_factor
        require_pkce: true
        pkce_challenge_method: S256
        redirect_uris:
          - https://family.example.org/v1/auth/callback/keycloak
        scopes: [openid, profile, email]
        token_endpoint_auth_method: client_secret_basic
```

The issuer is `https://auth.example.org`.

Then start the server. The address people will use goes into
`LAFAMILIA_PUBLIC_URL`; it has no path and no trailing part:

```sh
LAFAMILIA_PUBLIC_URL=https://family.example.org docker compose up --detach
```

The server listens on `127.0.0.1:8787` of the machine (`LAFAMILIA_PORT`
changes the port), and keeps everything in the volume `data`.

### With the bundled Keycloak

For a family without an identity provider, `deploy/keycloak/` starts the
server together with a Keycloak that is set up for it. Follow
[`deploy/keycloak/README.md`](../deploy/keycloak/README.md) up to the
setup link, then come back here for https and the rest.

## https

The proxy ends https and passes everything to `127.0.0.1:8787`. The server
limits how many sign-ins one visitor may start without finishing (20; an
IPv6 network counts by its /64), and reads the visitor's address from
`X-Forwarded-For` only when the peer that connected is a proxy it trusts
(`LAFAMILIA_TRUSTED_PROXIES`, comma separated addresses or networks, by
default `127.0.0.0/8` and `::1`). Docker's compose file also trusts the
bridge network of Docker (`172.16.0.0/12`), from which a proxy on this
machine reaches the container. If your proxy runs elsewhere, list its
address or network; unlisted, every person counts as the proxy and they
share one allowance. An entry that is not valid makes the server refuse to
start.

### https with Caddy

Caddy gets and renews the certificate itself. `/etc/caddy/Caddyfile`:

```caddyfile
family.example.org {
	encode zstd gzip
	reverse_proxy 127.0.0.1:8787 {
		# The live stream (/v1/live) must not wait for a full buffer.
		flush_interval -1
	}
}
```

`sudo systemctl reload caddy`. Ports 80 and 443 of the machine must be
reachable from the internet for the certificate. Caddy sets
`X-Forwarded-For` by itself.

### https with nginx

With a certificate from certbot (`certbot --nginx -d family.example.org`),
the server block:

```nginx
server {
    listen 443 ssl;
    http2 on;
    server_name family.example.org;
    ssl_certificate     /etc/letsencrypt/live/family.example.org/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/family.example.org/privkey.pem;

    client_max_body_size 64m;

    # Calendar, wishlist, invitation and setup links are secrets, and the
    # address is where they stand: keep them out of the log.
    access_log off;

    location / {
        proxy_pass http://127.0.0.1:8787;
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_set_header Connection "";
    }

    # The event stream that tells phones to sync. It stays open for hours and
    # sends a line every 25 seconds: no buffering, a long read timeout.
    location /v1/live {
        proxy_pass http://127.0.0.1:8787;
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_set_header Connection "";
        proxy_buffering off;
        proxy_cache off;
        proxy_read_timeout 1h;
    }
}
```

`sudo nginx -t && sudo systemctl reload nginx`. Without `proxy_buffering off`
nginx holds the stream back and phones learn of changes only when they
sync by themselves. (The server also sends `X-Accel-Buffering: no`, which
nginx honours; the explicit setting keeps it working behind another proxy
in front.)

### https with Tailscale serve

For a family whose phones all use Tailscale, no port needs to be open to the
internet. On the machine, with HTTPS enabled for your tailnet:

```sh
tailscale serve --bg --https=443 http://127.0.0.1:8787
tailscale serve status       # shows the address: https://<machine>.<tailnet>.ts.net
```

That address is your `LAFAMILIA_PUBLIC_URL`; start (or restart) the server
with it. `tailscale serve` runs on this machine and sends
`X-Forwarded-For`, which the server trusts from loopback. People outside the
tailnet cannot reach the server (`tailscale funnel` would open it to the
internet; do that only if you mean it).

## First start and the setup link

Check that the server is up, and read its log:

```sh
curl https://family.example.org/healthz       # ok
docker compose logs server
```

A server without an administrator writes a **setup link** to its log:
`https://family.example.org/setup?token=lfs_…`. Open it in a browser:

1. Enter the identity provider: a short name (this is the last part of the
   redirect URI you registered), the name for the sign-in button, the issuer
   address, the client ID and the secret. The server reads the provider's
   discovery document at once, so a mistyped issuer shows now.
2. Press "Sign in with …". The account you sign in with becomes the
   administrator. The page then shows a QR code that phones scan.

The link works until someone has claimed it, and a new one is made at every
start while nobody administers. Lost it, or the log has rolled over?

```sh
docker compose exec server lafamilia-server setup-link
```

If everybody who administered has lost their sign-in (a provider account
deleted, say), `setup-link --force` makes a link that adds one more
administrator, and ends with the next server start.

## Add the family

1. Install the La Familia app on each phone. Scan the QR code (or type the
   address `https://family.example.org`) and sign in at your identity
   provider.
2. In the identity provider, make an account for every person who has none;
   La Familia has no registration page, and a person is known by the
   provider and their subject there, never by an email address.
3. In the app, found the household and invite people. Each invitation is a
   link or code that works once; the person signs in and joins.

What the server knows about people, from the machine:

```sh
docker compose exec server lafamilia-server people
docker compose exec server lafamilia-server households
docker compose exec server lafamilia-server admin list
docker compose exec server lafamilia-server admin add <person id>
docker compose exec server lafamilia-server admin remove <person id>
docker compose exec server lafamilia-server sign-out <person id>   # a lost phone
```

`--json` makes each of them print JSON. The last administrator cannot be
removed. `sign-out` ends every sign-in of the person; their phones sign in
again at the next start of the app.

**Somebody who should not get in any more** needs both: disable their account
at the identity provider, so that they cannot sign in again, and run
`sign-out`, since a phone that is signed in stays so until it was unused for
90 days, or for a year. An admin of the household also removes them there.

## Waking phones whose app is closed

A phone with the app open hears changes at once. A closed app syncs every 30
minutes, unless the person turns on "Know at once" in the Inbox and the phone
has a UnifiedPush distributor. A distributor is an app that keeps one
connection open for all apps that use UnifiedPush; ntfy is the usual one
(F-Droid, Play Store). The server then sends it a message, encrypted and the
same few bytes every time, whenever somebody else changed something; the
phone syncs when it arrives. Nothing is needed on the server: it makes its
key (kept in the database, so a backup holds it) and calls whichever push
service the distributor names.

A public ntfy (`ntfy.sh`) sees that a phone of the family was woken, and
when, not why. For none at all, run your own ntfy at home. The server calls
only `https` addresses on the open internet, so say that this one is meant:

```sh
LAFAMILIA_PUSH_HOSTS=ntfy.home.example.org      # comma separated host names
```

or `push_hosts = ["ntfy.home.example.org"]` in the configuration file. Only
the names listed are allowed to lead to your own network; a certificate from
a private authority needs `extra_ca_file`. Pushes that fail are logged at
debug level (`LAFAMILIA_LOG=lafamilia_server::push=debug`); a phone whose
endpoint the push service forgets, or that fails 20 times in a row, is
dropped and registers again the next time the app opens.

## Daily backups

**What a backup holds.** The family's data (the database, and the files under
`blobs/`) and the server's key (`keys/server.key`), which seals the identity
providers' secrets. Whoever has the file can read everything the server
stores, except what the apps sealed for themselves (the health vaults, which
the server cannot read either). It is **not encrypted**: encrypt it before it
leaves the machine, for example with [age](https://age-encryption.org)
(`age -r <public key> -o file.age file`) or by letting
[restic](https://restic.net) keep it. Keep the identity provider's own
backup too: La Familia has no passwords to restore.

The server may run while a backup is made; the copy is consistent.

```sh
docker compose exec -T server lafamilia-server backup - > family.tar.zst
```

That writes the archive on the host (your shell's `>` makes the file; run
`umask 077` first so that only you can read it). For a
daily job, give the container a folder to write in, with `--keep` to bound
its size. Create `deploy/compose.override.yml` (compose reads it by itself):

```yaml
services:
  server:
    volumes:
      - /var/backups/lafamilia:/backups
```

```sh
sudo install --directory --owner 10001 --group 10001 --mode 0700 /var/backups/lafamilia
docker compose up --detach
docker compose exec -T server lafamilia-server backup /backups --keep 14
```

`/backups` is a directory, so each backup is named by its time
(`lafamilia-20261224T031500Z.tar.zst`, mode 0600). `--keep 14` then deletes the
oldest backups beyond 14, and only files that the command itself names like
that and that are zstd archives; nothing else in the folder is touched.

**A systemd timer.** `/etc/systemd/system/lafamilia-backup.service`:

```ini
[Unit]
Description=Back up La Familia
Requires=docker.service
After=docker.service

[Service]
Type=oneshot
WorkingDirectory=/opt/lafamilia/deploy
ExecStart=/usr/bin/docker compose exec -T server lafamilia-server backup /backups --keep 14
```

`/etc/systemd/system/lafamilia-backup.timer`:

```ini
[Unit]
Description=Back up La Familia every night

[Timer]
OnCalendar=*-*-* 03:15:00
Persistent=true

[Install]
WantedBy=timers.target
```

```sh
sudo systemctl enable --now lafamilia-backup.timer
systemctl list-timers lafamilia-backup.timer
```

Or the same with cron, as root (`sudo crontab -e`):

```cron
15 3 * * * cd /opt/lafamilia/deploy && docker compose exec -T server lafamilia-server backup /backups --keep 14
```

Then copy `/var/backups/lafamilia` somewhere else, encrypted: a backup on the
same disk is no backup. A backup is not good until it has been restored once.

## Restore drill

Do it once now, and again after a big change. A restore needs the server
**stopped** (it refuses while a server uses the data folder), reads the whole
backup and checks its manifest and every hash before it changes anything, and
refuses a backup from a newer server than this one.

```sh
docker compose stop server
docker compose run --rm --no-deps -T server restore --force - < /var/backups/lafamilia/lafamilia-20261224T031500Z.tar.zst
docker compose run --rm --no-deps server check
docker compose start server
```

`--force` is needed because the data folder is not empty; what was there is
**moved aside**, not deleted, into `before-restore-<time>/` inside the data
folder. Delete it yourself when you are sure. On a new machine the folder is
empty and `--force` is not needed. A restore does not touch the identity
provider; restore that too, or keep its address the same.

A restore ends every sign-in and every unused invitation, so that a phone
you have signed out does not come back with it: everybody signs in once
more. If you are only moving the server to another machine, add
`--keep-sign-ins`. What else was true when the backup was made is true
again: look at `people`, `admin list` and the members and links in the app
if you have removed somebody or ended a link since.

`check` reads the configuration and the data: whether the database is whole
(`integrity_check`), its foreign keys hold, the server's key opens the sealed
provider secrets, and how big everything is. Its exit code is 0 when all is
well, so a monitoring job can run it too.

## Updating

```sh
cd /opt/lafamilia
docker compose --file deploy/compose.yml exec -T server lafamilia-server backup /backups
git pull
docker compose --file deploy/compose.yml up --detach --build
docker compose --file deploy/compose.yml logs --tail 20 server
```

The server brings its database up to date at the start; there is no way
back, which is why the backup comes first. A server refuses to start on data
from a newer one ("it was written by a newer server"), and `restore`
refuses such a backup, so keep the version that wrote it for a downgrade.
Update the phones' app too: an app tells you if the server is newer than it.

## From source

You need the Rust toolchain of `rust-toolchain.toml` and a C compiler
(SQLite is built in).

```sh
cargo build --release -p lafamilia-server
sudo install target/release/lafamilia-server /usr/local/bin/
```

Settings come from environment variables (`LAFAMILIA_PUBLIC_URL`,
`LAFAMILIA_DATA_DIR`, `LAFAMILIA_LISTEN`, `LAFAMILIA_TRUSTED_PROXIES`,
`LAFAMILIA_NAME`, `LAFAMILIA_PUSH_HOSTS`, `LAFAMILIA_SPACE_QUOTA_MB`: how
much a household's records may add up to, 256 by default) or from a configuration file given with `--config`
(`public_url`, `data_dir`, `listen`, `trusted_proxies`, `name`, and
`[[oidc]]` entries for providers fixed in the file). Then
`lafamilia-server serve`; a systemd unit:

```ini
[Unit]
Description=La Familia
After=network-online.target

[Service]
User=lafamilia
UMask=0077
NoNewPrivileges=true
ProtectSystem=strict
ReadWritePaths=/var/lib/lafamilia
Environment=LAFAMILIA_PUBLIC_URL=https://family.example.org
Environment=LAFAMILIA_DATA_DIR=/var/lib/lafamilia
ExecStart=/usr/local/bin/lafamilia-server serve
Restart=on-failure

[Install]
WantedBy=multi-user.target
```

Every command above works the same without Docker, with the same
environment: `lafamilia-server backup /var/backups/lafamilia --keep 14`.

## When something does not work

| You see | It means | Do |
| --- | --- | --- |
| `configuration refused: public_url is plain http. Use https, or set allow_http = true …` | `LAFAMILIA_PUBLIC_URL` starts with `http://` | Use the https address. `LAFAMILIA_ALLOW_HTTP=true` is for a test on one machine. |
| `set LAFAMILIA_PUBLIC_URL to the https address of the server` (compose) | The variable is not set | Put it in front of the command, or in `deploy/.env`. |
| `public_url must be an address without a path` | The address has a path, as in `https://example.org/family` | Give the server its own name, `https://family.example.org`. |
| `trusted_proxies: "…" is not an address or a network like 10.0.0.0/8` | A bad entry in `LAFAMILIA_TRUSTED_PROXIES` | A comma-separated list of addresses or networks. |
| `cannot lock the data folder /data: … Permission denied`, or `backup`: `cannot write in /backups: …` | The folder, or the folder mounted at `/data` or `/backups`, is not writable by the user of the container (uid 10001) | `chown 10001:10001` the host folder. |
| `a server is using the data folder …` | A server runs on this folder, so `serve` twice or `restore` is refused | Stop the other one (`docker compose stop server`). |
| Setup page: "This setup link is not valid. The current link is in the server's log." | The link is old: every start makes a new one | `lafamilia-server setup-link`. |
| Setup page: "This server is already set up." | Someone has claimed the server | `lafamilia-server admin list`; to add an administrator, `admin add <person id>` or `setup-link --force`. |
| Setup page: "The provider could not be added: … discovery at https://id.example.org/…" | The server cannot read `…/.well-known/openid-configuration` of the issuer | Open that address from the server's machine (`curl` in the container). The name must resolve there; a certificate from a private authority needs `extra_ca_file` in a configuration file. |
| Sign-in page: "The identity provider did not confirm the sign-in." | The provider refused: wrong client secret, redirect URI not registered exactly, or the issuer in its tokens differs from the one entered | Compare the redirect URI character by character; read the provider's log. |
| "The identity provider cannot be reached right now." | The server cannot reach the provider while signing in | Same as discovery above; check the provider is up. |
| "This sign-in has expired or was already used." | The sign-in took more than ten minutes, or the page was opened twice | Go back to the app and start again. |
| "This sign-in was started in another browser." | The sign-in began in one browser and returned in another | Finish it in the browser the app opened. |
| "Too many sign-ins were started from your connection and none has finished." | Every visitor looks like the proxy to the server, so they share one allowance | Put the proxy's address or network in `LAFAMILIA_TRUSTED_PROXIES` (Docker's bridge is `172.16.0.0/12`). |
| App: "There is no La Familia server at this address." | The address answers, but is not a La Familia server | Check the proxy points to `127.0.0.1:8787`; `curl https://family.example.org/v1/meta`. |
| App: "This address is not secure. Use an address that starts with https." | `http://` typed | Use https. |
| App: "The server cannot be reached. Check the address and your connection." | No route to the server from the phone | Is the proxy up, the name right, Tailscale on the phone? |
| App: "This server is newer than the app. Update the app." | The server was updated first | Update the app. |
| Phones learn of changes only late | A proxy buffers the event stream `/v1/live` | See the nginx block above (`proxy_buffering off`), Caddy's `flush_interval -1`. |
| `backup`: `… exists already: a backup never overwrites a file` | The file is there | Another name, or a directory. |
| `backup`: `--keep needs a directory` | `--keep` with a file name or `-` | Give a directory. |
| `backup`: `… is neither an existing directory nor a file name ending in .tar.zst` | The target is not understood | A name ending in `.tar.zst`, an existing directory, or `-`. |
| `backup`: `standard output is a terminal` | `backup -` without a pipe | `> file`, or `\| age …`. |
| `backup`: `there is no database at …` | Nothing has been stored in this folder | The wrong `LAFAMILIA_DATA_DIR`, or a server that never started. |
| `backup`: `the database is damaged (…): nothing was backed up` | SQLite found a fault | `check` says more; restore the last good backup. |
| `restore`: `the data folder … is not empty: … add --force …` | There is data here | `--force` moves it aside first. |
| `restore`: `… does not match its hash: the file was changed or damaged` | The backup is damaged | Use another backup; copy it again. |
| `restore`: `it has no manifest: it is cut short or not a backup` | The file is cut short, or has other contents | Copy it again; is it still encrypted? |
| `restore`: `the backup has schema version N, this server knows M` | The backup is from a newer server | Run the version that made it. |
| `admin`, `people` …: `the database is at schema version N, this server writes M: start the server once …` | The data is older than this program | Start the server once; it brings the database up to date. |
| `… is the only administrator: removing them would leave the server without one` | `admin remove` of the last one | `admin add` someone else first. |
| `there is no person with the id …` | A wrong id | `people` lists them. |
| `check`: `FAIL server key: does not open the secret of the provider …` | The key file is not the one that sealed it | Put back the key file of the backup; or add the provider again on a setup link. |
