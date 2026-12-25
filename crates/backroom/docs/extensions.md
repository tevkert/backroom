# Extensions

An extension is your own JavaScript in the panel: [Custom Elements](https://developer.mozilla.org/en-US/docs/Web/API/Web_components/Using_custom_elements) that replace a field's control, a widget's body, a page's body or a resource's list, Details tab or part of its forms ([screens](#screens)), or that stay on every screen beside the panel's own UI (a shell element). backroom loads the modules, hands each element its data as properties, and gives it a `host` to call back with. Until a tag is defined, and for good after one throws, the built-in UI shows instead.

This guide is the reference for ABI 1. Most elements are written on backroom's extension kit ([quick start](#quick-start-with-the-kit)), which handles the contract's plumbing; the contract itself follows it, for raw elements and for reference. The demo's extensions (`examples/demo-app/extensions/demo/` and `extensions/guide/`) are written on the kit and use every part of it.

## Trust and security

- **It's your code.** An extension is compiled into your binary (`laravel::embed!`) and served from the panel's own origin. It runs in the page with the signed-in person's session, as backroom's SPA does, and can do whatever they can through the API. backroom doesn't sandbox it, so review it as you would a route. Never load third-party code through it.
- **What backroom bounds.** `host.api` stays under the panel's API path (`apiBase`), never follows a redirect, and refuses the session's identity and credential routes (`/locale`, `/impersonation`, `/oauth/authorize`, `/tokens` and below). `host.navigate` stays under the panel's path and goes through the router. `host.toast` shows text, never HTML. An action an element starts always shows its modal and waits for a click, and a revealed secret never reaches the element.
- **What it can't see.** MCP and agents never see an element or a tag: `x-admin.element` and the item and page `element` keys are presentation-only, and backroom strips them from every MCP schema.
- **The files are public.** Like `/vendor/backroom/app`, the extension route needs no sign-in: anyone who knows a URL can read the file. Never put a secret, a key or private data in an extension.
- **Served strictly.** Files are served at `/vendor/backroom/ext/{panel}/{extension}/{path}` with a fixed MIME type (`text/javascript` or `text/css`), `X-Content-Type-Options: nosniff`, a strong ETag and no cookies. Only `.js`, `.mjs` and `.css` files are served.

## Registering an extension

```rust
BackroomPanel::new("shop").extension(
    Extension::new("geo", laravel::embed!("extensions/geo"))
        .abi(1)
        .module("geo.js")
        .stylesheet("geo.css")
        .element("geo-picker")
        .element("geo-map")
        .element("geo-board")
        .shell_element("geo-tour")                    // on every screen, for every signed-in person
        .shell_element_for("geo-alerts", ["ops"]),    // on every screen, for holders of `ops`
)
```

- **`id`**: lowercase letters, digits and `-`, starting with a letter, at most 32 characters, once per panel.
- **`.abi(1)`** is required. It is the contract in this guide; a later ABI would be a new number.
- **`.module(path)`**: an entry module, loaded on every page of the panel as `<script type="module" async>`, under the page's CSP nonce when it has one. Entries run in no fixed order: share code by `import`, not by load order.
- **`.lazy_module(path, tags)`**: an entry module the shell doesn't load. The SPA loads it, once per page and under the page's nonce, when a create or edit form shows a panel or group bound to one of `tags` with [`.form_element(..)`](#form-elements), or a page shows a [screen](#screens) with one, so no other page downloads it. It declares `tags`, which only form elements and screens may use. Eager and lazy entries together: one to four. An extension may have only lazy entries; it then declares no `.element(..)` or shell element (nothing would define them), and its stylesheets wait for the first form or screen that needs one of its tags.
- **`.stylesheet(path)`**: up to four. backroom doesn't add them to the document: each element links them into its own shadow root (`host.stylesheets`, below).
- **`.element(tag)`**: every tag the extension defines for fields, widgets, pages, form elements and screens. A tag starts with `<id>-`, is lowercase, is at most 64 bytes and is a valid custom element name. An extension declares 1 to 32 tags in all, shell elements included.
- **`.shell_element(tag)` / `.shell_element_for(tag, roles)`**: a [shell element](#shell-elements). Don't also declare it with `.element`.
- **Paths** are relative to the embedded directory: letters, digits, `.`, `_`, `-` and `/`, with no `..`, hidden segments or empty segments.
- **`build.rs`.** The files are embedded at compile time; an edited file rebuilds, but a new or removed one isn't picked up unless `build.rs` says `println!("cargo::rerun-if-changed=extensions");`.

Boot refuses a bad id, a missing ABI, a bad or duplicate tag, a missing or misnamed file, an element referenced anywhere on the panel that no extension on it declares, a shell element used by a field, widget or page, a `shell_element_for` with no role, and more than four shell elements on a panel. `backroom:inspect --extensions` lists each extension and, per tag, where it's used:

```text
geo (ABI 1): modules geo.js; stylesheets geo.css
  element geo-picker: field shops.location, action shops.relocate.location
  element geo-map: widget stores
  element geo-board: page map
  element geo-tour: shell, every viewer
  element geo-alerts: shell, roles ops
```

A lazy entry adds `lazy geo-pricing.js: geo-pricing` to the extension's line (`"lazy_modules"` and the tag's `"lazy"` in `--json`).

### Caching

The shell adds `?id=<16 hex>` (a hash of the file) to each module and stylesheet URL. A request with the matching `id` is `immutable` for a year; anything else (a relative `import`, an old `id`) is `public, no-cache` and revalidates with the ETag.

### Never import an entry module

The page loads an entry as `geo.js?id=…`. An `import './geo.js'` is another URL, so the module would run twice (a raw element's second `customElements.define` throws). Put each element and shared code in files that aren't entries (`geo-picker.js`, `words.js`), import them from the entry, and never import one entry from another, eager or lazy.

## Choosing an extension

| You want | Use | backroom keeps |
| :--- | :--- | :--- |
| fields side by side, untitled groups | native layout (`f.row`, `f.group`: [Rows and groups](resources-and-fields.md#rows-and-groups)) | everything |
| one field's control | a field element (`.element(tag)`: [Fields](#fields)) | the form, the other fields |
| several fields edited as one control | a form element (`.form_element(tag)` on a panel or group: [Form elements](#form-elements)) | the draft, Save, Preview, errors, the other panels |
| a list as a board or map, a record as a review, a composer | a screen (`o.screens(..)`: [Screens](#screens)) | the page around the body, the reads and writes, the standard body beside it |
| a page of its own | a page element (`Page::element`: [Pages](#pages)) | the page's reads |

Pick the smallest one that does the job: each larger one leaves more to your element (labels, keyboard, focus, the layout at every width).

## Quick start with the kit

backroom serves a small library at `/vendor/backroom/kit/v1/kit.js` (about 2 KB gzipped, from the panel's own origin, revalidated on each load) that does what every element would otherwise write by hand: the seam's properties, batched renders, styling under the page's nonce, and a signal per connection. Raw elements keep working; the kit is a library over ABI 1, not a new ABI.

**Generate an element and its test:**

```text
cargo run -- backroom:extension geo-picker --kind field     # field, widget, page, shell or display
cargo run -- backroom:extension geo-pricing --kind form     # a form element
cargo run -- backroom:extension geo-board --kind screen --mode index    # or detail, or form
```

For a field, widget, page, shell or display element it writes `extensions/geo/geo-picker.js` (an element on the kit), `extensions/geo/geo.js` (the entry, when missing; otherwise it prints the `import` line to add), `extensions/_tests/geo-picker.test.mjs`, a version-stamped copy of the kit's declarations and test harness in `extensions/_kit/`, and `extensions/jsconfig.json` (once, never overwritten). It refuses to overwrite an element or a test, and prints the Rust to register it:

```rust
Extension::new("geo", laravel::embed!("extensions/geo")).abi(1).module("geo.js").element("geo-picker")
```

A form element or a screen is a lazy entry of its own: the generator writes no `geo.js` and never edits one (when it exists, it says not to import the new file from it), and prints a lazy registration and where to bind the tag (`.form_element(..)` on a panel or group, or `o.screens(..)` for the mode):

```rust
Extension::new("geo", laravel::embed!("extensions/geo")).abi(1).lazy_module("geo-pricing.js", ["geo-pricing"])
```

An extension has at most four entry modules, so several form elements and screens usually share one lazy module that imports each element's file (`.lazy_module("geo-forms.js", ["geo-pricing", "geo-board"])`). The form and screen starters draw every member or value they get, show each move's outcome, and come with a test for the happy path and each [state](#testing-the-states).

**Generated files:**

| File | Whose |
| :--- | :--- |
| `extensions/<id>/<tag>.js`, `extensions/_tests/<tag>.test.mjs` | yours: written once, never overwritten |
| `extensions/<id>/<id>.js` (the eager entry, for field, widget, page, shell and display elements) | yours: written when missing |
| `extensions/jsconfig.json` | yours: written once |
| `extensions/_kit/` | backroom's: each run brings it up to date, `--check` compares |
| `extensions/_types/<panel>/<resource>.d.ts` | backroom's: `--types` rewrites it, `--types … --check` compares ([types](#authoring-with-types)) |

`_tests/`, `_kit/` and `_types/` sit beside the extension's directory, never in it, because `laravel::embed!` serves every script under it. After upgrading backroom, `backroom:extension` with no tag brings `_kit/` up to date, and `backroom:extension --check` exits 1 while it's stale (for CI).

`_kit/` is the only place the harness and the declarations come from: backroom serves only `kit.js` itself, and `/vendor/backroom/kit/v1/testing.js` and the `.d.ts` files answer `404`. `testing.js` imports `./kit.js` from its own directory, so other tooling that copies the harness out of backroom's build stages `ui/dist/public/kit/v1/kit.js` beside `ui/dist/authoring/kit/v1/*`, as `_kit/` does (see [Embedding](embedding.md)).

**Run the test** with Node 22.15 or later (the harness maps the kit's URL with `module.registerHooks`) and `jsdom`:

```text
npm i -D jsdom
node --test "extensions/_tests/*.test.mjs"
```

**Types in an editor.** The generated `jsconfig.json` points the kit's URL at `_kit/kit.d.ts`, so VS Code (or `tsc -p extensions/jsconfig.json`) checks your elements against ABI 1: each seam's properties, the host's members and the payloads, with this guide's sentences as hovers.

### `defineElement(tag, spec)`

```js
import { defineElement, emitChange, h, paths } from '/vendor/backroom/kit/v1/kit.js'

defineElement('geo-zoom', {
  seam: 'field',                           // 'field', 'widget', 'page' or 'shell': declares its properties, `host` and `context`
  props: [],                               // more properties, for a nested element or one of no seam
  styles: 'button { min-width: 2rem }',    // the element's own CSS, before the extension's stylesheets
  connected(el, signal) {},                // each connection, before its first render
  disconnected(el) {},                     // each disconnection, after `signal` aborted
  render(el, { first, changed, signal }) {
    if (first) {
      const input = h('input', { type: 'number', oninput: () => emitChange(el, Number(input.value)) })
      el.shadowRoot.replaceChildren(
        h('button', { type: 'button', onclick: () => emitChange(el, (Number(el.value) || 0) - 1) }, '−'),
        input,
        h('button', { type: 'button', onclick: () => emitChange(el, (Number(el.value) || 0) + 1) }, '+'),
      )
    }
    const input = el.shadowRoot.querySelector('input')
    if (el.shadowRoot.activeElement !== input) input.value = el.value ?? ''
    for (const control of el.shadowRoot.querySelectorAll('input, button')) control.disabled = el.disabled || el.readOnly
    input.setAttribute('aria-label', el.context.field)
  },
})
```

- **A tag defined once.** A second `defineElement` for a defined tag returns the first class, so a module loaded twice never throws.
- **Properties** are accessors on the prototype, never fields on the element, so nothing hides an `HTMLElement` member; a prop named like one (`title`, `remove`) throws at definition. Sets before the element connects only store; the first render runs synchronously in `connectedCallback`, with every property present. After that, the sets of one task render once, in a microtask, with their names in `changed`.
- **`render`** builds on `first` and updates after. Keep per-element state in a `WeakMap` keyed by the element, or in the DOM, rather than in fields on it.
- **`signal`** aborts when the element disconnects: pass it to `addEventListener` on `document` or `window`, and to `host.api(path, { signal })`. A reconnection gets a new one and renders again, with `first` false.
- **Styling.** The shadow root is open, delegates focus, and gets `:host { display: block }`, then `styles`, then the extension's stylesheets: adopted from `host.adoptedStyleSheets` when the browser can, otherwise a `<style>` and `<link>`s under `host.nonce`, with the element hidden until each link loads or fails (at most 4 s). Override `display` in `styles`.
- **Errors.** A throw in the first render leaves `connectedCallback`, so backroom shows the built-in UI for that tag, as for a raw element. A throw in a later render goes to the window's `error` event (`reportError`) and the element stays.

### `defineDisplay(tag, spec)`

A [display element](#display-elements) on the kit: `defineElement` with no seam. It declares `value`, `label`, `schema`, `context` and `host` (and `spec.props`), and keeps the same registration, batching, connection and error rules.

```js
import { defineDisplay, h } from '/vendor/backroom/kit/v1/kit.js'

defineDisplay('geo-area', {
  styles: '.unit { color: var(--muted-foreground) }',
  render(el, { first }) {
    if (first) el.shadowRoot.replaceChildren(h('span', { class: 'figure' }), h('span', { class: 'unit' }, ' km²'))
    el.shadowRoot.querySelector('.figure').textContent = el.label ?? String(el.value ?? '—')
  },
})
```

- **Inline.** Its base style is `:host { display: inline-block; max-width: 100%; vertical-align: middle }`, so it sits in a table cell, a line of text or a link. An extension stylesheet with its own `:host { display: block }` overrides it: scope that rule, or add `:host([data-backroom-display]) { display: inline-block }` after it.
- **Shared sheets.** The base and `styles` sheets are built once per window and adopted by every element of the tag (a list of 50 rows builds two sheets, not 100). Treat them as read-only.

### `defineFormElement(tag, spec)`

A [form element](#form-elements) on the kit: it declares `form`, `context` and `host` (and `spec.props`), and keeps `defineElement`'s registration, batching and connection rules.

```js
import { defineFormElement, h } from '/vendor/backroom/kit/v1/kit.js'

defineFormElement('geo-pricing', {
  styles: 'label { display: grid; gap: 0.25rem }',
  render(el, { first }) {
    if (first) {
      const input = h('input', { inputmode: 'decimal', oninput: () => el.form.setDraft('price', input.value) })
      el.shadowRoot.replaceChildren(h('label', null, 'Price', input))
    }
    const price = el.form.fields.price
    const input = el.shadowRoot.querySelector('input')
    input.disabled = !price?.writable
    if (el.shadowRoot.activeElement !== input) input.value = price?.draft ?? String(price?.value ?? '')
  },
  focus(el, name) {
    el.shadowRoot.querySelector('input').focus()
    return name === 'price'
  },
})
```

- **Ready.** The kit calls `form.ready()` after the first render that doesn't throw, once the element's stylesheets apply (a linked stylesheet holds it until it loads). With `ready: 'manual'` the element calls `el.form.ready()` itself; a call made before the stylesheets apply is held until they do.
- **Declines.** A later render that throws calls `form.decline()` with the error, and the standard fields take over.
- **`focus`** becomes the element's `focusField(name, path)`: focus that member's control and return `true` when focus landed.
- **Handlers read `el.form`.** Each change brings a new `form` snapshot; a handler made on the first render reads the current one when it runs.

### `defineScreen(tag, spec)`

A list or Details [screen](#screens) on the kit: `mode: 'index'` declares `page`, `refresh`, `ready`, `decline`, `context` and `host`; `mode: 'detail'` declares `detail` in place of `page`. It keeps `defineElement`'s registration, batching and connection rules. A create or edit screen is a form element: write it with `defineFormElement`.

```js
import { defineScreen, h } from '/vendor/backroom/kit/v1/kit.js'

defineScreen('geo-board', {
  mode: 'index',
  styles: '.lane { display: grid; gap: 0.5rem }',
  render(el) {
    const { page } = el
    const card = (row) => h('li', null, String(row.values.title),
      ...row.moves.map((move) => h('button', { type: 'button', disabled: move.refusal !== null || page.state !== 'ready', title: move.refusal ?? '', onclick: () => move.run() }, move.label)))
    el.shadowRoot.replaceChildren(...['draft', 'published'].map((status) =>
      h('ul', { class: 'lane', 'aria-label': status }, ...page.rows.filter((row) => row.values.status === status).map(card))))
  },
})
```

- **Ready.** As `defineFormElement`: the kit calls `el.ready()` after the first render that doesn't throw, once the stylesheets apply; `ready: 'manual'` leaves it to the element, and an early call is held until they do. A later render that throws calls `el.decline()` with the error.
- **`el.ready` and `el.decline`** are one function each per element, so a handler that kept them still reaches the current page.

### `h`, `emitChange` and `paths`

- **`h(tag, attrs?, ...children)`** creates an element: `on*` attributes add listeners, `class` sets `className`, `true` sets an empty attribute, and `false`, `null` and `undefined` leave it out. Children may be nested arrays; `null`, `undefined` and `false` are skipped. Give `<style>` and `<link>` the `nonce` yourself.
- **`emitChange(el, value)`** dispatches a field's `backroom-change` with `{ value }`.
- **`paths`** builds the panel's paths as the SPA does: a record id is encoded, and a slug, collection route or action name goes in as the manifest gives it (they're plain identifiers). `paths.api.list(slug, query?)`, `.record(slug, id)`, `.collection(slug, op, query?)` and `.action(slug, name)` for `host.api`; `paths.spa.list(slug, query?)`, `.create(slug)`, `.record(slug, id)` and `.edit(slug, id)` for `host.navigate`. A query starts with `?`.

### Testing with the harness

`_kit/testing.js` (`testing.d.ts` beside it) runs an element in [jsdom](https://github.com/jsdom/jsdom) without backroom:

```js
import assert from 'node:assert/strict'
import { after, test } from 'node:test'
import { JSDOM } from 'jsdom'
import { fakeHost, mount, setupDom } from '../_kit/testing.js'

const dom = setupDom(JSDOM)          // first: the element module defines its tag when it loads
after(() => dom.cleanup())
await import('../geo/geo-zoom.js')

test('geo-zoom steps', async () => {
  const host = fakeHost()
  const zoom = await mount('geo-zoom', { seam: 'field', host, props: { value: 2 }, context: { field: 'zoom' } })
  zoom.el.shadowRoot.querySelectorAll('button')[1].click()
  assert.deepEqual(zoom.events('backroom-change').map((event) => event.detail), [{ value: 3 }])
  zoom.unmount()
})
```

- **`setupDom(JSDOM, { url?, viewport? })`** opens a window, installs its globals (`window`, `document`, `HTMLElement`, `customElements`, `AbortController`, `sessionStorage` and the like), and maps the kit's URL to `_kit/kit.js`. `cleanup()` restores the globals and closes the window. A module defines its tags once per process, so load your elements into one window per test file.
- **`fakeHost(options?)`** is a frozen host with every ABI 1 member that records what the element asked for (`calls`, `toasts`, `navigations`, `actions`, `modals`) instead of doing it. `api(path, init)` answers a `Response` as it is, any other value as JSON `200`, and `undefined` as `404`; `upload`, `landmark` and `headerSlot` are there only when given. It refuses a path as backroom's host does (`HostError('invalid_path')`).
- **`mount(tag, { seam?, props?, context?, host?, parent? })`** sets `host`, `context` (the seam's defaults under yours) and `props` as properties, appends the element and lets its renders run. The result has `el`, `host`, `set(props)` (sets, then settles), `events(name)` and `unmount()`.
- **`settle()`** waits one macrotask, for queued renders and promise chains.
- **`fakeDisplayHost({ nonce?, stylesheets?, adoptedStyleSheets? })`** is a frozen display host: those three and `abi`.
- **`fakeForm(fields, { busy?, readOnly?, mode?, options? })`** is a form binding over plain entries (`{ price: { value: '1.00', schema: { type: 'string', 'x-admin': { kind: 'decimal' } } } }`): `set` and `setDraft` check values as backroom does and apply them to its own copy, `reset` restores the start, `options` answers with `options(name, text)` (no choices by default), and `calls`, `readied` and `declined` record what the element did. `retire()` makes every later call answer `stale`.
- **`mountForm(tag, { form?, context?, host?, props?, parent? })`** mounts a form element as backroom does (`host`, `context` and `form` before it connects) and returns `el`, `form`, `host`, `update(form)` (re-assigns `form`, as backroom does after a change, then settles) and `unmount()`.
- **`fakePage(rows, { state?, error?, page?, hasMore?, fields?, readOnly? })`** is a frozen `ScreenPage` over plain rows (`{ id, values, labels?, links?, tone?, truncated?, moves? }`). A move is `{ action, label?, refusal?, result? }`: its `run()` makes backroom's checks (`stale` once retired or when the page isn't `ready`, `unavailable` with a refusal, `read_only`, `busy` while another is open) and then answers `result` (`done` by default, or a function). `runs` records each call; `retire()` makes every later move `stale`, as a new query does.
- **`fakeRecord(values, { id?, labels?, links?, inline?, truncated?, pending?, actions?, files?, state?, error?, readOnly? })`** is a frozen `ScreenDetail`: `record` is `null` unless `state` is `ready`, `actions` are moves as on `fakePage`, and `fileUrl` answers the URL given in `files` for a field with a value (`download=1` added on request) until the snapshot is retired.
- **`mountScreen(tag, { mode, page?, detail?, context?, host?, props?, parent? })`** mounts a screen as backroom does (`host`, `context`, `ready`, `decline`, `refresh` and the snapshot before it connects) and returns `el`, `host`, `readied`, `declined` (the reason, `null` for none, `undefined` when it didn't), `refreshes`, `update(next)` (sets a new snapshot, retiring a replaced fake record's `fileUrl`, then settles) and `unmount()`.
- **`mountDisplay(tag, { props?, context?, host?, parent? })`** mounts a display element as backroom does: `host` (a `fakeDisplayHost()` by default), `context` (`placement: 'index'` and the rest of a display context under yours) and `props` (`value` and `label` `null`, `schema` `{}` by default) before it connects. It returns `el`, `host`, `set(props)` and `unmount()`, and fails the test when a bubbling or composed `backroom-*` event is dispatched on the element. It listens on the element itself, so an event that never reaches the element isn't caught.
- **`scenario(fake, state, names?)`** copies a `fakeForm`, `fakePage` or `fakeRecord` in a state an element meets in backroom: `restricted`, `pending`, `missing` or `stale` ([Testing the states](#testing-the-states)).

## Writing and testing elements

### Authoring with types

`backroom:extension --types <resource>` writes `extensions/_types/<panel>/<resource>.d.ts`: the resource's values, actions, screens and form elements as TypeScript, from the panel's declarations (it calls nothing: a provider's choices aren't listed). Give `--panel <id>` when the app has several panels; with one, the file still goes under its id. `--dir` names another extensions directory.

```text
cargo run -- backroom:extension --types products              # extensions/_types/main/products.d.ts
cargo run -- backroom:extension --types products --check      # exits 1 when it's stale (for CI)
```

An app with several panels names one (`--types products --panel main`): each panel's declarations can differ.

- **What's in it.** `Values` (every value a list row or record can carry, by field), `RowAction` and `DetailAction` (the action names offered there); per declared screen its values or fields, its props and a spec alias (`IndexValues`, `Index`, `IndexSpec`; `DetailValues`, `Detail`, `DetailSpec`; `CreateFields`, `Create`, `CreateSpec`; `EditFields`, `Edit`, `EditSpec`; and when one element serves both form screens, `FormFields`, `Form` and `FormSpec`, whose members take either form's values); and per bound panel or group `BindingFields`, `Bindings` and `BindingSpecs`, keyed by the panel's title or the group's key. Keys are quoted and sorted, and each has the field's label and who may read or write it as a hover. An integer is `number | { digits }`, a decimal a string, an enum its values.
- **In plain JS**, one JSDoc line types a spec: each starter carries it in a comment under the kit's own typedef, which it replaces (two `Spec` typedefs don't compile).

  ```js
  /** @typedef {import('../_types/main/products.js').BindingSpecs['Pricing']} Spec */
  defineFormElement('geo-pricing', /** @type {Spec} */ ({ render(el) { el.form.set('price', '12.50') } }))
  ```

  **In TypeScript**, `import type { Detail, DetailSpec } from '../_types/main/products.js'`.
- **What a type can't say.** The file is one per panel and resource, for every role: a person gets these names or fewer (a field they can't read is absent, never `null`), only `writable` says what they may change now, and a choice list isn't enumerated. Test the smaller cases with the [harness's states](#testing-the-states).
- **Commit it or generate it.** Commit `_types/` and run `--types … --check` in CI (mark it `text eol=lf` in `.gitattributes`, so the check compares the same bytes everywhere), or ignore it and generate it before type-checking. A bundler's output directory under `extensions/` isn't source: exclude it in `jsconfig.json` (`"exclude": ["catalog"]`), or start the file with `// @ts-nocheck`.
- `--types` writes only the types file: it never touches an element, a test, an entry, `jsconfig.json` or `_kit/`, and says when `_kit/` needs a refresh (the types import its declarations).

### Checking the actor's access

`backroom:inspect <resource> --kind human --role ops` shows what that person gets: the fields, the layout's bindings and the screens (`dropped` optional fields, `omitted` modes and why, the form's `native` remainder). The harness's `restricted` and `missing` states test an element against it. Nothing in an element is a permission check: the server decides every read and write, and an element only draws what it was given.

### Testing the states

The form and screen starters' tests cover each state with `scenario`, on top of the happy path:

```js
import { fakeForm, fakeRecord, mountForm, mountScreen, scenario } from '../_kit/testing.js'

const form = fakeForm({ price: { value: '1.00', schema: { type: 'string', 'x-admin': { kind: 'decimal' } } } })
const readOnly = await mountForm('geo-pricing', { form: scenario(form, 'restricted', ['price']) })   // set → not_writable
const waiting = await mountForm('geo-pricing', { form: scenario(form, 'pending') })                  // busy until update(form)
const without = await mountForm('geo-pricing', { form: scenario(form, 'missing', ['price']) })      // the member is absent
const retired = await mountForm('geo-pricing', { form: scenario(form, 'stale') })                   // every call answers stale

const record = fakeRecord({ name: 'Mug', cost_cents: 525 }, { actions: [{ action: 'restock' }] })
const sheet = await mountScreen('geo-sheet', { mode: 'detail', detail: scenario(record, 'restricted', ['cost_cents']) })
```

| State | A form | A page | A record |
| :--- | :--- | :--- | :--- |
| `restricted`: may read, not write, or reads less | the named members (all without names) aren't writable: edits answer `not_writable` | the named optional fields leave `page.fields` and every row; named moves leave every row | the named fields leave the record and `fileUrl` answers `null` for them; named actions leave it |
| `pending`: not the editor yet, or the first read | edits answer `busy` until the test `update`s with another form; `form.busy` stays `false`, as backroom's (it means a save in flight) | `state: 'loading'`, no rows | `record: null`, `state: 'loading'` |
| `missing`: absent, not refused | the named members leave `fields`: edits answer `unavailable` | the named optional fields leave every row (they stay in `page.fields`) | the named fields leave the record |
| `stale`: a retired mount or snapshot | every call answers `stale` | `state: 'stale'`; every move refuses `stale` | every action refuses `stale`; `fileUrl` answers `null` |

The codes are backroom's, in its order (`stale`, `unavailable`, `read_only`, `busy`, `not_writable`, then the value), so a fake never answers one backroom can't. Each copy is new and frozen; `stale` also retires the fake it copies, as backroom retires a mount. Calls go to the fake's own log with their result (an `options` read's once its reply comes). Retiring a snapshot (an unmount, a record's update, or `stale`) retires that snapshot only, except `stale`, which retires the fake and every copy; a move or an `options` read still waiting then answers `stale` at once, as backroom's do. `names` is typed by the fake, so a misspelled field or action fails `tsc`; `missing` needs names, and `pending` and `stale` take none.

### Testing an upgrade

After bumping backroom: run `backroom:extension` (it refreshes `_kit/`), re-run the command in each `_types/*/*.d.ts` header, then `tsc -p extensions/jsconfig.json` (or your build's type check) and `node --test "extensions/_tests/*.test.mjs"`. In CI, `backroom:extension --check` and each `--types … --check` catch a forgotten step.

Those checks run your elements against the kit's harness. To see the JS you already shipped working with a new backroom in a real browser, keep a browser check: freeze the modules you deploy, each with its SHA-256; serve them from the app built on the new backroom; in each page, assert the element's container reached `data-body="custom"` and never `native`, and that a write it made reached the server with the value typed into it; and keep a negative control (the same check against a deliberately broken copy, which must fail with the failure you expect), so a check that can't see a broken binding fails the job. backroom's repository runs one on the Order Operations showcase on every change (`examples/order-ops/browser/`), with the showcase's own extensions and a frozen earlier set, in Chromium.

### Errors and focus

backroom owns the error summary, the tab badges, switching tabs, opening a collapsed panel and ⌘S. The element owns focus inside itself: the kit's `focus` (a form element's `focusField`) focuses that member's control and returns `true` only when focus landed. Otherwise backroom focuses the element's container and offers the standard fields. An element that draws no errors still gets the "Problems:" line under it.

### Application exceptions

A throw in a kit render, or in a React render behind the recipe's boundary, declines: the standard body or fields take over for that mount. A throw in an event handler or a rejected promise is the element's own: show it, or call `decline(reason)` (a form element: `form.decline(reason)`). backroom can't recover state the element kept to itself.

### Unsupported controls

The field kinds that keep backroom's editor (a password, a file, many, inline, tags, multi-select, key-value, struct, repeater, writable raw JSON, a belongs-to with `.create_inline()`) can't be form element members or screen claims; boot says which field and why. Put them outside the bound panel or the screen's claims and they render natively beside it.

### React and other renderers

backroom's repository has a recipe, `examples/react-extension/`, that builds the demo's Products sheet from a React component in TypeScript, with esbuild, into the one module the demo serves. Its glue (`reactScreen`, `reactFormElement`) is the pattern for any renderer:

- one root per element, in its shadow root; `ready()` from an effect after the first commit (`ready: 'manual'`, so the kit holds an early call until styles apply); a render that throws declines from an error boundary; a form element's `focusField` focuses the control whose `data-field` (else `name`) is the member;
- styles through the kit's `styles`, the theme from `context.theme` on the view's root, never `<style>` or `style` strings a strict CSP refuses;
- removal unmounts the root after a microtask, so a move (disconnect, then connect) keeps it and its state;
- one bundled module per lazy entry, with the kit's URL left external (`/vendor/backroom/kit/v1/kit.js`) and no source map, `eval` or dynamic `import()`; only the built file goes in the embedded directory, and the app commits it, so the app builds without Node.

backroom serves extension files as they are, uncompressed: compress them in your app or your reverse proxy. The recipe's sheet is about 221 KiB raw and 69 KiB gzipped, React and ReactDOM being most of it, and loads only on a product's page.

## The element contract

- **Properties before connection.** backroom creates the element with `document.createElement(tag)`, assigns every property as a JS property, and only then appends it. So every property is present in `connectedCallback`. Later changes arrive as property sets (only the changed ones). No property ever becomes an attribute.
- **One attribute.** backroom sets `data-backroom-element` on the element, for its dialogs' focus handling. Leave it alone.
- **Shadow DOM.** Attach an open shadow root with `delegatesFocus: true`, so backroom's dialogs can focus the first control inside: `this.attachShadow({ mode: 'open', delegatesFocus: true })`.
- **Display.** Give the element `:host { display: block }`. backroom puts it in a container that fills its slot (a widget body, a form row, the page body).
- **Stylesheets.** backroom fetches the extension's stylesheets at boot, beside its modules, and mounts an element only once they have arrived (or after 4 s), so it can paint styled at once. Adopt them when they're there: `this.shadowRoot.adoptedStyleSheets = [...this.host.adoptedStyleSheets]` (no request, nothing to wait for, and a strict `style-src` allows constructed sheets). When `host.adoptedStyleSheets` is empty (an older browser, a failed fetch, a sheet with `@import`), link each of `host.stylesheets` into the shadow root with the page's nonce, so a strict `style-src` allows it: `<link rel="stylesheet" href="…" nonce="${host.nonce}">`, and hide the element until they load. Document-head stylesheets don't reach a shadow root.
- **Theming.** Shadow DOM inherits custom properties, so use backroom's tokens: `--background`, `--foreground`, `--surface`, `--muted`, `--muted-foreground`, `--border`, `--input`, `--ring`, `--brand`, `--brand-soft`, `--brand-foreground`, `--positive`, `--warning`, `--critical`, `--info` (each with a `-soft` variant), `--chart-1` to `--chart-6`, `--font-sans`, `--font-mono`, and `--shell-top` (the sticky header's height). They change with the theme, and `context.theme` says which one is on.
- **Popovers.** Use a native `<dialog>` with `showModal()` for your own popovers: it opens in the top layer, above backroom's dialogs and sticky header.
- **Errors.** If the constructor, `connectedCallback` or a property setter throws, backroom logs it once, removes the element, and shows the built-in UI for that tag for the rest of the page's life, in every place it's used. An error from your own event handlers or timers is yours.
- **Undefined tags.** Until `customElements.define` runs, the built-in UI shows; when it runs, the element replaces it in place. A tag still undefined after 10 s logs one warning.

## Fields

```rust
f.field(Shop::location).element("geo-picker");               // a field
f.computed("area", (Shop::bounds,), area).element("geo-area"); // a computed field (the record page only)
```

```rust
// An action input: the parameter form …
#[backroom::action(mutating, roles("admin"))]
async fn relocate(shops: Targets<Shop>, #[input(element = "geo-picker")] location: String) -> backroom::Result<ActionResponse> { todo!() }
// … or the struct form.
#[backroom::action(mutating, roles("admin"), elements(location = "geo-picker"))]
async fn move_to(shops: Targets<Shop>, input: MoveInput) -> backroom::Result<ActionResponse> { todo!() }
```

The element renders the field's control in forms (create, edit, page record sections, action modals and inline action forms) and its value on the record page, with `readOnly: true`. Elsewhere (the peek sheet, asides, list cells) the built-in value shows, unless the field also has a [display element](#display-elements), which then draws the value everywhere, the record page included. A password field can't take one.

```ts
interface FieldElementProps {
  value: unknown          // exactly what SchemaForm holds (ExactInteger stays one; File | File[] for upload inputs)
  schema: JsonSchema      // the field's schema, x-admin included
  disabled: boolean       // field.disabled, or the form busy
  readOnly: boolean       // read-only field, readonly_when holding, a read-only form, or the detail page
  invalid: boolean        // the field has an error shown
  required: boolean       // required, required_when_visible, or required_when holding now
  context: { panel: string; resource: string | null; action: string | null; recordId: string | null;
             field: string; mode: 'create' | 'edit' | 'detail' | 'action'; locale: string; theme: 'light' | 'dark' }
  labels: Labels | null   // the relation titles SchemaForm holds for this field's keys (a belongs-to shows a title, not a raw key)
  host: BackroomHostV1 | FieldHostV1
}
```

- **Changing the value.** Dispatch `new CustomEvent('backroom-change', { detail: { value } })` on the element (it needn't bubble). The form sets the value as a built-in control would: it counts as an unsaved change, drives conditions, and is what submit sends. No other event is listened to.
- **What the form keeps.** Visibility, read-only and required conditions, clearing, pattern checks, the error text under the field, server validation and submit stay backroom's. The element is told; it decides nothing.
- **Labelling.** Once upgraded, the field's row is a `role="group"` labelled by the field's heading. Label your inner controls from `context.field` or your own text.
- **`recordId`** is the record's key on edit and on the record page, and `null` on create, in page sections and in actions.
- **Files.** On a resource's file field, the host also has `upload(file)` (below). An action's upload input gets `File` values instead, which the modal uploads when the action runs, and no `upload`.
- **Typed text.** A field whose fallback was a text editor (a JSON field) keeps text typed before the upgrade: if it parses, it becomes the value; if not, the built-in editor stays until it does.

A minimal field element, a number with − and + buttons:

```js
class GeoZoom extends HTMLElement {
  constructor() {
    super()
    this.attachShadow({ mode: 'open', delegatesFocus: true })
  }
  connectedCallback() {
    if (this.input) return this.update()
    this.shadowRoot.innerHTML = `<button type="button" data-step="-1">−</button><input type="number"><button type="button" data-step="1">+</button>`
    // An inline style carries the page's nonce, or a strict `style-src` drops it.
    this.shadowRoot.prepend(Object.assign(document.createElement('style'), { textContent: ':host { display: block }', nonce: this.host.nonce ?? '' }))
    if (this.host.adoptedStyleSheets.length) this.shadowRoot.adoptedStyleSheets = [...this.host.adoptedStyleSheets]
    else for (const link of this.host.stylesheets) this.shadowRoot.prepend(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: link, nonce: this.host.nonce ?? '' }))
    this.input = this.shadowRoot.querySelector('input')
    this.input.addEventListener('input', () => this.send(Number(this.input.value)))
    for (const button of this.shadowRoot.querySelectorAll('button')) button.addEventListener('click', () => this.send((Number(this.value) || 0) + Number(button.dataset.step)))
    this.update()
  }
  send(value) {
    this.dispatchEvent(new CustomEvent('backroom-change', { detail: { value } }))
  }
  update() {
    if (!this.input) return
    if (this.shadowRoot.activeElement !== this.input) this.input.value = this.value ?? ''
    for (const control of this.shadowRoot.querySelectorAll('input, button')) control.disabled = this.disabled || this.readOnly
    this.input.setAttribute('aria-label', this.context.field)
    this.input.setAttribute('aria-invalid', String(this.invalid))
  }
}
for (const name of ['value', 'disabled', 'readOnly', 'invalid']) {
  Object.defineProperty(GeoZoom.prototype, name, { get() { return this[`_${name}`] }, set(value) { this[`_${name}`] = value; this.update() } })
}
customElements.define('geo-zoom', GeoZoom)
```

The same element on the kit is the `defineElement` example [above](#defineelementtag-spec): the kit declares the properties, batches the renders and adopts or links the stylesheets.

## Display elements

A display element draws one field's value, read-only, wherever backroom shows it: list cells (and the phone card's lines), related tables and the record page's latest panels, the record page, the peek sheet and form asides. Forms keep their editor, so a field can have a custom display and a native editor, or a custom display and a custom control (`.element(..)`) with two tags.

```rust
f.field(Order::tracking_number).display_element("geo-tracking");
f.computed("progress", (Order::status, Order::placed_on), progress)
    .display_element(DisplayElement::new("geo-progress").min_width(11.0).grow(2.0));
```

Declare the tag on the panel's extension with `.element(tag)` like any element; a tag is a display element or a seam element, never both (boot names the two uses). `min_width` (2 to 40 rem) and `grow` (0 to 10) size the resource index's column; they don't touch related tables, the record or the peek. They hold while the column shows backroom's own value (before the module defines the tag, or after it breaks), so the table doesn't reflow when the module arrives.

```ts
interface DisplayElementProps {
  value: unknown          // the value as the reply holds it, `null` included
  label: string | null    // an enum's, choice's or labelled boolean's option label; `null` otherwise and for `null`
  schema: JsonSchema      // the field's schema, x-admin included (honour `empty_label`, `truncate`, a `Display` if you like)
  context: { panel: string; locale: string; theme: 'light' | 'dark'; resource: string; recordId: string | null;
             field: string; placement: 'index' | 'related' | 'detail' | 'peek' | 'aside' }
  host: DisplayHostV1     // { abi: 1, nonce, stylesheets, adoptedStyleSheets }: one frozen object per tag
}
```

- **Told, never asked.** It gets the value, its label and the field's schema, never the row, other fields, links, versions or abilities, and its host has no `api`, `navigate`, `toast`, `runAction`, `openRecordModal`, `upload`, `landmark` or `headerSlot`. It sends backroom no events. `context.recordId` is `null` in a create form's aside.
- **The table owns the cell.** The element holds no links or controls and never calls `stopPropagation` or `preventDefault` on pointer or key events. A click on it is a click on the row (which opens the record), and Tab never stops on it: backroom gives it no `tabindex`, and it marks it `data-backroom-display` (not `data-backroom-element`). Selection, keyboard navigation, the title link and row buttons stay the table's.
- **Links and copy buttons stay backroom's.** A field link (`.link(..)`) wraps the element, external icon included, and a click on it follows the link; with a `link_label`, a label, an email or a URL, the link's text shows instead of the element. A `.copyable()` field keeps its copy button beside it.
- **Inline.** backroom puts it in an inline-block `<span>`. Prefer `:host { display: inline-block }` (the kit's `defineDisplay` sets it) to `block`, which breaks the line or cell it sits in.
- **Stylesheets.** The extension's stylesheets come with the display host, as for any element, and apply after the element's own styles. Put a display element's CSS in `defineDisplay`'s `styles`, under class names of its own, not in a stylesheet shared with seam elements: a class both use is styled for both. The kit's shared sheets are read-only.
- **Fallbacks.** Until the tag is defined, and after it breaks (a throwing constructor or setter), backroom draws its own value; a definition replaces it in place. A row without the field's key (not sent) mounts nothing and shows the dash; `null` mounts with `value: null`, so honour `schema['x-admin'].hints.empty_label`.
- **Cleanup.** When a cell leaves (paging, a hidden column, a permission change, a sign-out), backroom removes the element and sets its `value` and `label` to `null`, so it drops what it showed.
- **On the record page** the display element wins over `.element(..)`, which in turn wins over the built-in value: each is the next one's fallback.
- **Native everywhere else.** Group headers, summary footers, the record header's status badge, pivot values, inline rows, change previews, approvals, the conflict dialog and dashboards keep backroom's own drawing.
- **Which fields.** Boot refuses `.display_element(..)` on a password, a file, a relation, a many field, an inline field, a relation-derived value (`via`, `count`, `sum`: put it on a computed field reading the same columns), the title (or the key when there is no title, since that is each row's link) and a field edited in its list cell (`.editable_on_index()`).

## Form elements

A form element edits several fields of a resource's create and edit forms as one control: a price with a discount, an address, a schedule. Bind it to a panel or an untitled group; the fields placed there are its members.

```rust
f.panel("Pricing", |f| {
    f.field(Product::price);
    f.field(Product::sale_price);
})
.form_element("geo-pricing");

f.group("prices", |f| {
    f.field(Product::price);
    f.field(Product::sale_price);
})
.form_element("geo-pricing");
```

Declare the tag with `.element(tag)`, or with `.lazy_module(path, [tag])` so only the forms that show the panel load its module. A hand-built layout sets it with `FormPanel::new("Pricing").form_element("geo-pricing")`. backroom keeps the draft, the checks, the saves, conflicts, previews and the unsaved-changes guard; the element only edits values through its `form`, so a form element never needs a save path of its own. Dialogs, action inputs, page sections and the record page never mount it: they show the standard fields and values.

```ts
interface FormElementProps<F = FormFields> {
  form: FormBindingV1<F>   // a new frozen snapshot whenever something in it changes; the methods stay the same
  context: { panel: string; locale: string; theme: 'light' | 'dark'; resource: string; recordId: string | null;
             mode: 'create' | 'edit'; binding: string | null }   // `binding`: the panel's name or the group's key
  host: BackroomHostV1     // a full host, as a field control's
}

interface FormBindingV1<F> {
  fields: { [name]?: FormFieldState }   // the members shown now; any may be absent
  busy: boolean                         // a save is in flight
  readOnly: boolean                     // a read-only session
  set(name, value): FormResult          // a typed value; `undefined` clears as emptying the native control does
  setDraft(name, text): FormResult      // text to parse (a number, decimal, date, time); text that doesn't parse stays a draft
  reset(name): FormResult               // back to the value the form started from
  options(name, text): Promise<FormOptionsReply>   // a belongs-to's or provider field's choices
  ready(): void                         // the first usable render happened: this element is the editor
  decline(reason?): void                // the standard fields take over for this form
}

interface FormFieldState {
  name: string; label: string
  value?: FormValue        // absent when the draft has none; an exact integer beyond 2^53 is `{ digits }`
  draft: string | null     // text that didn't parse yet
  schema: JsonSchema       // the field's form schema, frozen, x-admin included
  writable: boolean; required: boolean; dirty: boolean
  choiceLabel: string | null   // a belongs-to's, provider's or enum's label for the value, when known
  errors: { path: (string | number)[]; message: string }[]   // this field's own problems only
}
```

- **Members.** A member is in `fields` while the form shows it: its conditions hold, the person may read it, and it's a form field in this mode. A member hidden by a condition leaves `fields` (its value stays in the draft, as a hidden native field's does); when every member is hidden, the element is removed and mounted again when one shows. The snapshot never holds other fields, versions, links, abilities or other fields' errors.
- **Edits are checked.** Each edit answers `{ ok: true }` or `{ ok: false, code }`, and a refusal changes nothing. The checks, in order: `stale` (this mount ended: a fallback, a Reload, a save that left the page, a new sign-in), `unavailable` (not a member now), `read_only` (a read-only session), `busy` (a save in flight, or the element isn't the editor yet), `not_writable` (the member is read-only now), then the value: `invalid_value` (wrong type, not a choice, not a real date) or `lossy` (an integer `number` beyond 2^53, already rounded). Edits apply at once, in order: two `set`s in one tick both count, and a member hidden by the first is `unavailable` to the second.
- **Values are the native control's.** A string for text, decimals (`"12.50"`, never a number), dates and times (`2026-05-01`, `10:00`, `2026-05-01T10:00`); a number for integers and floats; a boolean; an enum's own value. Give an integer beyond 2^53 as `{ digits: '9007199254740993' }` or a `bigint`; it reaches the server exact. `set(name, undefined)` and a blank `setDraft` store what emptying the native control stores: for text, `null` on a nullable field and `''` otherwise; for numbers, decimals, dates, times and choices, `null` on a nullable field and nothing otherwise (a choice whose empty option says "Automatic" stores nothing, so the server fills it in). `set(name, '')` stores `''` for text, clears a decimal, date or time the same way, and is `invalid_value` for numbers and choices.
- **Drafts.** `setDraft('quantity', '12x')` keeps the text: the field counts as changed, Save and Preview stop on it with the native message (in `errors`), and after a fallback the standard field shows `12x` until it parses.
- **Choices.** `options(name, text)` reads a belongs-to's choices with the request its native picker sends (the record, the purpose, the controller values) and a provider field's from the cached list, filtered by `text`. A newer call for the field, a controller change, or the member being hidden or held answers an older one with `stale`, `unavailable` or `not_writable`. A label it hands out shows as `choiceLabel` in the next snapshot. Enums and booleans have no `options`: the schema has the values.
- **Errors and focus.** A member's errors count in the form's summary, the tab badges and the panel's opening, and backroom draws a "Problems:" line under the element naming them. To show one, backroom switches tab, opens the panel and calls the element's `focusField(name, path)`; when that returns anything but `true` with focus inside the element, it focuses the group and says the section can't move to the field.
- **Ready, or the standard fields.** Until the element calls `form.ready()` it is inert and invisible, its edits answer `busy`, a "Use standard fields" button shows above it, and after a moment a placeholder. If it isn't ready within 3 seconds, its module fails to load, it throws in its constructor, `connectedCallback` or a setter, or it calls `form.decline()`, the standard fields take over for the rest of this form, with the draft as it is; a module that arrives later changes nothing. Call `ready()` only once your styles apply (the kit does). The person can switch with the button at any time.
- **What a fallback keeps.** The draft (values, drafts, errors, the changed count), every other panel's controls as they are (an upload in progress, a JSON draft), the tab, and focus: focus in the element moves to the first member with a problem, else the first member. Lost: what the element kept to itself and never put in the form, and asynchronous errors it didn't turn into `decline()`.
- **Keys.** ⌘S and ⌘↵ save as anywhere in the form. Enter in an input inside the shadow root doesn't submit the page's form.
- **Supported members.** Text, Markdown, code, colour, email, URL, integers, floats, decimals and money, booleans, enums, dates, times, date-times and timestamps, belongs-to relations, provider fields, and read-only columns (as entries that aren't writable). Boot refuses a binding with a password, file, many, inline, tags, multi-select, key-value, struct, repeater or writable raw JSON field, or a belongs-to with `.create_inline()`: those keep backroom's own editor. Computed and relation-derived values are never members. A member with its own `.element(..)` is fine: that control shows after a fallback.
- **Boot also refuses** a binding on an aside, one with no field either form shows, a tag that's also a field control, display element, action input, widget, page, list or Details screen or shell element, a lazy tag used anywhere but a form element or a screen, and a panel bound to two tags.

## Screens

A screen replaces one body of a resource's pages with an extension element: the list's rows (a board, a calendar, a map), the record page's Details tab (a review sheet), or part of the create and edit forms (a compact card that edits a few fields). backroom keeps the route, the header, the search, filters, views, the pager, the reads, the checks, the saves and every dialog; the element only draws and asks. Declare screens in the resource's options:

```rust
fn options(o: &mut Options<Self>) {
    o.screens(|s| {
        s.index("geo-board", (Order::number, Order::status, Order::placed_on))
            .optional("customer_email")
            .label("Board");
        s.detail("geo-review").label("Review");
        s.create("geo-compose", (Order::product_id, Order::quantity)).label("Compose");
        s.edit("geo-compose", (Order::product_id, Order::quantity));
    });
}
```

Declare each tag with `.element(tag)`, or with `.lazy_module(path, [tags])` so only the pages that show a screen load its module. Only model resources declare screens. MCP, agents, the CLI and a headless panel never see them: the manifest names a screen only to a panel with a web path, and only the modes the person can reach.

For complete examples, the Order Operations showcase in backroom's repository (`examples/order-ops/`) has all three: a board over the orders list with version-checked moves, a review of an order with its private delivery note, and a React form screen that composes an order while backroom's own controls keep the rest of the form.

### Choosing the body

- **Who gets it.** The list's screen applies when the person can read the key field and every required field (`s.index(tag, fields)`); a field named with `.optional(..)` is left out for a person who can't read it, and the element is told which fields it got. Without a required field the person gets the table. The Details tab's screen applies to anyone who may open the record; a create or edit screen to anyone who sees one of its fields on that form.
- **Where it doesn't.** The list's screen draws a plain list: the trash, Explore and a grouped list (`?group_by=`, chosen or the resource's default) use the table, and the toggle offers to clear the grouping. A record opened from the trash keeps the standard Details tab. Related lists, dialogs, the peek sheet and page sections never mount a screen.
- **The toggle.** The list and the Details tab show a toggle between the screen (its `.label(..)`, else "Custom view") and the standard body ("Table" on the list, "Standard" on the record). The person's choice is remembered for the panel, the person and the resource until the tab closes; an automatic fallback isn't. A form screen has a "Use standard fields for {label}" button instead: it is final for that form, as a form element's is, and also takes the form's [form elements](#form-elements) to their standard fields.
- **Ready, or the standard body.** As with a form element: the element is inert and invisible until it calls `ready()` (a form screen: `form.ready()`), a placeholder shows after a moment, and the standard body takes over if it isn't ready within 3 seconds, its module fails to load, it throws in its constructor, `connectedCallback` or a setter, or it calls `decline(reason)`. A module that arrives later changes nothing. A broken tag disables the toggle's custom option ("Not available here") until the page reloads. The container's `data-body` attribute reads `pending`, `custom` or `native`.
- **One read.** The list reads once whether the screen or the table shows: the request asks for the table's columns and the screen's fields together, so a fallback or the toggle never reads again. The record page's read is its own; a screen adds none. Nothing is written or re-sent on a fallback.

### The list's body

```ts
interface IndexScreenProps<V = Record<string, unknown>, A extends string = string> {
  page: ScreenPage<V, A>     // a new frozen snapshot whenever anything in it changes
  refresh(): void            // reads the same page again
  ready(): void; decline(reason?: string): void
  context: { panel; locale; theme; resource: string; mode: 'index'; recordId: null; readOnly: boolean }
  host: BackroomHostV1
}

interface ScreenPage<V, A> {
  rows: ScreenRow<V, A>[]
  state: 'loading' | 'ready' | 'stale' | 'error'   // `stale`: the previous query's rows while the next loads
  error: { code: string; message: string } | null   // an API error's body, else `network_error`
  count: number; page: number; hasMore: boolean     // this page only: never a total
  fields: string[]                                  // the screen's fields this person got
}

interface ScreenRow<V, A> {
  id: string
  values: Partial<V>                                // the screen's fields only; an exact integer beyond 2^53 is `{ digits }`
  labels: { [field]?: { [key: string]: string } }   // relation titles, by field and key
  links?: { [field]?: WireLink }; tone?: { tone: string; label: string }; truncated?: string[]
  moves: ScreenMove<A>[]                            // the row's actions, as commands
}
```

- **The page, not the list.** The element arranges the rows of the current page. backroom keeps the pager, the per-page menu and the header's count; there are no lane totals and nothing reads per lane. Sorting is the table's (switch to it to change the order). Selection, bulk actions, reordering, inline edits and the Columns menu stay in the table; the column choice still shapes the request.
- **Rows keep their identity.** Within one query, a row that didn't change is the same object in the next snapshot, so an element can compare rows by identity. A row whose version changed is always a new object.
- **States.** With no rows the element draws its own empty state. After a failed read it gets `rows: []` and `state: 'error'`, and backroom shows the error above it.

### Moves and actions

```ts
interface ScreenMove<A extends string = string> {
  action: A; label: string
  refusal: string | null          // why it can't run on this row now, in the server's words
  run(): Promise<MoveResult>      // opens the action's dialog for this row; never rejects
}

type MoveResult =
  | { kind: 'done'; outcome: HostActionOutcome }    // completed, waiting for approval, queued, already handled
  | { kind: 'cancelled' }                           // closed by the person
  | { kind: 'refused'; code: 'stale' | 'unavailable' | 'read_only' | 'busy' }
  | { kind: 'failed'; code: 'failed'; message: string }
```

- **Which.** A row's moves are the actions placed on rows that the row offers, in the order the resource declares them; a refused action with `hide_when_refused` is left out. A board picks its moves by name (`move.action === 'publish'`).
- **The version the person saw.** `run()` opens backroom's own action dialog for the row, which waits for a click, and the dry run and the run carry the version the row was read with (`expected_versions`). If someone changed the record since, the server refuses and the move answers `stale`; nothing is ever applied to a newer version the element didn't draw.
- **Refused before any request:** `stale` (a newer query, a newer snapshot, the record gone or hidden, the page not `ready`, or the mount ended), `unavailable` (the action is no longer offered, or the server refused it), `read_only` (a read-only session) and `busy` (another extension dialog is open).
- **Outcomes.** `done` carries the outcome without any revealed value: a revealed secret shows only in the dialog. A completed write refreshes the list; one waiting for approval leaves the row where it is. A failure the person didn't fix (a validation error, a server error, a lost connection) ends as `failed` with its message, and the list reads again when the dialog closes, since the write may have committed.
- **`host.runAction`** is unchanged and sends no version: use the moves for anything the element drew.

### The Details tab's body

```ts
interface DetailScreenProps<V = Record<string, unknown>, A extends string = string> {
  detail: ScreenDetail<V, A>   // a new frozen snapshot whenever anything in it changes
  refresh(): void              // reads the record again
  ready(): void; decline(reason?: string): void
  context: { panel; locale; theme; resource: string; mode: 'detail'; recordId: string; readOnly: boolean }
  host: BackroomHostV1
}

interface ScreenDetail<V, A> {
  record: ScreenRecord<V, A> | null    // null while the first read loads and after a failed read
  state: 'loading' | 'ready' | 'error'
  error: { code: string; message: string } | null
  fileUrl(field, opts?: { download?: boolean }): string | null
}

interface ScreenRecord<V, A> {
  id: string
  values: Partial<V>                   // what the standard record page would show this person, on any tab
  labels: { [field]?: { [key: string]: string } }; links: { [field]?: WireLink }
  inline: { [field]?: { rows; labels; locked: boolean } }; truncated: string[]
  pending: number                      // requests waiting on this record (the banner lists them)
  actions: ScreenMove<A>[]             // the record's own actions, as moves
}
```

- **What it replaces.** The Details tab's fields, its record widgets and its latest-child panels, together: while the screen shows, their reads aren't sent. The header and its actions, the other tabs, related lists, Activity, the trash notice and the pending banner stay.
- **Files.** `detail.fileUrl('contract')` answers the URL of a file field this snapshot shows, for the person viewing (during impersonation, the viewed-as person's), and `null` for anything else. Each snapshot has its own `fileUrl`, and a newer snapshot or a failed read retires the older ones: call it from the current `detail` when you draw.
- **Actions** are moves under the record's version, with the record re-read after a run, as on the list.

### Create and edit screens

A form screen is a [form element](#form-elements) bound to a list of fields instead of a panel: the same `FormElementProps`, `context.binding` `null`, written with `defineFormElement`. One tag can serve both.

- **One custom region, one standard remainder.** The screen sits at the top of the form's main column, beside the aside. The fields it claims are its members; every other field of the form stays standard below it, in its own panels and tabs. A tab left with only claimed fields leaves the tab bar, and the form opens on the first tab with a standard field. A full-body screen (every field claimed) leaves only the screen, the aside and the save bar.
- **What it may claim.** A field of that form (not hidden there, not read-only on create, not the key, not computed) of a kind a form element supports, not in the aside. A panel or group bound with `.form_element(..)` is claimed whole or not at all: a whole one is covered (its element doesn't mount or load while the screen shows), an unclaimed one keeps its own element. A claimed field the person may read but not write is a read-only member.
- **Errors and focus.** A claimed field's errors count in the summary and the "Problems:" line under the screen, never in a tab's badge. To show one, backroom asks the screen's `focusField` first and never switches tab for it.
- **Fallback.** After the deadline or the switch, the claimed fields render in their declared places, with the draft, its errors, the changed count and the tab as they were; nothing below the screen remounts, so an upload in progress, a Markdown draft or an inline editor's rows survive. After a `decline()` or a throw, covered groups mount their own elements, each with its own 3 seconds; after the deadline they go standard at once. Focus in the screen moves to the first claimed field with a problem, else the first claimed field. Lost, as with a form element: what the screen kept to itself and never put in the form.

### Boot checks and inspection

Boot refuses a mode declared twice, an index screen with no required field, a repeated field or one a list reply doesn't carry (a write-only field, inline rows, a many field shown as its own tab), a form screen with no field or one it can't claim (above), a partial claim of a bound panel or group, an undeclared or shell tag, and a tag in two roles: a list screen's tag only for list screens, a Details screen's only for Details screens, and a form screen's only for form screens and form elements. One tag may serve the same role on several resources. `backroom:inspect --extensions` lists each screen beside its tag (`screen articles.index`), and `backroom:inspect articles --as …` shows each mode for that person: its tag and fields, the optional fields dropped, the form's standard remainder, or why the mode is omitted.

### Inside the element

- **Labels** are application text: `.label("Board")` is translated by your catalog like a resource label, and `backroom:lang:export` lists it.
- **Keyboard and focus.** The element owns its keyboard inside its shadow root: the list's single-key shortcuts (`C`, `/`, `F`) ignore every key typed there. Give every move and link a real `<button>` or `<a>`. ⌘S and ⌘↵ still save on a form, and Enter inside a form screen doesn't submit the page's form. The toggle and the switch come before the element in tab order.
- **Exact values.** Values come as the client read them: an integer beyond 2^53 is `{ digits }` where the browser can read it exactly.

## Widgets

```rust
#[backroom::widget(roles("admin"), element = "geo-map")]
async fn stores(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<TableData> { todo!() }
```

The element replaces the card's body wherever the widget shows: the dashboard, a page board, a list strip or a record strip. The card's title, range select, Refresh and CSV link stay. A `value` card's body takes the element's height. A `stats` widget can't take an element (boot refuses it): its card has one body per figure.

The element is mounted only while the card has data. The loading placeholder, a revoked item and an error with nothing to show stay built-in.

```ts
interface WidgetElementProps {
  data: WidgetData                 // the item's data (never null while mounted)
  shape: 'value' | 'chart' | 'table' | 'key_value' | 'stats'
  loading: boolean                 // a refresh in flight while the last data shows (stale)
  error: { message: string; trace_id?: string } | null  // a failed refresh while the last data shows
  meta: { actors?: ActorNames; records?: RecordTitles; computedAt: string | null; localized: boolean }
  context: { panel: string; widgetId: string; resource: string | null; recordId: string | null; pageId: string | null; locale: string; theme: 'light' | 'dark' }
  host: BackroomHostV1
}
```

- **`data`** is the wire shape of the widget's return type (`ValueCard`, `ChartData`, `TableData` or `KeyValueData`), with its `kind`.
- **`meta`** holds the sidecars the built-in table uses: actor names, record titles, when the value was computed, and whether the server wrote it in the viewer's language.
- **`context`.** On a record strip, `resource` and `recordId` are set; on a list strip, `resource`; on a page board, `pageId`.

A minimal widget element, a table's rows as a list:

```js
class GeoMap extends HTMLElement {
  constructor() {
    super()
    this.attachShadow({ mode: 'open' })
  }
  connectedCallback() {
    this.render()
  }
  render() {
    if (!this.isConnected) return
    // A table's rows are arrays, one cell per column.
    const rows = this.data?.rows ?? []
    const list = document.createElement('ul')
    for (const row of rows) {
      const item = document.createElement('li')
      item.textContent = String(row[0] ?? '')
      list.append(item)
    }
    const note = document.createElement('p')
    note.textContent = this.error ? `Not refreshed: ${this.error.message}` : this.loading ? 'Refreshing…' : ''
    const style = document.createElement('style')
    style.nonce = this.host.nonce ?? ''
    style.textContent = ':host { display: block } p { color: var(--muted-foreground) }'
    this.shadowRoot.replaceChildren(style, list, note)
  }
}
for (const name of ['data', 'loading', 'error']) {
  Object.defineProperty(GeoMap.prototype, name, { get() { return this[`_${name}`] }, set(value) { this[`_${name}`] = value; this.render() } })
}
customElements.define('geo-map', GeoMap)
```

On the kit:

```js
defineElement('geo-map', {
  seam: 'widget',
  styles: 'p { color: var(--muted-foreground) }',
  render(el) {
    const rows = el.data.kind === 'table' ? el.data.rows : []
    el.shadowRoot.replaceChildren(
      h('ul', null, rows.map((row) => h('li', null, String(row[0] ?? '')))),
      h('p', null, el.error ? `Not refreshed: ${el.error.message}` : el.loading ? 'Refreshing…' : ''),
    )
  },
})
```

## Pages

```rust
Page::new("map", "Map")
    .element("geo-board")
    .widget(stores)
    .record::<Settings>(1)
    .standalone_action(check_stores)
```

The element replaces the page's body below its header (title and header actions) and its filter bar. The page still declares its blocks as usual: they feed the element, they decide who sees the page, and they are the body that shows until the element is defined. An element page needs at least one block or action, like any page.

```ts
interface PageElementProps {
  page: PageManifest
  tabs: { activeId: string | null; items: { id: string; label: string }[]; select(id: string): void }
  filters: { values: BoardValues; set(name: string, value: unknown): void; reset(): void }
  items: Record<string, ItemFeed>       // shared sections' items + the active tab's
  sections: Record<string, SectionFeed> // record sections, shared + active tab
  actions: PageActionDescriptor[]
  context: { panel: string; pageId: string; locale: string; theme: 'light' | 'dark' }
  host: BackroomHostV1
}
interface ItemFeed {
  item: DashboardItem; data: WidgetData | null; loading: boolean; stale: boolean
  error: { message: string; trace_id?: string } | null; revoked: boolean
  range: string | null; setRange(range: string): void; refresh(): void
}
interface SectionFeed {
  section: PageRecord; data: Row | null; labels?: Labels; version: string | null; editable: boolean
  loading: boolean; saving: boolean; error: ApiErrorBody | null; notice: string | null; revoked: boolean
  save(patch: Record<string, unknown>): Promise<WriteReply | null>
}
interface PageActionDescriptor {
  resource: string; action: string; label: string; side_effect: string
  place: 'header' | 'group' | 'inline'; section: string | null
}
```

- **Feeds.** `items` and `sections` are live: each poll, refresh or save sets new objects. They cover the shared blocks and the **active** tab. `tabs.select(id)` switches the tab (`?tab=`), and the feeds follow.
- **Filters.** `filters.values` holds the values that differ from each filter's default, as the URL does. `set` and `reset` change the URL, and the items re-read.
- **Saving a section.** `save(patch)` sends the section's current version. It resolves the reply, or `null` when the save is superseded, the section is gone (`revoked`), or someone else changed it first: then the feed reloads with `notice` set.
- **Actions.** The header's actions, then every action group's and inline group's, once each. Run one with `host.runAction({ resource, action })`. After it completes, the page's items refresh.

A minimal page element, the board's items as cards with a Refresh button:

```js
class GeoBoard extends HTMLElement {
  constructor() {
    super()
    this.attachShadow({ mode: 'open' })
  }
  connectedCallback() {
    this.render()
  }
  render() {
    if (!this.isConnected) return
    const cards = Object.values(this.items ?? {}).map((feed) => {
      const card = document.createElement('section')
      const title = document.createElement('h2')
      title.textContent = feed.item.title
      const value = document.createElement('p')
      value.textContent = feed.revoked ? 'Gone' : feed.data ? JSON.stringify(feed.data.value ?? feed.data.kind) : 'Loading…'
      const refresh = document.createElement('button')
      refresh.textContent = 'Refresh'
      refresh.onclick = () => feed.refresh()
      card.append(title, value, refresh)
      return card
    })
    const runs = (this.actions ?? []).map((action) => Object.assign(document.createElement('button'), { textContent: action.label, onclick: () => this.host.runAction(action).catch(() => {}) }))
    const style = Object.assign(document.createElement('style'), { nonce: this.host.nonce ?? '', textContent: ':host { display: block } section { border: 1px solid var(--border); padding: 1rem }' })
    this.shadowRoot.replaceChildren(style, ...cards, ...runs)
  }
}
for (const name of ['items', 'actions']) {
  Object.defineProperty(GeoBoard.prototype, name, { get() { return this[`_${name}`] }, set(value) { this[`_${name}`] = value; this.render() } })
}
customElements.define('geo-board', GeoBoard)
```

On the kit:

```js
defineElement('geo-board', {
  seam: 'page',
  styles: 'section { border: 1px solid var(--border); padding: 1rem }',
  render(el) {
    const cards = Object.values(el.items).map((feed) =>
      h('section', null, h('h2', null, feed.item.title), h('p', null, feed.revoked ? 'Gone' : feed.data ? feed.data.kind : 'Loading…'), h('button', { onclick: () => feed.refresh() }, 'Refresh')),
    )
    const runs = el.actions.map((action) => h('button', { onclick: () => el.host.runAction(action).catch(() => {}) }, action.label))
    el.shadowRoot.replaceChildren(...cards, ...runs)
  },
})
```

## Shell elements

A shell element stays mounted on every signed-in screen of the panel, outside the page: an onboarding tour, a help launcher, a notification inbox. It isn't a field, widget or page element, and a shell tag can't be used as one: boot says so.

```rust
Extension::new("guide", laravel::embed!("extensions/guide"))
    .abi(1)
    .module("guide.js")
    .shell_element("guide-tour")
    .shell_element_for("guide-inbox", ["admin", "ops"])
```

- **Who gets it.** `shell_element` mounts for every signed-in person; `shell_element_for` for a holder of any listed role (impersonating, the person being viewed). Agents and service actors never get one. The roles only decide what the SPA mounts: the module is public, its tag is in every page's bootstrap, and anyone can mount it from devtools. Everything the element reads or does goes through `host`, where backroom decides as it always does, so put secrets and privileged data behind resources, pages and actions with roles, never behind `shell_element_for`.
- **At most four** per panel, mounted in registration order, after backroom's own shell. Each one runs on every screen, so keep the entry small and load the rest on demand (`import()`).
- **No built-in UI.** Before the tag is defined nothing shows; if it throws, nothing shows for the rest of the page's life, and the panel keeps working.

```ts
interface ShellElementProps {
  route: {
    path: string            // '/resources/orders/records/42'
    query: string           // '' or '?view=late'
    view: 'dashboard' | 'list' | 'record' | 'create' | 'edit' | 'page' | 'approvals' | 'audit' | 'tokens' | 'runs' | 'run' | 'not_found'
    resource: string | null // the slug, on list / record / create / edit
    recordId: string | null // on record / edit
    pageId: string | null   // on page
  }
  actor: { id: string; name: string; kind: string; roles: string[]; impersonating: boolean }
  context: { panel: string; navStyle: 'sidebar' | 'top_bar'; locale: string; theme: 'light' | 'dark' }
  host: BackroomHostV1      // with `landmark`; no `upload`
}
```

- **`route`** changes after the new page has rendered, by a property set: watch it with a setter. A path the panel doesn't have is `not_found`.
- **It stays mounted** across navigation and theme changes. backroom mounts a fresh instance when the panel's configuration for this person changes (a role, a deploy, the navigation layout), and unmounts it on sign-out. A `403` elsewhere changes nothing. Keep what must survive in `sessionStorage`.
- **Dialogs.** While one of backroom's dialogs is open, the element is inert with the page behind it: it can't be clicked or focused. That includes a dialog it opened itself with `host.runAction` or `host.openRecordModal`, until it closes and the promise settles.
- **Placement.** A control that stays on every screen (a tour or help launcher) belongs in the header: put it in `host.headerSlot()` (below), never floating over the page, where it would cover a button or a row at some scroll position. Anything else you position yourself, with `position: fixed` and a `z-index` of at most 45: above the sticky header (40), below the drawer and dialogs (50). An element's own native `<dialog>` or popover sits above everything but is inert with the page, so close it before calling `host.runAction`.
- **Keys.** Inert doesn't stop your `document` or `window` listeners: a shortcut ignores keys while `this.closest('[inert]')` is set.
- **Don't style its container.** backroom mounts shell elements in a wrapper with no layout; it isn't part of the contract.

### `backroom-revoked`

When something this tab was showing turns out to be gone or no longer visible (a record that answers `404`, a run, a dashboard item), each shell element gets one event per microtask with the identities, in order:

```js
this.addEventListener('backroom-revoked', (event) => {
  for (const identity of event.detail.identities) if (identity.startsWith('record:')) this.forget(identity)
})
```

`record:<slug>:<id>`, `item:<widget id>` and `run:<id>` are stable; treat any other prefix as opaque. The event doesn't bubble, isn't sent for what a configuration change drops (the element is mounted afresh then), and isn't replayed for revocations from before it mounted.

## Landmarks

A shell element that points at the panel's own UI (a tour step, a "new here" hint) finds it through landmarks: `data-backroom-target` attributes on the navigation and on a few page controls, built from your slugs, ids and names, never from translated text, so they're the same in every language and both layouts. Anything not in this table is internal and may change in any release.

<!-- landmarks -->

| Landmark | On |
|---|---|
| `nav:dashboard` | the Dashboard link |
| `nav:approvals` | the Approvals link, when shown |
| `nav:resource:<slug>` | a resource's link |
| `nav:page:<id>` | a page's link |
| `nav:audit` | the Audit log link |
| `nav:tokens` | the Tokens link |
| `nav:group:<key>` | a navigation group: the sidebar's group, the top bar's group menu (a top-bar group of one entry is that entry's link). `<key>` is the group's key (`resources` and `governance` for the built-in ones) |
| `search` | the search button |
| `create` | the list's New button |
| `filters` | the list's or a board's filters |
| `impersonate` | View as, on a record's or a row's "⋯" |
| `action:<resource>:<action>` | an action's button or menu item; a page's own action is `action:page.<id>:<action>` |
| `field:<name>` | a form field, an aside value, or a record's detail value |
| `widget:<id>` | a widget's card (not metrics or governance tiles); on a page, its first card |

| Scope | On |
|---|---|
| `main` | the page's main area |
| `row:<id>` | a list row (also in a record's relation tabs) |
| `section:<id>` | a page's record or action section |
| `dialog` | an open dialog (an action's form, a create form, the peek sheet) |

<!-- landmarks -->

- **Global** landmarks (`nav:*`, `search`) have one instance per navigation: the sidebar or top bar, and the mobile drawer. **Page** landmarks (`create`, `filters`, `impersonate`) are unique in `main`, and the others are unique in their nearest scope (`data-backroom-scope`).
- **Menus.** An item inside a closed menu isn't in the DOM. The control that opens it lists the item's landmark in `data-backroom-contains` (space-separated), so highlight that control; while the menu is open, its items carry their own landmarks and belong to the opener's scope.
- **Nothing hidden from the person exists**, since what it marks isn't rendered: a tour step must cope with a missing landmark.
- **Not landmarks:** the account menu, theme toggle, bell, breadcrumbs, panel switcher, a list's search box, the command palette, and anything inside an element's shadow root.

### `host.landmark(target, within?)`

```ts
landmark?(target: string, within?: Element | string): Element | null
```

Returns the first visible element with that landmark, or else the first visible control whose `data-backroom-contains` lists it, or `null`. `within` limits the search to a scope (`'row:42'`, `'dialog'`, the last visible one of that name) or an element, skipping nested scopes. It never throws, whatever the string. Look landmarks up again after each `route` change, and wait with a `MutationObserver` for one inside data that is still loading (a record's fields):

```js
class GuideTour extends HTMLElement {
  // backroom sets every property before the element connects, in no promised order: act on them
  // once connected, never from a setter alone.
  set route(route) {
    this._route = route
    if (this.isConnected) this.update()
  }
  connectedCallback() {
    this.update()
  }
  disconnectedCallback() {
    this.watch?.disconnect()
  }
  update() {
    const route = this._route
    if (route?.view === 'list') this.show(`nav:resource:${route.resource}`, 'create')
  }
  show(...keys) {
    const find = () => keys.map((key) => this.host?.landmark?.(key)).find(Boolean)
    this.watch?.disconnect()
    const found = find()
    if (found) return this.point(found)
    const watch = (this.watch = new MutationObserver(() => {
      const late = find()
      if (late) (watch.disconnect(), this.point(late))
    }))
    watch.observe(document.body, { childList: true, subtree: true })
    setTimeout(() => watch.disconnect(), 5000)
  }
  point(element) {
    const box = element.getBoundingClientRect()
    // Draw the highlight in your shadow root with position: fixed at `box`.
  }
}
```

On the kit, the properties' order stops mattering: every one is present at the first render, and each `route` change renders again. A shell element on the kit, with its shortcut tied to the connection:

```js
defineElement('geo-tour', {
  seam: 'shell',
  connected(el, signal) {
    document.addEventListener('keydown', (event) => { if (event.key === 'Escape' && !el.closest('[inert]')) el.shadowRoot.replaceChildren() }, { signal })
  },
  render(el) {
    const create = el.route.view === 'list' ? el.host.landmark?.('create') : null
    el.shadowRoot.replaceChildren(h('p', null, create ? 'Start a new one here.' : `On ${el.route.view}`))
  },
})
```

The demo's `guide-tour` (`examples/demo-app/extensions/guide/tour.js`) adds the header launcher, the steps and the wait for a late landmark.

## The host

Every element gets a `host` property: one frozen object per mounted element, never a global. Its requests and dialogs end with the element.

```ts
interface BackroomHostV1 {
  readonly abi: 1
  api(path: string, init?: RequestInit): Promise<Response>
  runAction(opts: { resource: string; action: string; ids?: string[]; defaults?: Record<string, unknown> }): Promise<Omit<ActionOutcome, 'reveal'> | null>
  openRecordModal(opts: { mode: 'create' | 'peek'; resource: string; id?: string; title?: string; defaults?: Record<string, unknown> }): Promise<{ id: string; label: string } | null>
  navigate(path: string): void
  toast(opts: { message: string; tone?: 'neutral' | 'info' | 'positive' | 'warning' | 'critical' }): void
  readonly nonce: string | null
  readonly stylesheets: readonly string[]
  readonly adoptedStyleSheets: readonly CSSStyleSheet[]
  landmark?(target: string, within?: Element | string): Element | null   // optional
  headerSlot?(): Element | null
}
interface FieldHostV1 extends BackroomHostV1 {
  upload(file: File): Promise<UploadReceipt>
}
class HostError extends Error { code: 'unavailable' | 'busy' | 'invalid_path' }
```

- **`api(path, init)`** requests `path` under the panel's API (`/resources/orders/count?filter[status][eq]=pending`, not the full URL) with the page's session, identity header and CSRF token, which it sets itself. It resolves the `Response` as it is, unread, whatever its status. It rejects with `HostError('invalid_path')`, before any request, for a path that isn't one rooted path under the API after normalization, for a method other than `GET`, `HEAD`, `POST`, `PUT`, `PATCH` and `DELETE`, and for the session's own routes (`/locale`, `/impersonation`, `/oauth/authorize`, `/tokens`). A redirect rejects too. A `401` signs the page out, as any request does; a write that succeeds refreshes what it touched. A `403` on a read is yours to handle: it changes nothing else on the page. The request aborts when the element unmounts, the person signs out, or the page's identity changes.
- **`runAction({ resource, action, ids, defaults })`** opens the action's own modal: its summary, form (starting from `defaults`), confirm text, approval and dry run, as its button would. It never runs without a click, even an action that would run in one. It resolves the outcome once the action completes, is queued, is sent for approval or was already handled, or `null` when the modal closes without one (a failed request keeps the modal open to retry). The outcome never holds a revealed secret: the modal shows it. `resource` is a resource's slug, or `page.<id>` for a page's own action. It rejects with `unavailable` when the person can't see the action, and with `busy` while another dialog an element opened is open.
- **`openRecordModal({ mode: 'create', resource, defaults })`** opens the resource's create form in a dialog, starting from `defaults` (only the form's own fields). It resolves `{ id, label }` (the title field's value, or the id) once the record is created, or `null` when the dialog closes, or when the person can't read what they created (with a toast). **`mode: 'peek'`** with an `id` opens the read-only record sheet, titled `title` or "{resource label} {id}", and resolves `null` when it closes. Either rejects with `unavailable` when the person can't create or read that resource, and with `busy` like `runAction`.
- **`navigate(path)`** goes to `path` inside the panel (`/resources/orders?filter[status][eq]=pending`) through the router, so an unsaved form still asks first. It throws `HostError('invalid_path')` for anything that isn't one rooted path under the panel, or that holds a backslash, a control character or whitespace.
- **`toast({ message, tone })`** shows `message` as text, trimmed and cut at 300 characters.
- **`nonce`** is the page's CSP nonce (or `null`) and **`stylesheets`** the extension's stylesheet URLs, for the shadow root's `<link>`s.
- **`adoptedStyleSheets`** holds those stylesheets already fetched and built, for the shadow root's `adoptedStyleSheets`. It holds all of them or none: empty when the browser can't adopt sheets, or one of them failed, timed out or has an `@import`. Then link `stylesheets` instead.
- **`landmark(target, within)`** finds the panel's own UI by its [landmark](#landmarks).
- **`headerSlot()`** returns the header's slot for a shell element's own small control, just before Search in both layouts and on phones, or `null` while no header is shown. Append one element of your own there (give it its own shadow root and adopt `adoptedStyleSheets` or link `stylesheets` into it), sized like the header's icon buttons (32 px). backroom leaves it alone across navigation; a new layout renders a new header, so check it's still connected when `route` changes and append it again. Remove it in `disconnectedCallback`.
- **`upload(file)`**, on a resource file field's element only, uploads `file` for that field and resolves the receipt. The form waits for it before it submits. Send `{ upload: receipt.upload }` with `backroom-change`, as the built-in file input does. A refusal (`413`, `422`, `429`) rejects with the error.

### Feature-testing

ABI 1's members and their meaning never change. A later release may add members to `host`; an element that must also run on a backroom from before one tests for it first: `if ('newer' in host)`. The members in this guide are all in 0.5.0.

The kit can gain exports the same way. A module that must also load without one imports the kit as a namespace and tests for it: `import * as kit from '/vendor/backroom/kit/v1/kit.js'; if (kit.defineNewer) kit.defineNewer(..)`. A named import of a missing export fails to link and takes the whole module, with its other elements, down.

## Boot checks

An extension can check the panel it's on with `.check(..)`. The hook runs once for each panel the extension is on, after the panel's own checks, and again whenever the app calls `validate_schemas`; every problem it pushes is listed under the extension:

```rust
let tour = Extension::new("tour", laravel::embed!("extensions/tour"))
    .abi(1)
    .module("tour.js")
    .element("tour-guide")
    .check(|cx, problems| {
        if !cx.resources().contains(&"orders") {
            problems.push("tour", format!("panel `{}` has no `orders` resource for the tour", cx.panel()));
        }
    });
```

Boot then fails with ``backroom panel `main`: extension `tour`: panel `main` has no `orders` resource for the tour``. `cx` names the panel (`panel()`), the extension (`extension()`), and the panel's resource slugs, page ids and widget ids (`resources()`, `pages()`, `widgets()`; the widgets are those registered with `.widget(..)` or placed with the dashboard's `d.widget(..)`, not a page's own). Calling `.check(..)` again adds another hook; they run in order. A hook doesn't run when the extension's own declaration (its id, ABI, files or tags) failed, or when the panel's resources or pages didn't resolve, since what it would read is incomplete. Read only the configuration in a hook, never the database.

## What isn't here

There is no `host.stream`, no global `window.Backroom`, no editor in a list cell, no form element or screen in dialogs, action inputs or page sections, no screen on a related list or the peek sheet, no selection or bulk actions inside a list screen, no display element in group headers, summary footers or dashboards, and no way to replace the shell's own navigation, header or menus: a shell element sits beside them.
