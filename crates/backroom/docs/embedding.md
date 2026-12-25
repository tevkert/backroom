# Embedding the panel's browser files

backroom serves its own browser UI: the SPA's files, the extension kit and the shell page that starts them. This guide is for serving those files from another server, for example a second backend that talks to backroom's API, or a CDN in front of the panel. The other server owns the dynamic HTML (the shell) and the request data (session, identity, language); the **distribution** gives it the static files, the two inline snippets, an example shell, the English catalog and a checker.

`npm run build` in backroom's `ui/` writes the distribution to `ui/dist/`:

```text
ui/dist/
  distribution.json             the manifest: every file, its role, size, SHA-256 and id
  distribution.schema.json      the manifest's JSON Schema (draft 2020-12)
  public/                       served at /vendor/backroom/
    app/app.js  app.js.br  app.js.gz  app.css  app.css.br  app.css.gz  inter-latin.woff2  inter-cyrillic.woff2
        core-<hash>.js  rolldown-runtime-<hash>.js  ChartView-<hash>.js  …   (each with .br and .gz)
        THIRD-PARTY-NOTICES.txt
    kit/v1/kit.js  kit.js.br  kit.js.gz
  authoring/kit/v1/             testing.js  kit.d.ts  abi.d.ts  testing.d.ts
  embed/                        theme.js  schema-prefetch.js  shell.example.html  lang/en.json  dist-check.mjs
```

The manifest names one build: `version` is the backroom crate version, `digest` is `sha256:` over the manifest itself without its `digest` key (sorted keys, no whitespace), and `protocol.contract` is the SHA-256 of the API contract the SPA was built against, so it says which server replies this SPA expects. The build writes no timestamps; rebuilding the same sources with the same Node gives the same `digest`.

## 1. Files

- Serve `public/` at `/vendor/backroom/` and nothing else. `authoring/` and `embed/` are never served; `distribution.json` isn't either.
- `app.js` is a small entry that imports the rest of the app: content-hashed **chunks** beside it in `app/` (`<name>-<8 characters>.js`). The ones it imports at once (the core and the bundler's runtime) are the manifest's `entries.preload`; the others (the charts, and screens few people open: Explore, Approvals, Audit) load with `import()` when first needed. Every `.js` and `.css` has a Brotli and a gzip sibling.
- `app.js.br` and `app.js.gz` are **representations** of `app.js`, not URLs of their own. They sit beside their file because that is where precompression-aware servers look (nginx `gzip_static` / `brotli_static`, Caddy's `precompressed`). A plain static server that would also answer `/vendor/backroom/app/app.js.br` shouldn't serve `public/` as is.
- The prefix `/vendor/backroom` is fixed (the manifest's `assetPrefix`). The build bakes it into the CSS (the fonts' URLs), extensions import the kit by its absolute URL, and the test harness maps that URL, so neither a different mount nor the bootstrap's `assetsBase` can move them.
- On backroom itself the prefix is reserved: a panel whose web path is `/vendor`, `/vendor/backroom` or a path below it is refused at boot (a root panel at `/` is fine). An app's own files below `public/vendor/backroom/` win over backroom's. backroom checks for that directory at boot, so restart the app after adding it; until then, the namespace root (`/vendor/backroom`, `/vendor/backroom/`) may answer as the static files do.
- `app/THIRD-PARTY-NOTICES.txt` holds the license of every third-party component the files carry: the npm packages bundled into the scripts, the code the bundler adds, Tailwind's generated CSS and the Inter fonts (SIL Open Font License). Whoever copies or serves the distribution passes it on with them; backroom serves it as `text/plain`. The manifest's `entries.notices` names the file and each component's `name`, `version`, `license` and `sha256` (of its section's license text), in the order of the file's sections. The list is reviewed: the build compares what it bundled with the inventory tracked in the repository (`ui/third-party.json`) and fails on a component missing from either side or a license text that changed, and it refuses a font or other asset the inventory doesn't name.
- Each file's manifest entry has a `role`: `public` (a browser fetches it; it has a `url`, `contentType`, `cache` rule and `encodings`), `authoring` (for extension authors' tooling) or `embedding` (for the server that renders its own shell).

## 2. URLs and caching

- Link `app.css`, `app.js` and the fonts with `?id=<the file's id>` from the manifest (the first 16 hex characters of its SHA-256).
- `cache: "versioned"` (`app.js`, `app.css`, the fonts and the notices): answer `Cache-Control: public, max-age=31536000, immutable` only when the query's `id` equals the file's `id`; otherwise `no-cache`.
- `cache: "immutable"` (the chunks): always `public, max-age=31536000, immutable`, whatever the query. The app imports them by their plain URL (`./core-<hash>.js`); the hash in the name changes with the bytes.
- `cache: "revalidate"` (the kit): always `public, no-cache`, with `X-Content-Type-Options: nosniff`, and never versioned. An import of `kit.js?id=…` and one of plain `kit.js` would be two modules with two registries.
- Each representation has a strong ETag: `"<id>"`, where the identity representation's `id` is the file's and each encoding's is its own. `If-None-Match` with a matching ETag answers `304` with `ETag`, `Cache-Control` and `Vary`.
- Send each file's `contentType` from the manifest.

