# 3. Sign-in through the family's identity provider

Status: accepted

## Context

Storing passwords is a liability, and families that self-host often already
run Keycloak, Authentik or something like it. The apps are public clients
that cannot keep a secret.

## Decision

- There are no local passwords. The server is an OpenID Connect relying
  party towards the providers its administrator configures. A person is the
  pair of issuer and subject; an email address identifies nobody.
- Towards the apps the server is an OAuth 2.0 authorization server: the
  system browser, PKCE with S256, a one-time code that lives a minute, an
  access token for a quarter of an hour and a refresh token that changes
  with every use. The server stores digests of tokens, never the tokens.
- The sign-in must end in the browser it began in (a cookie binds it), and
  the app checks that the answer names the server it asked.
- Using a refresh token a second time ends the whole sign-in, except within
  a minute of its replacement: then the app's connection dropped before the
  answer arrived, and it gets new tokens. Redeeming a code twice ends the
  sign-in it bought.
- Sign-ins are kept in the database, so restarting the server signs nobody
  out.
- A new server prints a one-time setup link. Whoever opens it enters the
  first provider and, by signing in, becomes the administrator.

## Consequences

- A family without a provider has to run one. A compose file with Keycloak
  will make that one command.
- The app's redirect is a private-use scheme (`<application id>:/oauth`), as
  RFC 8252 allows; PKCE keeps a code useless to another app that claims the
  scheme.
