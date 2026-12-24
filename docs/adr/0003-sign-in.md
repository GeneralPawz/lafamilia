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
- Before a code is issued the server asks the person at the phone, on a page
  of its own, "Sign in on this phone?", with who is signing in and into
  which server. It is asked every time and never remembered. Only a
  "Sign in" in the browser that began the sign-in, with the page's one-time
  token (five minutes), leads to a code; "That wasn't me" sends the app
  `access_denied`. Nobody is made and no code exists until then.
- Sign-ins are kept in the database, so restarting the server signs nobody
  out.
- A new server prints a one-time setup link. Whoever opens it enters the
  first provider and, by signing in, becomes the administrator.

## Consequences

- A family without a provider has to run one. A compose file with Keycloak
  will make that one command.
- The app's redirect is a private-use scheme (`<application id>:/oauth`), as
  RFC 8252 allows. Any app on the phone can claim the same scheme and can
  start a sign-in of its own. PKCE does not stop that: it only keeps a code
  useless to an app that did not make the challenge, and the app that
  started the sign-in made its own. If the provider still has a session, it
  answers without the person seeing anything, and the code goes to that app
  (RFC 8252, section 8.6). PKCE does cover an app that merely intercepts the
  redirect of another app's sign-in.
- The consent page is what closes that gap: the person sees that a sign-in
  is about to finish and can refuse it. It is a plain form post, without
  JavaScript. The page carries `frame-ancestors 'none'`, and a
  `form-action` that allows the app's scheme, since Chrome applies
  `form-action` to the redirect after the post as well.
- Self-hosted servers each have their own address, and an app that is the
  same for every family cannot name them all in advance. Claimed https
  redirects (App Links) would need that address in the APK, so they cannot
  work here. Asking the provider to prompt (`prompt=login`) leaves it to
  the provider, and not every provider honours it. Consent on the server
  works with every provider and every phone.
- The check relies on the person reading the page. A malicious app can still
  start a sign-in and hope that the person approves it.