## 3. Compression

- Choose `br`, `gzip` or identity from the request's `Accept-Encoding` by RFC 9110 qvalues; on a tie prefer `br`, then `gzip`, then identity. Answer `406` when the client refuses every available representation.
- Send `Vary: Accept-Encoding` on every answer, and `Content-Encoding` on a compressed one.
- A file with no `encodings` (the fonts are already compressed, and the notices are rarely read) has only its identity representation.

backroom's API replies aren't among these files: compressing them belongs to your proxy or your app, and [Deployment](deployment.md#4-compressing-the-apis-json) says how, and what it does to their `ETag`.

## 4. The shell

`embed/shell.example.html` is the shell backroom renders, with placeholders: `{{app.css}}`, `{{app.js}}` and `{{inter-latin.woff2}}` are the files' ids, `{{nonce}}` the request's CSP nonce, and `{{session_key}}` / `{{identity}}` / `{{schema_etag}}` values of the bootstrap. A test renders it through the same code as backroom's own shell, so its structure is the real one. In order:

- `<!doctype html>`, `<html lang="<locale>">`, `<meta charset="utf-8">`, the viewport, and a `<title>` with the brand in the page's language;
- the font preloads ([localized startup](#7-localized-startup-and-catalogs)), then a `<link rel="modulepreload" href="/vendor/backroom/app/<chunk>" nonce="…">` per file of `entries.preload`, so the chunks download beside `app.js` instead of after it (the example can't name a build's chunks: add these from the manifest);
- `<meta name="robots" content="noindex, nofollow">`, the bootstrap ([the bootstrap](#5-the-bootstrap)), the theme snippet and the schema-prefetch snippet, before `app.css`, so the manifest's request starts while the stylesheet still blocks the page; then `app.css`, the app's own stylesheets, then one `<script type="module" async>` per eager extension entry module (never one for a lazy entry, see [extensions](#9-extensions)), all before `</head>`;
- `<div id="root">` holding the `br-boot` spinner with `role="status"` and `aria-label` set to `loadingLabel`;
- `app.js` as `<script type="module">`.

Answer it with `Content-Type: text/html; charset=utf-8`, `Cache-Control: private, no-store` (the bootstrap is personal), `X-Frame-Options: DENY`, `Referrer-Policy: no-referrer` and a CSP that carries `frame-ancestors 'none'`.

## 5. The bootstrap

`<script type="application/json" id="backroom-bootstrap">` holds a JSON object matching the API contract's `Bootstrap` (`$defs/Bootstrap` in `contract.schema.json`).

**Write every `<`, `>` and `&` in the JSON as `\u003c`, `\u003e` and `\u0026`.** JSON allows those escapes anywhere in a string, so `JSON.parse` gives the values back unchanged, and no value (a brand of `</script><script>…`, a label of `<!--`) can close the element or open another. Writing them unchanged is unsafe, whatever escaping the JSON serializer does for quotes.

The keys:
- `panel`: the panel's id. `apiBase`: the session API's base path. `webPath`: the panel's web path. `assetsBase`: `/vendor/backroom` (informational; it can't move the files, see [files](#1-files)).
- `brand`, `logo` (a path on the same host or an `https` URL), `accent` (`#rgb` or `#rrggbb`), `environment` (`{label, warning}`), `logoutUrl`: what the panel shows.
- `session_key`: an opaque string per session and identity that the SPA keys its caches by, so two sign-ins in one browser never share them. Never the session id itself.
- `identity`: the identity the page was rendered for (`null` without a signed-in viewer). The SPA sends it back ([session, identity and language](#8-session-identity-and-language)).
- `schema_etag`: the `ETag` that `{apiBase}/schema` answers this request's session and identity with, byte for byte, or `null`. When the copy of the manifest the tab stored has that tag, strong or weak (`W/"<hash>"`, as a compressing proxy hands it over; see [compressing the API's JSON](deployment.md#4-compressing-the-apis-json)), the SPA and the prefetch snippet use it without asking. A missing or malformed tag never counts as a match. A server that can't compute it sends `null` (the SPA then revalidates as before); a wrong tag shows a stale manifest until the next revalidation.
- `locale`, `locales` (the language menu, English first), `catalogUrl` ([localized startup](#7-localized-startup-and-catalogs)), `loadingLabel` (the spinner's label in the page's language).
- `panels` (the panel switcher, when this person may enter more than one), `banner` (`{body, etag}`, the first frame's banner) and `extensions` (the panel's extensions): present only when they apply.

## 6. Nonce

- Every executable `<script>` (the two snippets, `app.js`, the extension modules), every `<link rel="stylesheet">` and every `<link rel="modulepreload">` carries the request's CSP nonce, attribute-escaped. The JSON bootstrap and the font preloads carry none. The SPA reads the nonce back from the page's own nonced elements for the lazy entries it inserts ([extensions](#9-extensions)), so keep it readable: the `nonce` attribute or property of a `<script>` or `<link>` in the document.
- A server that pins scripts by hash instead copies the snippets' `cspHash` from the manifest: it is `sha256-<base64>` over `embed/theme.js` and `embed/schema-prefetch.js`, byte for byte, which are the exact bytes backroom inlines. Insert them with no added whitespace.
- The chunks need nothing more from a nonce-based `script-src`: a module script loaded with the nonce passes it on to what it imports, statically or with `import()`. A CSP without nonces must allow the chunks' URLs (`'self'`, or `/vendor/backroom/app/`). A policy with `'strict-dynamic'` allows them through the nonced `app.js`.
- A CSP that blocks the theme snippet costs only the dark theme on the first paint; one that blocks the prefetch snippet costs only the head start on the panel's schema.

## 7. Localized startup and catalogs

- `lang`, the `<title>` and `loadingLabel` are in the page's language.
- The font preloads: `inter-latin.woff2` always, and `inter-cyrillic.woff2` too for `ru`, `uk`, `be`, `bg`, `sr`, `mk`, `kk` and `ky` (the manifest's `entries.fonts` names the files with their `script`).
- `catalogUrl` is `null` for English. Otherwise it names a catalog: a JSON object with the keys of `embed/lang/en.json`, translated, served with no session as `public, max-age=31536000, immutable` under a content-hashed name (backroom uses `{webPath}/lang/{locale}.{hash}.json`). `embed/lang/en.json` is the key set to translate.

## 8. Session, identity and language

- The SPA calls `apiBase` on the same origin with cookies.
- When `identity` is set, it sends `X-Backroom-Identity: <identity>` on each request, and adds `?identity=` to session API URLs the browser loads itself (an image, a download).
- It sends `X-XSRF-TOKEN` from the `XSRF-TOKEN` cookie on writes, and treats a `403` with `X-CSRF-Error: token-mismatch` as a stale page ("reload"), not a refusal.
- It listens on the `backroom` `BroadcastChannel` for a sign-out or an identity change in another tab.
- `POST {apiBase}/locale` with `{"locale": "<code>"}` sets the `backroom_locale` cookie (a year, `SameSite=Lax`, `HttpOnly`, path the web path); `{"locale": null}` clears it ("Browser default"). Both answer `204`.

## 9. Extensions

- Each eager extension entry module is a `<script type="module" async>` after the app's stylesheets, with the nonce. Their files are served at `/vendor/backroom/ext/{panel}/{extension}/{path}`, with `?id=` like the app's files.
- A lazy entry (`.lazy_module(..)`) has no `<script>` in the shell. The bootstrap lists it under its extension as `lazy: [{ url, elements }]` (with `lazy_only: true` on an extension that has no eager entry), and the SPA inserts `<script type="module" src="{url}">` itself, with the page's nonce, when a form needs one of its elements. Its URL is versioned and served like an eager entry's, so a CSP that allows the eager entries allows it: same origin, same path, no inline script and no computed `import()`.
- Extensions import the kit by its fixed URL, `/vendor/backroom/kit/v1/kit.js`.
- Authoring tooling: `testing.js` (the jsdom harness) imports `./kit.js` from its own directory. Tooling other than `backroom:extension` stages `public/kit/v1/kit.js` beside `authoring/kit/v1/*` in one directory, as `extensions/_kit/` does ([Extensions](extensions.md)).

## 10. Checking what you serve

`embed/dist-check.mjs` needs Node 22 and nothing else:

```text
node embed/dist-check.mjs --dir <your copy of ui/dist> [--expect <the build's distribution.json>]
node embed/dist-check.mjs --url https://admin.example.com --manifest distribution.json
```

- `--dir` recomputes every file's size and SHA-256, decodes every encoding against its file, checks the snippets' `cspHash`, the CSS's and scripts' references to other public files and their `?id=` (a script's import of a chunk resolves to an `immutable` file), that every `.js` and `.css` has its `br` and `gzip` encodings, that `entries.preload` is exactly what `app.js` imports up front, and refuses a file the manifest doesn't list. It also holds the notices to the manifest: a section for each component in `entries.notices` and no other, and a listed component for what the files show they carry (a stylesheet's or script's legal banner, `/*! <name> v<version> | …`, and the fonts' OFL-1.1), and each section's text against the component's `sha256`. A copy that drops a notice from the file and the manifest alike passes the first rule; `--expect` with the build's manifest catches that, as the crate check does.
- `--url` sends a `HEAD` per public URL and per encoding and compares the `ETag` with the manifest's `id`, plus `Content-Encoding`, `Content-Type` and `Cache-Control`, and checks that the authoring files, the manifest, the siblings as URLs and an unknown path answer `404`. It proves which build a running server sends without downloading it.

Each prints one line per problem, `<code> <path>: <detail>`, and exits 1 if there is any. The codes: `manifest.*` (the manifest), `file.*` and `encoding.*` (missing, changed or unexpected files), `path.*` (a public file that can't be served), `ref.*` (a reference that names no file or the wrong `id`), `notice.missing`, `notice.unlisted` and `notice.changed` (the third-party notices), `snippet.csp`, `protocol.*` and `http.*` (`--url`).
