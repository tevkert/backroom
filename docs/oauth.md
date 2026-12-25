# Connecting apps with OAuth

With OAuth on, a person connects an MCP client (Claude, Cursor, VS Code, the MCP Inspector) or the `backroom` CLI to the panel from their browser. Nobody copies a token by hand.

backroom serves a small OAuth 2.1 authorization server: the authorization code flow with PKCE (`S256`), and nothing else. Each approval mints an ordinary delegated token, `agent:user:42/oauth.<client>`. The token acts for the person who approved it, in the mode they chose, and never does more than that person can (see [Agents that act for a person](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/agents-and-cli.md#agents-that-act-for-a-person)). There are no refresh tokens and no JWTs: when a token expires, the app runs the flow again.

## Turning it on

OAuth needs the panel's web path: its consent page is in the panel. A panel built with `.no_web()` can't turn it on (boot fails).

```rust
BackroomPanel::new("main").oauth(|o| {
    o.max_mode(AccessMode::Standard)                 // the highest mode a person may grant (default Full)
     .max_ttl(Duration::from_secs(30 * 86_400))      // default 30 days; 1 hour to 366 days
     .max_per_user(20)                               // active connected apps per person (default)
     .roles(["editor", "support"])                   // who may connect apps; default: anyone the resolver admits
     .redirect_uris(["https://claude.ai/api/mcp/auth_callback",
                     "https://claude.com/api/mcp/auth_callback"])  // exact HTTPS callbacks you trust
     .registration(true)                             // dynamic client registration (default)
})
```

- **`APP_URL`** must be `https://host` (or `http://` on `localhost`, `127.0.0.1` or `[::1]` for development), with no path. Its origin is the base of every OAuth URL. Boot fails otherwise.
- **The issuer** is the panel: `{origin}{web_path}` (`https://app.example.com/admin`), or the origin for a lone panel at `/`. Each panel with OAuth is its own issuer, with its own clients and codes.
- **Migrate.** OAuth keeps its codes and clients in backroom's own tables, which `cargo run -- migrate` makes with the rest (see [Getting started](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/getting-started.md)).
- **`backroom:prune`** also deletes spent codes and grants, old rate-limit windows, and unused clients.

### What it serves

| Path | What |
| :--- | :--- |
| `/.well-known/oauth-authorization-server{web_path}` | RFC 8414 metadata, at the path-inserted address of the issuer. `backroom_resources` lists the panel's mounted `api` and `mcp` URLs. |
| `/.well-known/oauth-protected-resource{api path}` and `{mcp path}` | RFC 9728 metadata for each mounted surface (`…/api/admin/v2`, `…/api/admin/mcp`), naming the panel's issuer. |
| `{web_path}/authorize` | The consent page, in the person's panel session. A guest goes through your login and comes back. |
| `{web_path}/oauth/token`, `…/register`, `…/revoke` | Token exchange, RFC 7591 registration, RFC 7009 revocation. No session, no CSRF. Registration bodies may be at most 8 KiB, token and revoke bodies 16 KiB. |

A `401` from MCP or the Bearer API carries `WWW-Authenticate: Bearer resource_metadata="…", scope="mode:read_only"`, which is how MCP clients find the rest.

### Your app's CORS and logs

- **CORS.** The OAuth endpoints and the `.well-known` documents answer CORS themselves (`*`, never with credentials). Keep your app's `HandleCors` paths away from `{web_path}/oauth/*` and `/.well-known/*`. The default `api/*` with `web_path` `/admin` already does. If your `web_path` sits under `/api`, or your matcher is broader, exclude those two paths.
- **Access logs.** backroom never logs a code, verifier, client secret, grant or token, nor the URLs of the token, revoke, grant and callback endpoints. If your app enables the framework's access log, leave those paths out of it, or log paths without query strings.

## The consent page

The page shows which app is asking, where the answer goes, which surface it reaches (MCP or the API), the access mode (preselected as the app asked, else `standard`, and capped at `max_mode`) and the expiry. The person can rename the connection.

- **Allow** issues a one-time code, valid for 2 minutes and bound to the app, its redirect, the PKCE challenge and the surface.
- **Deny** sends the app `access_denied`.

A person may not allow while viewing the panel as someone else, while read-only, outside `o.roles`, or at their limit; they can still deny. Connected apps appear on the person's **Tokens** page with "Connected through …", and they can disconnect them there. That works even when they couldn't connect a new one today.

## Clients

- **`backroom-cli`** is built in: a public client whose only redirect is `http://127.0.0.1:<any port>/callback`. Any command-line program can send its id (a branded build of the CLI included), so the page names no product: it asks whether "a command-line application" may act for the person, in their language, shows it as an app on this computer and never as verified. Its connections appear on the Tokens page as "Command-line application" (translated with the panel's catalog key `oauth.cli`).
- **Other apps register** themselves (`POST {web_path}/oauth/register`). A client is public unless it asks for `client_secret_post` or `client_secret_basic`, which get a secret shown once. Registration is limited to 5 an hour per client (an IPv4 address or an IPv6 `/64` network) and 30 an hour overall. At 500 clients, the oldest never-used one is evicted.
- **Redirect URIs.** Loopback (`http://127.0.0.1`, `[::1]` or `localhost`, any port) is always allowed. Anything else must equal an entry of `redirect_uris(…)` exactly. A registration keeps the URIs it may use and drops the rest.

| Client | Registers | Configure |
| :--- | :--- | :--- |
| Claude (claude.ai, Claude Desktop) | `https://claude.ai/api/mcp/auth_callback`, `https://claude.com/api/mcp/auth_callback` | both URIs |
| VS Code | loopback, `https://vscode.dev/redirect`, `https://insiders.vscode.dev/redirect` | nothing (loopback), or the two HTTPS URIs |
| Cursor | loopback, `cursor://anysphere.cursor-mcp/oauth/callback`, an HTTPS callback | nothing (loopback), or the custom scheme |
| MCP Inspector | loopback callbacks | nothing |

The MCP TypeScript SDK's client flow is tested against the demo (`scripts/oauth-smoke.mjs`). Sign-in from each listed client hasn't been tried by hand yet.

## The CLI

```shell
backroom login --url https://app.example.com           # opens the browser (the panel at /admin)
backroom login --url https://app.example.com/support   # another panel
backroom login --url https://app.example.com --no-browser   # prints the page's address
backroom logout                                        # revokes the token, then forgets the profile
```

- **How it signs in.** `login` reads the panel's metadata (whose `issuer` must be the URL), takes the Bearer API from `backroom_resources.api` (same origin; a panel with MCP only has no browser login), validates that API's metadata, listens on `127.0.0.1:<random port>`, and opens the consent page with PKCE. It waits up to 5 minutes, checks the answer's `state` and `iss`, exchanges the code and saves the profile with `oauth = true` and its `api_base`.
- **Other ways in.** Panels without OAuth answer "this panel doesn't offer browser login": use `--token-prompt` (paste a token) or `--token-stdin` (CI).
- **Pasted tokens.** `login --api-base <URL>` names the Bearer API for a pasted token when it isn't `{origin}/api/admin/v2`. The base must be on the panel URL's origin. For one call, `backroom --url … --api-base … <command>` (or `BACKROOM_API_BASE`) uses a base without saving it; a browser login takes its base from the panel and refuses one.
- **Logging out.** `logout` finds the panel from the profile's `api_base`, and keeps the profile if the panel can't be reached; `--force` forgets it anyway, and the token stays active until it expires or is revoked on the Tokens page.

## Large files over MCP

When `{slug}_file` answers `too_large` over MCP, the error also carries a `download_url` valid for 5 minutes. The URL is the credential: it is bound to that stored file and the caller's token, and it stops working when the token is revoked, the person loses access, or the file is replaced. This works for every app with an `https` (or loopback) `APP_URL`, OAuth or not.

## Security model

- **Codes.** A code is used once. A replayed code revokes the token it minted. A request that can't prove it is the code's app (wrong verifier, redirect or client) leaves the code alone; a proven app naming another surface burns it.
- **Audience.** Tokens are bound to the surface they were issued for: an MCP token gets `401` on the Bearer API, and the reverse.
- **Live authority.** At the exchange, the person must still be admitted, not read-only and within `o.roles`. Afterwards the token holds the person's live authority, like any delegated token.
- **Framing.** The consent page can't be framed (`X-Frame-Options: DENY`, `frame-ancestors 'none'`) and sends no referrer. Your login page is yours to protect the same way, since a guest passes through it on the way to the consent page.
- **Body caps.** A registration body over 8 KiB, or a token or revoke body over 16 KiB, gets `413` `{"error":"invalid_request","error_description":"The request body is larger than N KB."}` with CORS and `no-store`, whether its length is declared (in any size, even above the framework's own limits; nothing is read) or found while reading. A registration over the cap gets the `413` even when registration is off, before the `404`. The 16 KiB cap is a policy limit: a valid form is far shorter, but one made unusually long by a long `APP_URL`, mount path, `resource` or redirect URI is refused past it. A form the framework's global `SpoofMethods` middleware fails to read before routing still gets the framework's reply.
- **Audit.** `oauth.client_registered`, `oauth.authorized`, `oauth.denied`, `oauth.code_replayed` and `file.downloaded` are recorded; `token.minted` and `token.revoked` say `via: "oauth"` and name the client.
