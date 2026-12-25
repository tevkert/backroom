// The extension kit (`test-dist/kit/v1/`): `defineElement`, `h`, `emitChange`, `paths`, the test
// harness, the declarations and the size. Each test opens its own window with the harness's
// `setupDom` and closes it; DOM nodes are compared with `===`, never `assert.equal`.
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { copyFileSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { gzipSync } from 'node:zlib'
import { JSDOM } from 'jsdom'
import { mount as mountApp, sleep, test, testUrl } from './harness.mjs'
import { field, m32Boot, manifest } from './fixtures.mjs'

const KIT_DIR = testUrl('../test-dist/kit/v1/')
const kitFile = (name) => new URL(name, KIT_DIR)
const load = async () => ({ kit: await import(kitFile('kit.js').href), testing: await import(kitFile('testing.js').href) })

/** Runs `fn` in a fresh window from the harness's `setupDom`, then restores the globals. */
async function inWindow(fn, options) {
  const { kit, testing } = await load()
  const dom = testing.setupDom(JSDOM, options)
  try {
    return await fn({ kit, testing, window: dom.window })
  } finally {
    dom.cleanup()
  }
}

/** A spec that counts its renders and keeps each `update`. */
const counting = (extra = {}) => {
  const renders = []
  return { renders, spec: { render: (el, update) => renders.push({ ...update, changed: [...update.changed] }), ...extra } }
}

test('defining a tag twice returns the first class; a prop that is an HTMLElement member or a lifecycle callback throws, naming it', () =>
  inWindow(({ kit, window }) => {
    const first = kit.defineElement('kit-once', { render() {} })
    const second = kit.defineElement('kit-once', { render() { throw new Error('never') } })
    assert.ok(first === second)
    assert.throws(() => kit.defineElement('kit-title', { props: ['title'], render() {} }), /`title`/)
    assert.throws(() => kit.defineElement('kit-remove', { props: ['remove'], render() {} }), /`remove`/)
    for (const name of ['connectedCallback', 'disconnectedCallback', 'attributeChangedCallback', 'adoptedCallback']) {
      assert.throws(() => kit.defineElement(`kit-life-${name.toLowerCase()}`, { props: [name], render() {} }), new RegExp(`\`${name}\``))
    }
    // The kit's own storage isn't a member a prop can shadow.
    let renders = 0
    kit.defineElement('kit-inner', { props: ['_get', '_set', 'values'], render: () => renders++ })
    const el = window.document.createElement('kit-inner')
    el._get = 1
    el._set = 2
    el.values = 3
    window.document.body.append(el)
    assert.deepEqual([el._get, el._set, el.values, renders], [1, 2, 3, 1])
  }))

test('the seam\'s properties, host, context and props are prototype accessors; nothing lands on the instance', () =>
  inWindow(({ kit, window }) => {
    const Defined = kit.defineElement('kit-props', { seam: 'widget', props: ['extra'], render() {} })
    for (const name of ['data', 'shape', 'loading', 'error', 'meta', 'host', 'context', 'extra']) {
      const descriptor = Object.getOwnPropertyDescriptor(Defined.prototype, name)
      assert.ok(descriptor?.get && descriptor?.set, name)
    }
    const el = window.document.createElement('kit-props')
    for (const [name, value] of [['data', { kind: 'value' }], ['loading', true], ['extra', 1], ['host', {}]]) {
      el[name] = value
      assert.deepEqual(Object.keys(el), [], `after ${name}`)
      assert.ok(el[name] === value, `${name} reads back`)
    }
    window.document.body.append(el)
    el.loading = false
    assert.deepEqual(Object.keys(el), [])
    assert.ok(el.remove === window.Element.prototype.remove)
  }))

test('sets before connection only store; the first render is synchronous; five sets in one task render once with all five', () =>
  inWindow(async ({ kit, testing, window }) => {
    const { renders, spec } = counting({ props: ['a', 'b', 'c', 'd', 'e'] })
    kit.defineElement('kit-batch', spec)
    const el = window.document.createElement('kit-batch')
    el.a = 1
    el.b = 2
    await testing.settle()
    assert.equal(renders.length, 0, 'not connected: no render')
    window.document.body.append(el)
    assert.equal(renders.length, 1, 'rendered inside connectedCallback')
    assert.equal(renders[0].first, true)
    for (const name of ['a', 'b', 'c', 'd', 'e']) el[name] = `${name}!`
    assert.equal(renders.length, 1, 'batched into a microtask')
    await testing.settle()
    assert.equal(renders.length, 2)
    assert.deepEqual(renders[1].changed.sort(), ['a', 'b', 'c', 'd', 'e'])
    assert.equal(renders[1].first, false)
  }))

test('one signal per connection, aborted on disconnect; a reconnection gets a new one and renders with first false', () =>
  inWindow(async ({ kit, testing, window }) => {
    const signals = []
    const { renders, spec } = counting({ props: ['x'], connected: (_, signal) => signals.push(signal), disconnected: () => signals.push('gone') })
    kit.defineElement('kit-signal', spec)
    const el = window.document.createElement('kit-signal')
    window.document.body.append(el)
    assert.ok(signals[0] instanceof window.AbortSignal, 'the window\'s own signal')
    assert.ok(renders[0].signal === signals[0])
    el.x = 1
    el.remove()
    assert.equal(signals[0].aborted, true)
    assert.equal(signals[1], 'gone')
    await testing.settle()
    assert.equal(renders.length, 1, 'a render queued before the disconnect is dropped')
    window.document.body.append(el)
    assert.ok(signals[2] !== signals[0] && !signals[2].aborted)
    assert.equal(renders.length, 2)
    assert.equal(renders[1].first, false)
    assert.ok(renders[1].changed.includes('x') && renders[1].changed.includes('host'), 'every property counts as changed')
  }))

test('with adoptable sheets the kit sheet, styles and host sheets are adopted in order, with no link', () =>
  inWindow(async ({ kit, window }) => {
    window.CSSStyleSheet = class {
      replaceSync(css) {
        this.css = css
      }
    }
    kit.defineElement('kit-adopt', { styles: 'p{color:red}', render: (el) => el.shadowRoot.replaceChildren(window.document.createElement('p')) })
    const el = window.document.createElement('kit-adopt')
    el.shadowRoot.adoptedStyleSheets = []
    const hostSheet = { css: 'host' }
    el.host = { adoptedStyleSheets: [hostSheet], stylesheets: ['/x.css'], nonce: 'n1' }
    window.document.body.append(el)
    assert.deepEqual(el.shadowRoot.adoptedStyleSheets.map((sheet) => sheet.css), [':host{display:block}', 'p{color:red}', 'host'])
    assert.ok(el.shadowRoot.querySelector('link, style') === null)
    assert.equal(el.style.visibility, '')
  }))

test('without adoption a nonce\'d style and links, hidden until each link settles or 4 s pass; none without stylesheets', () =>
  inWindow(async ({ kit, window }) => {
    const timers = []
    window.setTimeout = (fn, ms) => timers.push({ fn, ms })
    window.clearTimeout = () => {}
    kit.defineElement('kit-link', { styles: ['p{color:red}'], render: (el) => el.shadowRoot.replaceChildren(window.document.createElement('p')) })
    const make = (stylesheets) => {
      const el = window.document.createElement('kit-link')
      el.host = { adoptedStyleSheets: [], stylesheets, nonce: 'n1' }
      window.document.body.append(el)
      return el
    }
    const el = make(['/a.css', '/b.css'])
    const [style, ...links] = [...el.shadowRoot.children]
    assert.equal(style.tagName, 'STYLE')
    assert.equal(style.nonce, 'n1')
    assert.match(style.textContent, /:host\{display:block\}\np\{color:red\}/)
    assert.deepEqual(links.slice(0, 2).map((link) => [link.tagName, link.getAttribute('href'), link.getAttribute('nonce')]), [['LINK', '/a.css', 'n1'], ['LINK', '/b.css', 'n1']])
    assert.equal(links[2]?.tagName, 'P', 'the render\'s content follows, though it replaced the root\'s children')
    assert.equal(el.style.visibility, 'hidden')
    links[0].dispatchEvent(new window.Event('load'))
    assert.equal(el.style.visibility, 'hidden', 'one link still loading')
    links[1].dispatchEvent(new window.Event('error'))
    assert.equal(el.style.visibility, '', 'shown once each settled')
    const slow = make(['/c.css'])
    assert.equal(slow.style.visibility, 'hidden')
    assert.equal(timers.at(-1).ms, 4000)
    timers.at(-1).fn()
    assert.equal(slow.style.visibility, '', 'shown after 4 s')
    const bare = make([])
    assert.equal(bare.style.visibility, '', 'no stylesheets: never hidden')
    assert.ok(bare.shadowRoot.querySelector('link') === null)
  }))

test('an element first connected without a host builds its style again under the host\'s nonce', () =>
  inWindow(({ kit, window }) => {
    kit.defineElement('kit-late', { styles: 'p{color:red}', render() {} })
    const el = window.document.createElement('kit-late')
    window.document.body.append(el)
    const first = el.shadowRoot.querySelector('style')
    assert.equal(first.nonce, '')
    el.remove()
    el.host = { adoptedStyleSheets: [], stylesheets: [], nonce: 'n2' }
    window.document.body.append(el)
    const styles = [...el.shadowRoot.querySelectorAll('style')]
    assert.equal(styles.length, 1)
    assert.ok(styles[0] !== first, 'a new node: a nonce counts only when inserted')
    assert.equal(styles[0].nonce, 'n2')
    assert.match(styles[0].textContent, /p\{color:red\}/)
  }))

test('a throw in the first render leaves connectedCallback; in a batched render it reaches the window\'s error event and the element stays', () =>
  inWindow(async ({ kit, testing, window }) => {
    let fail = 'first'
    kit.defineElement('kit-throw', { props: ['x'], render: () => { if (fail) throw new Error(fail) } })
    const errors = []
    window.addEventListener('error', (event) => {
      errors.push(event.error?.message)
      event.preventDefault()
    })
    const el = window.document.createElement('kit-throw')
    window.document.body.append(el)
    assert.deepEqual(errors, ['first'], 'the custom element reaction reports it')
    fail = null
    el.remove()
    window.document.body.append(el)
    fail = 'later'
    el.x = 1
    await testing.settle()
    assert.deepEqual(errors, ['first', 'later'])
    assert.ok(el.isConnected, 'the element stays')
  }))

test('mounted through ExtensionElement in the app\'s window, a kit element listens with its connection\'s signal; one whose first render throws marks its tag broken', async () => {
  const app = await mountApp('/resources/articles/new', manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' })] }), undefined, { bootstrap: m32Boot(['ext-kit', 'ext-kit-ok']) })
  const { kit } = await load()
  const window = app.dom.window
  // The kit reads `HTMLElement` and `customElements` when it defines: the app's window here. Every
  // other global stays Node's, so a signal from Node's `AbortController` would break the listener.
  const saved = [globalThis.HTMLElement, globalThis.customElements]
  globalThis.HTMLElement = window.HTMLElement
  globalThis.customElements = window.customElements
  let clicks = 0
  try {
    kit.defineElement('ext-kit', { render: () => { throw new Error('first render') } })
    kit.defineElement('ext-kit-ok', {
      render: (el, update) => {
        const button = window.document.createElement('button')
        button.addEventListener('click', () => clicks++, { signal: update.signal })
        el.shadowRoot.replaceChildren(button)
      },
    })
  } finally {
    ;[globalThis.HTMLElement, globalThis.customElements] = saved
  }
  const box = window.document.createElement('div')
  const ok = window.document.createElement('div')
  window.document.body.append(box, ok)
  const errors = []
  const original = console.error
  console.error = (...args) => errors.push(args)
  let mounted
  try {
    window.__backroomExtensions.render(box, { tag: 'ext-kit', props: {}, context: {}, fallback: 'Fallback' })
    mounted = window.__backroomExtensions.render(ok, { tag: 'ext-kit-ok', props: {}, context: {}, fallback: 'Fallback' })
    await sleep(50)
  } finally {
    console.error = original
  }
  assert.ok(box.querySelector('ext-kit') === null, 'removed')
  assert.equal(box.textContent, 'Fallback', 'the fallback shows: the tag is broken')
  const el = ok.querySelector('ext-kit-ok')
  assert.ok(el !== null, `mounted: ${errors.map((args) => args.join(' ')).join('; ')}`)
  const button = el.shadowRoot.querySelector('button')
  button.click()
  mounted.unmount()
  button.click()
  assert.equal(clicks, 1, 'the listener ends with the connection')
})

test('h builds listeners, classes, boolean attributes and children; emitChange sends backroom-change', () =>
  inWindow(({ kit, window }) => {
    let clicks = 0
    assert.equal(kit.h('button', { disabled: true }).getAttribute('disabled'), '')
    const node = kit.h('button', { class: 'a b', hidden: false, title: null, nonce: 'n1', 'data-x': 2, onclick: () => clicks++ }, 'Go', null, false, undefined, [3, [kit.h('b', null, 'x')]])
    assert.equal(node.className, 'a b')
    assert.equal(node.hasAttribute('hidden'), false)
    assert.equal(node.hasAttribute('title'), false)
    assert.equal(node.getAttribute('nonce'), 'n1')
    assert.equal(node.getAttribute('data-x'), '2')
    assert.equal(node.textContent, 'Go3x')
    node.click()
    assert.equal(clicks, 1)
    const target = window.document.createElement('div')
    const seen = []
    target.addEventListener('backroom-change', (event) => seen.push(event.detail))
    kit.emitChange(target, 42)
    assert.deepEqual(seen, [{ value: 42 }])
  }))

test('paths agree with the shared URL vectors', async () => {
  const { kit } = await load()
  const vectors = JSON.parse(readFileSync(testUrl('fixtures/panel-urls.json'), 'utf8'))
  for (const one of vectors.records) {
    assert.equal(kit.paths.api.record(one.slug, one.id), one.api, one.id)
    assert.equal(kit.paths.spa.record(one.slug, one.id), one.spa, one.id)
    assert.equal(kit.paths.spa.edit(one.slug, one.id), one.edit, one.id)
  }
  for (const one of vectors.lists.filter((one) => one.path)) assert.equal(`/admin${kit.paths.spa.list('articles', one.path.slice('/admin/resources/articles'.length))}`, one.path, one.name)
  assert.equal(kit.paths.api.list('orders', '?q=x'), '/resources/orders?q=x')
  assert.equal(kit.paths.api.collection('orders', 'count'), '/resources/orders/count')
  assert.equal(kit.paths.api.action('orders', 'ship'), '/resources/orders/actions/ship')
  assert.equal(kit.paths.spa.create('orders'), '/resources/orders/new')
})

test('fakeHost records, answers stubs and refuses invalid paths; mount sets properties before connection', () =>
  inWindow(async ({ kit, testing, window }) => {
    const host = testing.fakeHost({ api: (path) => (path === '/json' ? { ok: 1 } : path === '/raw' ? new Response('x', { status: 201 }) : undefined) })
    assert.ok(Object.isFrozen(host))
    assert.equal(host.abi, 1)
    assert.ok(!('upload' in host) && !('landmark' in host), 'only when given')
    assert.deepEqual(await (await host.api('/json')).json(), { ok: 1 })
    assert.equal((await host.api('/raw')).status, 201)
    assert.equal((await host.api('/missing')).status, 404)
    await assert.rejects(host.api('relative'), (error) => error.name === 'HostError' && error.code === 'invalid_path')
    assert.throws(() => host.navigate('/a\\b'), (error) => error.code === 'invalid_path')
    host.toast({ message: 'hi' })
    host.navigate('/resources/orders')
    assert.equal(await host.runAction({ resource: 'orders', action: 'ship' }), null)
    assert.equal(await host.openRecordModal({ mode: 'peek', resource: 'orders', id: '1' }), null)
    assert.deepEqual([host.toasts, host.navigations, host.actions.length, host.modals.length], [[{ message: 'hi' }], ['/resources/orders'], 1, 1])
    assert.ok('upload' in testing.fakeHost({ upload: () => ({ upload: 'u' }) }))

    const seenAtConnect = []
    kit.defineElement('kit-mounted', {
      seam: 'field',
      connected: (el) => seenAtConnect.push([el.value, el.context.mode, el.context.panel, el.host.abi]),
      render: (el, update) => {
        if (!update.first) return
        const button = window.document.createElement('button')
        button.addEventListener('click', () => kit.emitChange(el, 'clicked'), { signal: update.signal })
        el.shadowRoot.replaceChildren(button)
      },
    })
    const mounted = await testing.mount('kit-mounted', { seam: 'field', props: { value: 'v' }, context: { mode: 'edit' } })
    assert.deepEqual(seenAtConnect, [['v', 'edit', 'main', 1]])
    const button = mounted.el.shadowRoot.querySelector('button')
    button.click()
    assert.deepEqual(mounted.events('backroom-change').map((event) => event.detail), [{ value: 'clicked' }])
    await mounted.set({ value: 'w' })
    assert.equal(mounted.el.value, 'w')
    // Listeners end with the connection, under jsdom too (it rejects Node's own signal).
    mounted.unmount()
    assert.equal(mounted.el.isConnected, false)
    button.click()
    assert.equal(mounted.events('backroom-change').length, 1, 'no event after unmount')
  }))

test('setupDom installs the window\'s globals, maps the kit\'s URL, restores on cleanup, and needs registerHooks', async () => {
  const { testing } = await load()
  const before = globalThis.AbortController
  const dom = testing.setupDom(JSDOM, { viewport: { width: 400, height: 300 } })
  try {
    assert.ok(globalThis.AbortController === dom.window.AbortController)
    assert.ok(globalThis.getComputedStyle === dom.window.getComputedStyle)
    assert.equal(typeof globalThis.requestAnimationFrame, 'function')
    assert.equal(typeof globalThis.CSS.supports, 'function')
    assert.deepEqual([globalThis.innerWidth, globalThis.innerHeight, dom.window.innerWidth], [400, 300, 400])
    const probe = await import(`data:text/javascript,import { defineElement } from '/vendor/backroom/kit/v1/kit.js'; export default typeof defineElement`)
    assert.equal(probe.default, 'function', 'an element module importing the kit URL loads')
  } finally {
    dom.cleanup()
  }
  assert.ok(globalThis.AbortController === before, 'restored')
  // Without module.registerHooks it refuses before touching a global.
  const original = process.getBuiltinModule
  const document = globalThis.document
  process.getBuiltinModule = (name) => (name === 'node:module' ? {} : original.call(process, name))
  try {
    assert.throws(() => testing.setupDom(JSDOM), /Node 22\.15 or later \(module\.registerHooks\)/)
    assert.ok(globalThis.document === document, 'nothing installed')
  } finally {
    process.getBuiltinModule = original
  }
})

// The words the generator fills into the form template for each kind (`generate/extension.rs`).
const FORM_WORDS = {
  form: {
    what: "form element, for a panel or an untitled group of a resource's form (`.form_element(..)`),",
    alias: "/** @typedef {import('../_types/<panel>/<resource>.js').BindingSpecs['<panel or group>']} Spec */",
    binding: "'Details'",
  },
  'screen-form': {
    what: "create and edit screen, the body of a resource's create and edit forms (`s.create(..)`, `s.edit(..)`),",
    alias: "/** @typedef {import('../_types/<panel>/<resource>.js').FormSpec} Spec */\n// (`CreateSpec` or `EditSpec` in place of `FormSpec` for an element on one of the two forms.)",
    binding: 'null',
  },
}

test('the generator\'s templates, filled for each kind, pass their own tests and type-check under the generated jsconfig, untyped and typed by the types golden', () => {
  const templates = testUrl('../../crates/backroom/src/generate/templates/')
  const root = testUrl('../test-dist/generated/')
  rmSync(root, { recursive: true, force: true })
  for (const dir of ['demo/', '_tests/', '_kit/', '_types/main/']) mkdirSync(new URL(dir, root), { recursive: true })
  for (const name of ['kit.js', 'kit.d.ts', 'abi.d.ts', 'testing.js', 'testing.d.ts']) copyFileSync(kitFile(name), new URL(`_kit/${name}`, root))
  copyFileSync(new URL('jsconfig.json', templates), new URL('jsconfig.json', root))
  copyFileSync(testUrl('fixtures/types/kinds.d.ts'), new URL('_types/main/kinds.d.ts', root))
  const eager = ['field', 'widget', 'page', 'shell', 'display']
  // Each lazy kind: its template, and the alias the typed check fills in for `kinds`.
  const lazy = {
    form: { template: 'form', typed: "BindingSpecs['naming']" },
    'screen-index': { template: 'screen-index', typed: 'IndexSpec' },
    'screen-detail': { template: 'screen-detail', typed: 'DetailSpec' },
    'screen-form': { template: 'form', typed: 'FormSpec' },
  }
  const kinds = [...eager, ...Object.keys(lazy)]
  const fillOf = (kind) => {
    const tag = `demo-${kind}`
    const names = { tag, id: 'demo', kind, class: tag.split('-').map((part) => part[0].toUpperCase() + part.slice(1)).join(''), ...(FORM_WORDS[kind] ?? FORM_WORDS.form) }
    // One pass, as the generator fills them.
    return (name) => readFileSync(new URL(name, templates), 'utf8').replace(/\{\{(tag|id|class|kind|what|alias|binding)\}\}/g, (_, key) => names[key])
  }
  for (const kind of kinds) {
    const fill = fillOf(kind)
    const template = lazy[kind]?.template ?? kind
    writeFileSync(new URL(`demo/demo-${kind}.js`, root), fill(`${template}.js`))
    writeFileSync(new URL(`_tests/demo-${kind}.test.mjs`, root), fill(`${template}.test.mjs`))
  }
  // The eager entry imports only the eager kinds: a form or screen element is a lazy entry of its own.
  writeFileSync(new URL('demo/demo.js', root), eager.map((kind) => `import './demo-${kind}.js'\n`).join(''))
  // A child of a running `node --test` reports to it unless it forgets the parent.
  const { NODE_TEST_CONTEXT: _, ...env } = process.env
  const tests = spawnSync(process.execPath, ['--test', '_tests/*.test.mjs'], { cwd: root, env, encoding: 'utf8', timeout: 60_000 })
  assert.equal(tests.status, 0, tests.stdout + tests.stderr)
  // One test per seam kind; the display kind adds its "no control" check; each form and screen
  // starter has a happy path and its four states.
  assert.match(tests.stdout, /# pass 26\n/)
  const tscPath = testUrl('../node_modules/typescript/bin/tsc').pathname
  // Declaration files too (TypeScript 7 skips them by default): the types golden must check.
  const tsc = () => spawnSync(process.execPath, [tscPath, '-p', new URL('jsconfig.json', root).pathname, '--skipLibCheck', 'false'], { encoding: 'utf8' })
  const untyped = tsc()
  assert.equal(untyped.status, 0, untyped.stdout + untyped.stderr)

  // Typed: each starter's instruction followed as written, for the `kinds` golden: the typedef
  // above the instruction is replaced by the line below it, uncommented, with its placeholders filled.
  const typedOf = (kind) => {
    const lines = readFileSync(new URL(`demo/demo-${kind}.js`, root), 'utf8').split('\n')
    const at = lines.findIndex((one) => one.endsWith(', replace the typedef above with:'))
    assert.ok(at > 0, `${kind} says which typedef to replace`)
    assert.match(lines[at - 1], /^\/\*\* @typedef \{import\('\/vendor\/backroom\/kit\/v1\/kit\.js'\)\..*\} Spec \*\/$/, `${kind}: the typedef above is the kit's`)
    assert.match(lines[at + 1], /^\/\/ \/\*\* @typedef /, `${kind}: the line below is the one to use`)
    const replacement = lines[at + 1].slice(3).replace('<panel>/<resource>', 'main/kinds').replace("['<panel or group>']", "['naming']")
    assert.equal(replacement, `/** @typedef {import('../_types/main/kinds.js').${lazy[kind].typed}} Spec */`)
    lines[at - 1] = replacement
    return lines.join('\n')
  }
  const typedTexts = Object.fromEntries(Object.keys(lazy).map((kind) => [kind, typedOf(kind)]))
  for (const [kind, text] of Object.entries(typedTexts)) writeFileSync(new URL(`demo/demo-${kind}.js`, root), text)
  // The alias `--types` prints for a slug holding a quote, pasted as printed, over its file.
  copyFileSync(testUrl('fixtures/types/quoted.d.ts'), new URL("_types/main/author's-notes.d.ts", root))
  const quoted = readFileSync(testUrl('fixtures/types/quoted.alias'), 'utf8')
  writeFileSync(new URL('demo/demo-quoted.js', root), `${quoted}export const spec = { render() {} }\n`)
  const typed = tsc()
  assert.equal(typed.status, 0, typed.stdout + typed.stderr)
  // A misspelled member compiles untyped, and fails once typed.
  writeFileSync(new URL('demo/demo-misspelled.js', root), `${typedTexts.form}\n/** @param {El} el */\nexport const misspelled = (el) => el.form.set('stagee', 'draft')\n`)
  const misspelled = tsc()
  assert.notEqual(misspelled.status, 0, 'a misspelled member of a typed binding fails')
  assert.match(misspelled.stdout, /demo-misspelled\.js.*"stagee"/)
})

test('the declarations type an author\'s elements, stand alone, and each matches its golden', () => {
  const tsc = spawnSync(process.execPath, [testUrl('../node_modules/typescript/bin/tsc').pathname, '-p', testUrl('kit-consumer/jsconfig.json').pathname], { encoding: 'utf8' })
  assert.equal(tsc.status, 0, tsc.stdout + tsc.stderr)
  // Committed, so a compatibility report diffs two refs' declarations without building either.
  for (const name of ['abi.d.ts', 'kit.d.ts', 'testing.d.ts']) {
    const shipped = readFileSync(kitFile(name), 'utf8')
    const golden = testUrl(`fixtures/kit/${name}`)
    if (process.env.UPDATE_GOLDEN === '1') writeFileSync(golden, shipped)
    assert.equal(shipped, readFileSync(golden, 'utf8'), `${name} changed: review it, then UPDATE_GOLDEN=1 npm test`)
  }
  const abi = readFileSync(kitFile('abi.d.ts'), 'utf8')
  assert.doesNotMatch(abi, /^\s*(export )?(declare )?(const|let|var|function|class|enum) /m, 'types only')
  for (const name of ['abi.d.ts', 'kit.d.ts', 'testing.d.ts']) {
    const text = readFileSync(kitFile(name), 'utf8')
    for (const [, specifier] of text.matchAll(/(?:from|import\()\s*['"]([^'"]+)['"]/g)) assert.equal(specifier, './abi.js', `${name} imports ${specifier}`)
  }
})

test('every value the declarations promise exists with its kind, and nothing else is exported', async () => {
  const { kit, testing } = await load()
  for (const [module, name] of [[kit, 'kit.d.ts'], [testing, 'testing.d.ts']]) {
    const text = readFileSync(kitFile(name), 'utf8')
    const declared = new Map([...text.matchAll(/export declare (function|const) (\w+)/g)].map(([, kind, id]) => [id, kind === 'function' ? 'function' : 'object']))
    assert.deepEqual(Object.keys(module).sort(), [...declared.keys()].sort(), name)
    for (const [id, kind] of declared) assert.equal(typeof module[id], kind, `${name} ${id}`)
    assert.doesNotMatch(text, /CORE_MEMBERS|EXTENDED_MEMBERS|SEAM_PROPS|SEAM_CONTEXT|DISPLAY_PROPS|DISPLAY_CONTEXT|DISPLAY_HOST/, `${name} names no internal list`)
  }
})

// Raised from 2,048 when form elements joined the kit (`defineFormElement`).
test('kit.js is at most 2,304 bytes gzipped', () => {
  const size = gzipSync(readFileSync(kitFile('kit.js')), { level: 9 }).length
  assert.ok(size <= 2304, `kit.js gzip -9 is ${size} bytes`)
})

test('defineDisplay declares the display properties and its own, renders in batches, sits inline and is idempotent', () =>
  inWindow(async ({ kit, window }) => {
    const { renders, spec } = counting({ props: ['compact'] })
    const signals = []
    const Display = kit.defineDisplay('kit-display', { ...spec, connected: (_, signal) => signals.push(signal) })
    assert.ok(kit.defineDisplay('kit-display', { render() {} }) === Display, 'a second definition returns the first class')
    for (const name of ['value', 'label', 'schema', 'host', 'context', 'compact']) assert.ok(Object.getOwnPropertyDescriptor(Display.prototype, name)?.set, name)
    assert.ok(!Object.getOwnPropertyDescriptor(Display.prototype, 'disabled'), 'no field seam property')
    const el = window.document.createElement('kit-display')
    el.value = { stage: 'paid' }
    el.label = null
    window.document.body.append(el)
    assert.equal(renders.length, 1)
    el.value = { stage: 'shipped' }
    el.label = 'Shipped'
    el.compact = true
    await new Promise((resolve) => setTimeout(resolve, 0))
    assert.equal(renders.length, 2)
    assert.deepEqual(renders[1].changed.sort(), ['compact', 'label', 'value'])
    el.remove()
    assert.equal(signals[0].aborted, true, 'its signal aborts on disconnect')
    // Its base style: inline, so it sits in a link, a line of text or a table cell.
    const style = el.shadowRoot.querySelector('style')?.textContent ?? el.shadowRoot.adoptedStyleSheets?.map((sheet) => sheet.css).join('\n')
    assert.match(style, /:host\{display:inline-block;max-width:100%;vertical-align:middle\}/)
    assert.doesNotMatch(style, /display:block/)
  }))

test('display elements of one tag share their constructed sheets; a field element keeps its own', () =>
  inWindow(async ({ kit, window }) => {
    let built = 0
    window.CSSStyleSheet = class {
      constructor() {
        built++
      }
      replaceSync(css) {
        this.css = css
      }
    }
    kit.defineDisplay('kit-shared', { styles: 'b{}', render() {} })
    kit.defineElement('kit-own', { seam: 'field', styles: 'i{}', render() {} })
    const hostSheet = { css: 'host' }
    const host = Object.freeze({ abi: 1, nonce: null, stylesheets: [], adoptedStyleSheets: [hostSheet] })
    const make = (tag) => {
      const el = window.document.createElement(tag)
      el.shadowRoot.adoptedStyleSheets = []
      el.host = host
      window.document.body.append(el)
      return el
    }
    const [a, b] = [make('kit-shared'), make('kit-shared')]
    assert.equal(built, 2, 'the base and own sheets, built once')
    assert.deepEqual(a.shadowRoot.adoptedStyleSheets.map((sheet) => sheet.css), [':host{display:inline-block;max-width:100%;vertical-align:middle}', 'b{}', 'host'])
    assert.ok(a.shadowRoot.adoptedStyleSheets.every((sheet, index) => sheet === b.shadowRoot.adoptedStyleSheets[index]), 'the same sheet objects')
    const [c, d] = [make('kit-own'), make('kit-own')]
    assert.equal(built, 6, 'a field element builds its own, per instance')
    assert.ok(c.shadowRoot.adoptedStyleSheets[0] !== d.shadowRoot.adoptedStyleSheets[0])
  }))

test('fakeDisplayHost has the four display members; mountDisplay sets properties before connection and refuses backroom events', () =>
  inWindow(async ({ kit, testing, window }) => {
    const host = testing.fakeDisplayHost({ nonce: 'n1', stylesheets: ['/a.css'] })
    assert.ok(Object.isFrozen(host))
    assert.deepEqual(Object.keys(host).sort(), ['abi', 'adoptedStyleSheets', 'nonce', 'stylesheets'])
    assert.deepEqual([host.abi, host.nonce, host.stylesheets], [1, 'n1', ['/a.css']])
    const seen = []
    kit.defineDisplay('kit-mounted-display', {
      connected: (el) => seen.push([el.value, el.label, el.context.placement, el.context.resource, el.host.abi]),
      render: (el) => el.shadowRoot.replaceChildren(window.document.createElement('output')) || (el.shadowRoot.querySelector('output').textContent = String(el.label ?? el.value)),
    })
    const mounted = await testing.mountDisplay('kit-mounted-display', { props: { value: 'paid', label: 'Paid' }, context: { placement: 'peek' } })
    assert.deepEqual(seen, [['paid', 'Paid', 'peek', 'items', 1]])
    assert.equal(mounted.el.shadowRoot.querySelector('output').textContent, 'Paid')
    await mounted.set({ value: null, label: null })
    assert.equal(mounted.el.shadowRoot.querySelector('output').textContent, 'null')
    // A display element tells backroom nothing.
    assert.throws(() => mounted.el.dispatchEvent(new window.CustomEvent('backroom-change', { bubbles: true, detail: { value: 1 } })), /sends backroom no events/)
    assert.throws(() => mounted.el.dispatchEvent(new window.CustomEvent('backroom-open', { composed: true })), /sends backroom no events/)
    assert.equal(mounted.el.dispatchEvent(new window.CustomEvent('backroom-local')), true, 'a local event is its own')
    assert.equal(mounted.el.dispatchEvent(new window.Event('click', { bubbles: true })), true)
    mounted.unmount()
    assert.equal(mounted.el.isConnected, false)
  }))

/** The previous kit consumer's files, unchanged since ABI 1's first display types. */
const PREVIOUS_CONSUMER = {
  'field.js': 'c0161d5ee3426094a7f05d3dbbd31467edbef9988cbdcab967103058de516fb3',
  'widget.js': '2569de8351e7139e2169675be7f11875cf78ff36ef3366623466d55b9b862e0e',
  'page.js': 'ce4d9a64e5f3fede49623318ce8b0117600dca2b3f1110b8b91c2dd65f19d7a6',
  'shell.js': '281cc75eeda64bd2f91771bcb4b4eff5e6a1757c7f3fd2c6ed32f1e8c5d8dd91',
  'raw.js': '86917e15259c17301edc285885ba8511ca4e4c14e2b96efacd68a0e6c603ff94',
  'expect-errors.js': '898f023387bf3a90d419775249850c6c3d0d5d23995d9b01ded02a17e40f4d03',
}

/** The closed declarations: an exhaustive consumer of any of them breaks if one widens. */
const CLOSED = ['Seam', 'CommonContext', 'FieldContext', 'SeamProps', 'SeamEvents', 'Update', 'ElementSpec', 'KitElement']

/** `name`'s declaration in `text` (its JSDoc aside), from `export type|interface name` to the next top-level item. */
function declarationOf(text, name) {
  const start = text.search(new RegExp(`^export (?:declare )?(?:type|interface) ${name}\\b`, 'm'))
  assert.ok(start >= 0, `${name} is declared`)
  const rest = text.slice(start)
  const end = rest.slice(1).search(/^(?:export |\/\*\*|\/\/)/m)
  return (end < 0 ? rest : rest.slice(0, end + 1)).trimEnd()
}

test('the closed declarations are the previous ones; the previous consumer is unchanged and still compiles; the exhaustive consumer compiles against both', () => {
  const previous = (name) => readFileSync(testUrl(`fixtures/kit/v1-previous/${name}`), 'utf8')
  const abi = readFileSync(kitFile('abi.d.ts'), 'utf8')
  for (const name of CLOSED) assert.equal(declarationOf(abi, name), declarationOf(previous('abi.d.ts'), name), `${name} is unchanged`)
  for (const [name, hash] of Object.entries(PREVIOUS_CONSUMER)) assert.equal(createHash('sha256').update(readFileSync(testUrl(`kit-consumer/${name}`))).digest('hex'), hash, `${name} is unchanged`)

  // Against the previous declarations, in a staged tree: every import (the kit's URL and the
  // relative ones) resolves to them, and nothing under the real `test-dist`.
  const stage = testUrl('../test-dist/previous-consumer/')
  rmSync(stage, { recursive: true, force: true })
  const consumer = new URL('ui/test/kit-consumer/', stage)
  const declarations = new URL('ui/test-dist/kit/v1/', stage)
  mkdirSync(consumer, { recursive: true })
  mkdirSync(declarations, { recursive: true })
  const files = [...Object.keys(PREVIOUS_CONSUMER), 'exhaustive.js']
  for (const name of files) copyFileSync(testUrl(`kit-consumer/${name}`), new URL(name, consumer))
  for (const name of ['abi.d.ts', 'kit.d.ts', 'testing.d.ts']) copyFileSync(testUrl(`fixtures/kit/v1-previous/${name}`), new URL(name, declarations))
  const config = JSON.parse(readFileSync(testUrl('kit-consumer/jsconfig.json'), 'utf8'))
  config.compilerOptions.paths = { '/vendor/backroom/kit/v1/kit.js': ['../../test-dist/kit/v1/kit.d.ts'] }
  delete config.include
  config.files = files
  writeFileSync(new URL('jsconfig.json', consumer), JSON.stringify(config))
  const tscPath = testUrl('../node_modules/typescript/bin/tsc').pathname
  const project = new URL('jsconfig.json', consumer).pathname
  const tsc = spawnSync(process.execPath, [tscPath, '-p', project], { encoding: 'utf8' })
  assert.equal(tsc.status, 0, tsc.stdout + tsc.stderr)
  const listed = spawnSync(process.execPath, [tscPath, '-p', project, '--listFilesOnly'], { encoding: 'utf8' })
  assert.equal(listed.status, 0, listed.stdout + listed.stderr)
  const real = testUrl('../test-dist/kit/').pathname
  const used = listed.stdout.split('\n').filter(Boolean)
  assert.ok(used.some((file) => file.endsWith('previous-consumer/ui/test-dist/kit/v1/abi.d.ts')), used.join('\n'))
  assert.ok(!used.some((file) => file.startsWith(real)), `only the previous declarations: ${used.join('\n')}`)
  assert.deepEqual(readdirSync(consumer).sort(), [...files, 'jsconfig.json'].sort())
  rmSync(stage, { recursive: true, force: true })
})

test('defineFormElement declares form, host, context and its own props; ready after the first render, held for manual; a throwing first render never readies; a later one declines', () =>
  inWindow(async ({ kit, testing, window }) => {
    const Defined = kit.defineFormElement('kit-form', { props: ['tone'], render: (el) => el.shadowRoot.replaceChildren(window.document.createElement('p')) })
    for (const name of ['form', 'host', 'context', 'tone']) {
      const descriptor = Object.getOwnPropertyDescriptor(Defined.prototype, name)
      assert.ok(descriptor?.get && descriptor?.set, name)
    }
    const form = testing.fakeForm({ price: { value: '1.00', schema: { type: 'string', 'x-admin': { kind: 'decimal' } } } })
    const mounted = await testing.mountForm('kit-form', { form, context: { mode: 'edit', recordId: '7' } })
    assert.equal(form.readied, true, 'after the first render')
    assert.deepEqual([mounted.el.context.mode, mounted.el.context.recordId, mounted.el.context.binding], ['edit', '7', 'Details'])
    assert.equal(mounted.el.form.fields.price.value, '1.00')
    assert.ok(mounted.el.shadowRoot.querySelector('p'))
    assert.equal(mounted.el.focusField('price', []), false, 'no focus spec')

    // Manual: the element's own call readies it, not the render.
    let manual
    kit.defineFormElement('kit-form-manual', { ready: 'manual', render: (el) => (manual = el) })
    const held = testing.fakeForm({})
    await testing.mountForm('kit-form-manual', { form: held })
    assert.equal(held.readied, false)
    manual.form.ready()
    assert.equal(held.readied, true)

    // A throw in the first render: no ready, and the reaction reports it.
    const errors = []
    window.addEventListener('error', (event) => {
      errors.push(event.error?.message)
      event.preventDefault()
    })
    let fail = 'first'
    kit.defineFormElement('kit-form-throw', { props: ['x'], render: () => { if (fail) throw new Error(fail) } })
    const broken = testing.fakeForm({})
    const thrown = await testing.mountForm('kit-form-throw', { form: broken })
    assert.equal(broken.readied, false)
    assert.equal(broken.declined, undefined)
    assert.deepEqual(errors, ['first'])
    // A later render that throws declines with its text, and still reports it.
    fail = null
    thrown.el.remove()
    window.document.body.append(thrown.el)
    assert.equal(broken.readied, true)
    fail = 'later'
    thrown.el.x = 1
    await testing.settle()
    assert.equal(broken.declined, 'Error: later')
    assert.deepEqual(errors, ['first', 'later'])

    // `focus` becomes `focusField`; other kit elements answer false.
    kit.defineFormElement('kit-form-focus', {
      render: (el, { first }) => first && el.shadowRoot.append(kit.h('input', { id: 'price' })),
      focus: (el, name, path) => {
        el.shadowRoot.getElementById(name)?.focus()
        return path.length === 0
      },
    })
    const focusing = await testing.mountForm('kit-form-focus')
    assert.equal(focusing.el.focusField('price', []), true)
    assert.ok(focusing.el.shadowRoot.activeElement === focusing.el.shadowRoot.getElementById('price'))
    assert.equal(focusing.el.focusField('price', [0]), false)
    kit.defineElement('kit-not-form', { render() {} })
    assert.equal(window.document.createElement('kit-not-form').focusField('x', []), false)
  }))

test('ready waits for the linked stylesheets; a manual call before they settle is held until then', () =>
  inWindow(async ({ kit, testing, window }) => {
    const timers = []
    window.setTimeout = (fn, ms) => (timers.push({ fn, ms }), timers.length)
    window.clearTimeout = () => {}
    kit.defineFormElement('kit-form-linked', { render() {} })
    const form = testing.fakeForm({})
    const host = testing.fakeHost({ stylesheets: ['/a.css'], nonce: 'n1' })
    const linked = await testing.mountForm('kit-form-linked', { form, host })
    assert.equal(linked.el.style.visibility, 'hidden')
    assert.equal(form.readied, false, 'not before the sheet settles')
    linked.el.shadowRoot.querySelector('link').dispatchEvent(new window.Event('load'))
    assert.equal(form.readied, true)

    let manual
    kit.defineFormElement('kit-form-linked-manual', { ready: 'manual', render: (el) => (manual = el) })
    const held = testing.fakeForm({})
    await testing.mountForm('kit-form-linked-manual', { form: held, host: testing.fakeHost({ stylesheets: ['/b.css'] }) })
    manual.form.ready()
    assert.equal(held.readied, false, 'held until the sheet settles')
    timers.at(-1).fn()
    assert.equal(held.readied, true, 'after the wait')
    // A sheet that loads after the wait shows nothing again and asks no second time.
    manual.shadowRoot.querySelector('link').dispatchEvent(new window.Event('load'))
    manual.shadowRoot.querySelector('link').dispatchEvent(new window.Event('error'))
    assert.equal(held.calls.filter((call) => call.method === 'ready').length, 1, 'ready once')
  }))

test('fakeForm checks values as backroom does, logs calls and answers stale once retired; mountForm re-assigns the form', () =>
  inWindow(async ({ kit, testing }) => {
    const integer = { type: 'integer' }
    const form = testing.fakeForm({
      quantity: { value: 2, schema: integer },
      price: { value: '1.00', schema: { type: ['string', 'null'], 'x-admin': { kind: 'decimal' } } },
      status: { value: 'open', schema: { type: 'string', enum: ['open', 'closed'] } },
      locked: { value: 'x', writable: false },
    })
    assert.deepEqual(form.set('quantity', 3), { ok: true })
    assert.equal(form.fields.quantity.value, 3)
    assert.deepEqual(form.set('quantity', 2 ** 53), { ok: false, code: 'lossy' })
    assert.deepEqual(form.set('quantity', 1.5), { ok: false, code: 'invalid_value' })
    assert.deepEqual(form.set('quantity', 9007199254740993n), { ok: true })
    assert.deepEqual(form.fields.quantity.value, { digits: '9007199254740993' })
    assert.deepEqual(form.set('quantity', { digits: '-007' }), { ok: true })
    assert.equal(form.fields.quantity.value, -7)
    assert.deepEqual(form.setDraft('quantity', '3x'), { ok: true })
    assert.deepEqual([form.fields.quantity.value, form.fields.quantity.draft], [-7, '3x'])
    assert.deepEqual(form.setDraft('quantity', ' 12 '), { ok: true })
    assert.deepEqual([form.fields.quantity.value, form.fields.quantity.draft], [12, null])
    assert.deepEqual(form.set('price', 1.5), { ok: false, code: 'invalid_value' })
    assert.deepEqual(form.setDraft('price', ''), { ok: true })
    assert.equal(form.fields.price.value, null, 'a nullable decimal clears to null')
    assert.deepEqual(form.set('status', 'gone'), { ok: false, code: 'invalid_value' })
    // Enum values by their form: integers by their digits, anything else only as itself.
    const choices = testing.fakeForm({
      level: { value: 1, schema: { type: 'integer', enum: [0, 1, { digits: '9007199254740992' }] } },
      code: { value: 'EUR', schema: { type: 'string', enum: ['EUR', 'USD'] } },
      on: { value: '2026-01-01', schema: { type: ['string', 'null'], format: 'date' } },
    })
    assert.deepEqual(choices.set('level', 9007199254740993), { ok: false, code: 'lossy' }, 'a number that rounded onto a big choice')
    assert.deepEqual(choices.set('level', 9007199254740992n), { ok: true })
    assert.deepEqual(choices.set('level', { digits: '-0' }), { ok: true })
    assert.equal(choices.fields.level.value, 0)
    assert.deepEqual(choices.set('level', { digits: '01' }), { ok: true })
    assert.equal(choices.fields.level.value, 1)
    assert.deepEqual(choices.set('level', '1'), { ok: false, code: 'invalid_value' }, 'text isn\'t an integer choice')
    assert.deepEqual(choices.set('code', { digits: '"EUR"' }), { ok: false, code: 'invalid_value' })
    assert.deepEqual(choices.set('code', { toJSON: () => 'EUR' }), { ok: false, code: 'invalid_value' })
    assert.deepEqual(choices.set('code', 'USD'), { ok: true })
    // Years before 100 are real years.
    assert.deepEqual(choices.setDraft('on', '0050-02-28'), { ok: true })
    assert.equal(choices.fields.on.value, '0050-02-28')
    assert.deepEqual(choices.setDraft('on', '0050-02-29'), { ok: true })
    assert.equal(choices.fields.on.draft, '0050-02-29', 'not a leap year: a draft')
    // `options` refuses in backroom's order, skipping only `busy`, and wants text.
    const provider = { type: ['string', 'null'], 'x-admin': { options: 'dynamic' } }
    const busy = testing.fakeForm({ a: { value: 'x', writable: false, schema: provider }, b: { value: 'y', schema: provider } }, { busy: true })
    assert.deepEqual(await busy.options('a', ''), { ok: false, code: 'not_writable' })
    assert.deepEqual(await busy.options('b', ''), { ok: true, choices: [] })
    assert.deepEqual(await busy.options('b', undefined), { ok: false, code: 'invalid_value' })
    assert.deepEqual(form.setDraft('status', 'open'), { ok: false, code: 'invalid_value' })
    assert.deepEqual(form.set('locked', 'y'), { ok: false, code: 'not_writable' })
    assert.deepEqual(form.set('missing', 'y'), { ok: false, code: 'unavailable' })
    assert.deepEqual(form.reset('quantity'), { ok: true })
    assert.equal(form.fields.quantity.value, 2)
    assert.equal(form.calls.length, 14)
    assert.deepEqual(form.calls[0], { method: 'set', name: 'quantity', value: 3, result: { ok: true } })
    assert.deepEqual(await form.options('status', ''), { ok: false, code: 'invalid_value' }, 'an enum\'s schema has its choices')
    assert.deepEqual(testing.fakeForm({ a: { value: 'x' } }, { busy: true }).set('a', 'y'), { ok: false, code: 'busy' })
    assert.deepEqual(testing.fakeForm({ a: { value: 'x' } }, { readOnly: true }).set('a', 'y'), { ok: false, code: 'read_only' })
    form.retire()
    assert.deepEqual(form.set('quantity', 4), { ok: false, code: 'stale' })
    assert.deepEqual(await form.options('status', ''), { ok: false, code: 'stale' })

    const seen = []
    kit.defineFormElement('kit-form-update', { render: (el) => seen.push(el.form.fields.n?.value) })
    const live = testing.fakeForm({ n: { value: 1 } })
    const mounted = await testing.mountForm('kit-form-update', { form: live })
    live.set('n', 2)
    await mounted.update(live)
    assert.deepEqual(seen, [1, 2])
    assert.ok(mounted.form === live)
  }))

test('the composer sketch: clearing the quantity or the product before the price read lands leaves the estimate empty', () =>
  inWindow(async ({ testing }) => {
    await import(testUrl('fixtures/kit/compose.js').href)
    const run = async (clear) => {
      let land
      const host = testing.fakeHost({ api: () => new Promise((resolve) => (land = resolve)) })
      const form = testing.fakeForm(
        {
          product_id: { value: 7, choiceLabel: 'Lamp', schema: { type: ['integer', 'null'], 'x-admin': { relation: { target_resource: 'products' } } } },
          quantity: { value: 2, schema: { type: 'integer' } },
          warehouse: { value: 'north', schema: { type: ['string', 'null'], 'x-admin': { options: 'dynamic' } } },
        },
        { options: (name) => ({ ok: true, choices: name === 'warehouse' ? [{ value: 'north', label: 'North' }] : [] }) },
      )
      const mounted = await testing.mountForm('ops-compose', { form, host, context: { binding: 'order' } })
      assert.equal(host.calls[0].path, '/resources/products/7?fields=price')
      if (clear) {
        assert.deepEqual(form.set(clear, clear === 'quantity' ? undefined : null), { ok: true })
        await mounted.update(form)
      }
      land({ data: { price: '2.50' } })
      await testing.settle()
      await testing.settle()
      return mounted.el.shadowRoot.getElementById('estimate').textContent
    }
    assert.equal(await run(null), 'Estimate (base order): 5.00')
    assert.equal(await run('quantity'), '')
    assert.equal(await run('product_id'), '')
  }))

/** The names closed before form elements joined ABI 1: the seam names and the display names. */
const CLOSED_BEFORE_FORMS = [...CLOSED, 'DisplayContext', 'DisplayElementProps', 'DisplayHostV1', 'DisplaySpec', 'KitDisplayElement']

test('the names closed before form elements are unchanged; every earlier consumer compiles against the earlier declarations; the form consumers compile and refuse misuse', () => {
  const previous = (name) => readFileSync(testUrl(`fixtures/kit/v1-previous-m56/${name}`), 'utf8')
  const abi = readFileSync(kitFile('abi.d.ts'), 'utf8')
  for (const name of CLOSED_BEFORE_FORMS) assert.equal(declarationOf(abi, name), declarationOf(previous('abi.d.ts'), name), `${name} is unchanged`)
  const kitDeclarations = readFileSync(kitFile('kit.d.ts'), 'utf8')
  for (const name of ['defineElement', 'defineDisplay', 'h', 'emitChange', 'paths']) {
    const declared = (text) => text.split('\n').filter((line) => new RegExp(`export declare (function|const) ${name}\\b`).test(line)).join('\n')
    assert.equal(declared(kitDeclarations), declared(previous('kit.d.ts')), `${name} is unchanged`)
  }

  const stage = testUrl('../test-dist/previous-m56-consumer/')
  rmSync(stage, { recursive: true, force: true })
  const consumer = new URL('ui/test/kit-consumer/', stage)
  const declarations = new URL('ui/test-dist/kit/v1/', stage)
  mkdirSync(consumer, { recursive: true })
  mkdirSync(declarations, { recursive: true })
  const files = readdirSync(testUrl('kit-consumer/')).filter((name) => name.endsWith('.js') && !name.includes('form') && !name.includes('screen') && !name.includes('typed'))
  for (const name of files) copyFileSync(testUrl(`kit-consumer/${name}`), new URL(name, consumer))
  for (const name of ['abi.d.ts', 'kit.d.ts', 'testing.d.ts']) copyFileSync(testUrl(`fixtures/kit/v1-previous-m56/${name}`), new URL(name, declarations))
  const config = JSON.parse(readFileSync(testUrl('kit-consumer/jsconfig.json'), 'utf8'))
  config.compilerOptions.paths = { '/vendor/backroom/kit/v1/kit.js': ['../../test-dist/kit/v1/kit.d.ts'] }
  delete config.include
  config.files = files
  writeFileSync(new URL('jsconfig.json', consumer), JSON.stringify(config))
  const tscPath = testUrl('../node_modules/typescript/bin/tsc').pathname
  const tsc = spawnSync(process.execPath, [tscPath, '-p', new URL('jsconfig.json', consumer).pathname], { encoding: 'utf8' })
  assert.equal(tsc.status, 0, tsc.stdout + tsc.stderr)
  rmSync(stage, { recursive: true, force: true })

  // Against the new declarations: each expected error is still an error (an unused one fails).
  const own = spawnSync(process.execPath, [tscPath, '-p', testUrl('kit-consumer/jsconfig.json').pathname], { encoding: 'utf8' })
  assert.equal(own.status, 0, own.stdout + own.stderr)
  assert.match(readFileSync(testUrl('kit-consumer/expect-errors-form.js'), 'utf8'), /el\.form\.set\(1, 'x'\)/)
})

test('defineScreen declares its mode\'s props; ready after the first render; ready and decline are the same functions for the element and reach the host\'s current ones; a later throw declines', () =>
  inWindow(async ({ kit, testing, window }) => {
    const Index = kit.defineScreen('kit-board', { mode: 'index', props: ['tone'], render: (el) => el.shadowRoot.replaceChildren(window.document.createElement('p')) })
    for (const name of ['page', 'refresh', 'ready', 'decline', 'host', 'context', 'tone']) {
      const descriptor = Object.getOwnPropertyDescriptor(Index.prototype, name)
      assert.ok(descriptor?.get && descriptor?.set, name)
    }
    assert.equal(Object.getOwnPropertyDescriptor(Index.prototype, 'detail'), undefined)
    const Detail = kit.defineScreen('kit-review', { mode: 'detail', render() {} })
    for (const name of ['detail', 'refresh', 'ready', 'decline']) assert.ok(Object.getOwnPropertyDescriptor(Detail.prototype, name)?.get, name)
    assert.equal(Object.getOwnPropertyDescriptor(Detail.prototype, 'page'), undefined)

    const page = testing.fakePage([{ id: 1, values: { title: 'A' } }])
    const board = await testing.mountScreen('kit-board', { mode: 'index', page })
    assert.equal(board.readied, true, 'after the first render')
    assert.ok(board.el.page === page)
    assert.deepEqual([board.el.context.mode, board.el.context.recordId, board.el.context.readOnly], ['index', null, false])

    // The element keeps one `ready` and one `decline`; a host that sets new ones is reached through them.
    const kept = { ready: board.el.ready, decline: board.el.decline }
    const calls = []
    board.el.ready = () => calls.push('ready')
    board.el.decline = (reason) => calls.push(`decline:${reason}`)
    await testing.settle()
    assert.ok(board.el.ready === kept.ready && board.el.decline === kept.decline, 'stable')
    kept.ready()
    kept.decline('no lanes')
    assert.deepEqual(calls, ['ready', 'decline:no lanes'])

    // Manual: the element's own call readies it; held until a linked sheet settles.
    let manual
    kit.defineScreen('kit-review-manual', { mode: 'detail', ready: 'manual', render: (el) => (manual = el) })
    const timers = []
    window.setTimeout = (fn, ms) => (timers.push({ fn, ms }), timers.length)
    window.clearTimeout = () => {}
    const held = await testing.mountScreen('kit-review-manual', { mode: 'detail', host: testing.fakeHost({ stylesheets: ['/a.css'] }) })
    assert.equal(held.readied, false)
    manual.ready()
    assert.equal(held.readied, false, 'held until the sheet settles')
    manual.shadowRoot.querySelector('link').dispatchEvent(new window.Event('load'))
    assert.equal(held.readied, true)

    // A throwing first render never readies; a later one declines with its text.
    const errors = []
    window.addEventListener('error', (event) => {
      errors.push(event.error?.message)
      event.preventDefault()
    })
    let fail = 'first'
    kit.defineScreen('kit-board-throw', { mode: 'index', render: () => { if (fail) throw new Error(fail) } })
    const thrown = await testing.mountScreen('kit-board-throw', { mode: 'index' })
    assert.deepEqual([thrown.readied, thrown.declined, errors], [false, undefined, ['first']])
    fail = null
    thrown.el.remove()
    window.document.body.append(thrown.el)
    assert.equal(thrown.readied, true)
    fail = 'later'
    await thrown.update(testing.fakePage([]))
    assert.equal(thrown.declined, 'Error: later')
  }))

test('fakePage and fakeRecord build what backroom builds; moves check stale, unavailable, read_only and busy first; fileUrl stops once a snapshot is replaced', () =>
  inWindow(async ({ kit, testing }) => {
    let open
    const page = testing.fakePage(
      [
        { id: 1, values: { title: 'A', status: 'draft' }, labels: { author_id: { 3: 'Ann' } }, moves: [{ action: 'publish', label: 'Publish', result: () => new Promise((resolve) => (open = resolve)) }] },
        { id: 2, values: { title: 'B' }, moves: [{ action: 'publish', refusal: 'Already published.' }], tone: { tone: 'positive', label: 'Live' } },
      ],
      { page: 2, hasMore: true },
    )
    assert.ok(Object.isFrozen(page) && Object.isFrozen(page.rows[0]) && Object.isFrozen(page.rows[0].moves[0]))
    assert.deepEqual([page.count, page.page, page.hasMore, page.state, page.error, [...page.fields]], [2, 2, true, 'ready', null, ['title', 'status']])
    assert.deepEqual(Object.keys(page.rows[0]), ['id', 'values', 'labels', 'moves'], 'empty optional keys are absent')
    assert.deepEqual(page.rows[1].tone, { tone: 'positive', label: 'Live' })
    assert.equal(page.rows[0].id, '1')
    const first = page.rows[0].moves[0].run()
    assert.deepEqual(await page.rows[0].moves[0].run(), { kind: 'refused', code: 'busy' }, 'one dialog at a time')
    open({ kind: 'cancelled' })
    assert.deepEqual(await first, { kind: 'cancelled' })
    assert.deepEqual(await page.rows[1].moves[0].run(), { kind: 'refused', code: 'unavailable' })
    assert.deepEqual(page.runs.map((run) => [run.id, run.result.kind]), [['1', 'refused'], ['1', 'cancelled'], ['2', 'refused']])
    assert.deepEqual(await testing.fakePage([{ id: 1, moves: [{ action: 'a' }] }], { readOnly: true }).rows[0].moves[0].run(), { kind: 'refused', code: 'read_only' })
    assert.deepEqual(await testing.fakePage([{ id: 1, moves: [{ action: 'a' }] }], { state: 'stale' }).rows[0].moves[0].run(), { kind: 'refused', code: 'stale' })
    assert.deepEqual(await testing.fakePage([{ id: 1, moves: [{ action: 'a' }] }]).rows[0].moves[0].run(), { kind: 'done', outcome: { status: 'completed' } })
    page.retire()
    assert.deepEqual(await page.rows[0].moves[0].run(), { kind: 'refused', code: 'stale' })
    const failed = testing.fakePage([{ id: 1 }], { state: 'error' })
    assert.deepEqual([failed.rows.length, failed.error.code], [0, 'network_error'])

    const detail = testing.fakeRecord({ name: 'Acme', contract: { name: 'c.pdf' }, logo: null }, { id: 9, files: { contract: '/f/contract', logo: '/f/logo' }, pending: 2, actions: [{ action: 'rotate_key' }] })
    assert.deepEqual([detail.record.id, detail.record.pending, detail.record.actions[0].label], ['9', 2, 'rotate_key'])
    assert.equal(detail.fileUrl('contract'), '/f/contract')
    assert.equal(detail.fileUrl('contract', { download: true }), '/f/contract?download=1')
    assert.equal(detail.fileUrl('logo'), null, 'no file value')
    assert.equal(detail.fileUrl('name'), null, 'not a file')
    assert.deepEqual([testing.fakeRecord(null, { state: 'loading' }).record, testing.fakeRecord({}, { state: 'error' }).record], [null, null])

    kit.defineScreen('kit-review-files', { mode: 'detail', render() {} })
    const mounted = await testing.mountScreen('kit-review-files', { mode: 'detail', detail })
    assert.equal(mounted.el.context.recordId, '9')
    const next = testing.fakeRecord({ name: 'Acme', contract: { name: 'c.pdf' } }, { id: 9, files: { contract: '/f/contract' } })
    await mounted.update(next)
    assert.equal(detail.fileUrl('contract'), null, 'the replaced snapshot no longer answers')
    assert.deepEqual(await detail.record.actions[0].run(), { kind: 'refused', code: 'stale' })
    assert.equal(next.fileUrl('contract'), '/f/contract')
    mounted.el.refresh()
    assert.equal(mounted.refreshes, 1)
    mounted.unmount()
    mounted.el.ready()
    mounted.el.refresh()
    assert.deepEqual([mounted.readied, mounted.refreshes], [true, 1], 'nothing counts after the mount ends')
    assert.equal(next.fileUrl('contract'), null, 'the snapshot it held stops with the mount')

    kit.defineScreen('kit-board-gone', { mode: 'index', render() {} })
    const shown = testing.fakePage([{ id: 1, moves: [{ action: 'a' }] }])
    const board = await testing.mountScreen('kit-board-gone', { mode: 'index', page: shown })
    const kept = shown.rows[0].moves[0]
    board.unmount()
    assert.deepEqual(await kept.run(), { kind: 'refused', code: 'stale' }, 'a move kept past the mount')
  }))

/** The names closed before screens joined ABI 1: the form element names. */
const CLOSED_BEFORE_SCREENS = [...CLOSED_BEFORE_FORMS, 'FormValue', 'FormFields', 'FormRefusalCode', 'FormResult', 'FormContext', 'FormFieldState', 'FormChoice', 'FormOptionsReply', 'FormBindingV1', 'FormElementProps', 'FormElementMethods', 'KitFormElement', 'FormElementSpec']

test('the names closed before screens are unchanged; every earlier consumer compiles against the earlier declarations; the screen consumers compile and refuse misuse', () => {
  const previous = (name) => readFileSync(testUrl(`fixtures/kit/v1-previous-m57/${name}`), 'utf8')
  const abi = readFileSync(kitFile('abi.d.ts'), 'utf8')
  for (const name of CLOSED_BEFORE_SCREENS) assert.equal(declarationOf(abi, name), declarationOf(previous('abi.d.ts'), name), `${name} is unchanged`)
  const kitDeclarations = readFileSync(kitFile('kit.d.ts'), 'utf8')
  const declared = (text, name) => text.split('\n').filter((line) => new RegExp(`export declare (function|const) ${name}\\b`).test(line)).join('\n')
  for (const name of ['defineElement', 'defineDisplay', 'defineFormElement', 'h', 'emitChange', 'paths']) assert.equal(declared(kitDeclarations, name), declared(previous('kit.d.ts'), name), `${name} is unchanged`)
  const testingDeclarations = readFileSync(kitFile('testing.d.ts'), 'utf8')
  for (const name of ['setupDom', 'fakeHost', 'mount', 'settle', 'fakeDisplayHost', 'mountDisplay', 'fakeForm', 'mountForm']) assert.equal(declared(testingDeclarations, name), declared(previous('testing.d.ts'), name), `${name} is unchanged`)

  const stage = testUrl('../test-dist/previous-m57-consumer/')
  rmSync(stage, { recursive: true, force: true })
  const consumer = new URL('ui/test/kit-consumer/', stage)
  const declarations = new URL('ui/test-dist/kit/v1/', stage)
  mkdirSync(consumer, { recursive: true })
  mkdirSync(declarations, { recursive: true })
  const files = readdirSync(testUrl('kit-consumer/')).filter((name) => name.endsWith('.js') && !name.includes('screen') && !name.includes('typed'))
  for (const name of files) copyFileSync(testUrl(`kit-consumer/${name}`), new URL(name, consumer))
  for (const name of ['abi.d.ts', 'kit.d.ts', 'testing.d.ts']) copyFileSync(testUrl(`fixtures/kit/v1-previous-m57/${name}`), new URL(name, declarations))
  const config = JSON.parse(readFileSync(testUrl('kit-consumer/jsconfig.json'), 'utf8'))
  config.compilerOptions.paths = { '/vendor/backroom/kit/v1/kit.js': ['../../test-dist/kit/v1/kit.d.ts'] }
  delete config.include
  config.files = files
  writeFileSync(new URL('jsconfig.json', consumer), JSON.stringify(config))
  const tscPath = testUrl('../node_modules/typescript/bin/tsc').pathname
  const tsc = spawnSync(process.execPath, [tscPath, '-p', new URL('jsconfig.json', consumer).pathname], { encoding: 'utf8' })
  assert.equal(tsc.status, 0, tsc.stdout + tsc.stderr)
  rmSync(stage, { recursive: true, force: true })

  const own = spawnSync(process.execPath, [tscPath, '-p', testUrl('kit-consumer/jsconfig.json').pathname], { encoding: 'utf8' })
  assert.equal(own.status, 0, own.stdout + own.stderr)
  assert.match(readFileSync(testUrl('kit-consumer/expect-errors-screen.js'), 'utf8'), /run\(1\)/)
})

test('scenario copies a form, page or record into the restricted, pending, missing and stale states, refusing in backroom\'s order', () =>
  inWindow(async ({ kit, testing }) => {
    const { scenario } = testing
    const provider = { type: ['string', 'null'], 'x-admin': { options: 'dynamic' } }
    let answer
    const form = testing.fakeForm(
      { name: { value: 'A' }, quantity: { value: 2, schema: { type: 'integer' } }, warehouse: { value: null, schema: provider } },
      { options: () => new Promise((resolve) => (answer = resolve)) },
    )

    // Restricted: every member read-only without names, the named ones with; the fake stays writable.
    const all = scenario(form, 'restricted')
    assert.ok(Object.isFrozen(all))
    assert.deepEqual(Object.values(all.fields).map((entry) => entry.writable), [false, false, false])
    assert.deepEqual(all.set('name', 'B'), { ok: false, code: 'not_writable' })
    assert.equal(form.fields.name.writable, true)
    const some = scenario(form, 'restricted', ['quantity'])
    assert.deepEqual([some.fields.name.writable, some.fields.quantity.writable], [true, false])
    // Pending: every edit answers `busy`, before `not_writable`, the fields still readable; `busy`
    // itself is a save in flight, as backroom publishes it, so it stays false.
    const waiting = scenario(all, 'pending')
    assert.equal(waiting.busy, false)
    assert.equal(testing.fakeForm({ name: { value: 'A' } }, { busy: true }).busy, true, 'a save in flight')
    assert.deepEqual(waiting.set('name', 'B'), { ok: false, code: 'busy' })
    assert.deepEqual(scenario(form, 'pending').setDraft('quantity', '3'), { ok: false, code: 'busy' })
    assert.equal(waiting.fields.name.value, 'A')
    // Missing: the named members are gone and answer `unavailable`.
    const missing = scenario(form, 'missing', ['warehouse'])
    assert.ok(!('warehouse' in missing.fields))
    assert.deepEqual(missing.set('warehouse', 'w'), { ok: false, code: 'unavailable' })
    assert.deepEqual(await missing.options('warehouse', 'x'), { ok: false, code: 'unavailable' })
    assert.deepEqual(form.calls.at(-1), { method: 'options', name: 'warehouse', value: 'x', result: { ok: false, code: 'unavailable' } }, 'a refused read is logged with its reply')
    assert.throws(() => scenario(form, 'missing'), TypeError)
    assert.throws(() => scenario(form, 'gone'), TypeError)
    // `pending` and `stale` take no names on a form either (thrown before `stale` retires anything).
    assert.throws(() => scenario(form, 'pending', ['name']), TypeError)
    assert.throws(() => scenario(form, 'stale', ['name']), TypeError)
    assert.deepEqual(form.set('name', 'A'), { ok: true }, 'a refused `stale` retired nothing')
    // A copy shares the draft and the log: an edit through one shows through the others.
    assert.deepEqual(some.set('name', 'B'), { ok: true })
    assert.equal(form.fields.name.value, 'B')
    const logged = form.calls.length
    assert.deepEqual(waiting.set('name', 'C'), { ok: false, code: 'busy' })
    assert.deepEqual(form.calls.slice(logged), [{ method: 'set', name: 'name', value: 'C', result: { ok: false, code: 'busy' } }], 'a refused call is logged with its answer')
    assert.equal(form.fields.name.value, 'B', 'and changes nothing')
    // Pending lasts until the test hands the element another form.
    kit.defineFormElement('kit-scenario-form', { render() {} })
    const mounted = await testing.mountForm('kit-scenario-form', { form: waiting })
    assert.equal(mounted.el.form.busy, false)
    assert.deepEqual(mounted.el.form.set('name', 'D'), { ok: false, code: 'busy' })
    await mounted.update(form)
    assert.equal(mounted.el.form.busy, false)
    assert.deepEqual(mounted.el.form.set('name', 'D'), { ok: true })
    mounted.unmount()
    // A read answers and is logged with its reply.
    const read = form.options('warehouse', 'nor')
    answer({ ok: true, choices: [{ value: 'n', label: 'North' }] })
    assert.deepEqual(await read, { ok: true, choices: [{ value: 'n', label: 'North' }] })
    assert.deepEqual(form.calls.at(-1).result, { ok: true, choices: [{ value: 'n', label: 'North' }] })
    // A copy retired with a read outstanding: the read ends `stale` at once, before its reply comes.
    const copy = scenario(form, 'restricted', ['name'])
    const held = copy.options('warehouse', 'so')
    const heldCall = form.calls.at(-1)
    copy.retire()
    assert.deepEqual(await held, { ok: false, code: 'stale' })
    assert.deepEqual(heldCall.result, { ok: false, code: 'stale' })
    answer({ ok: true, choices: [] })
    await testing.settle()
    assert.deepEqual(heldCall.result, { ok: false, code: 'stale' }, 'the late reply is dropped')
    // Stale retires the fake and every copy: a read in flight resolves `stale` at once, later calls too.
    const reading = form.options('warehouse', 'no')
    const readingCall = form.calls.at(-1)
    const stale = scenario(form, 'stale')
    assert.deepEqual(await reading, { ok: false, code: 'stale' })
    assert.deepEqual(readingCall, { method: 'options', name: 'warehouse', value: 'no', result: { ok: false, code: 'stale' } })
    answer({ ok: true, choices: [{ value: 'n', label: 'North' }] })
    assert.deepEqual(form.set('name', 'E'), { ok: false, code: 'stale' })
    assert.deepEqual(stale.set('name', 'E'), { ok: false, code: 'stale' })
    assert.deepEqual(some.set('name', 'E'), { ok: false, code: 'stale' })

    const link = { href: '/admin/resources/users/3', label: 'Ann', kind: 'record' }
    const page = testing.fakePage(
      [{ id: 1, values: { title: 'A', author_id: 3 }, labels: { author_id: { 3: 'Ann' } }, links: { author_id: link }, truncated: ['title'], moves: [{ action: 'publish' }, { action: 'archive' }] }],
      { hasMore: true, error: { code: 'x', message: 'y' } },
    )
    // Restricted: the named fields leave the values and `fields`, the named actions their moves.
    const restricted = scenario(page, 'restricted', ['author_id', 'publish'])
    assert.ok(Object.isFrozen(restricted) && Object.isFrozen(restricted.rows[0]))
    assert.deepEqual([...restricted.fields], ['title'])
    assert.deepEqual([Object.keys(restricted.rows[0].values), Object.keys(restricted.rows[0].labels), Object.keys(restricted.rows[0].links)], [['title'], [], []])
    assert.deepEqual(restricted.rows[0].moves.map((move) => move.action), ['archive'])
    // Missing: the values, labels, links and truncation of the named fields; `fields` and moves stay.
    const absent = scenario(page, 'missing', ['author_id', 'title'])
    assert.deepEqual([[...absent.fields], Object.keys(absent.rows[0].values), Object.keys(absent.rows[0].labels), Object.keys(absent.rows[0].links), [...absent.rows[0].truncated]], [['title', 'author_id'], [], [], [], []])
    assert.equal(absent.rows[0].moves.length, 2)
    // Pending: the first read.
    const loading = scenario(page, 'pending')
    assert.deepEqual([loading.rows.length, loading.state, loading.count, loading.error, loading.hasMore], [0, 'loading', 0, null, false])
    for (const names of [undefined, []]) {
      assert.throws(() => scenario(page, 'restricted', names), TypeError)
      assert.throws(() => scenario(page, 'missing', names), TypeError)
    }
    assert.throws(() => scenario(page, 'pending', ['title']), TypeError)
    // A copy's move runs through the fake, into the fake's log.
    assert.deepEqual(await restricted.rows[0].moves[0].run(), { kind: 'done', outcome: { status: 'completed' } })
    assert.deepEqual(page.runs.map((run) => run.action), ['archive'])
    // Stale: the copy and the original refuse.
    const gone = scenario(page, 'stale')
    assert.equal(gone.state, 'stale')
    assert.deepEqual(await gone.rows[0].moves[0].run(), { kind: 'refused', code: 'stale' })
    assert.deepEqual(await page.rows[0].moves[1].run(), { kind: 'refused', code: 'stale' })

    const record = testing.fakeRecord(
      { name: 'Acme', contract: { name: 'c.pdf' }, owner_id: 3 },
      { files: { contract: '/f/contract' }, labels: { owner_id: { 3: 'Ann' } }, links: { owner_id: link }, inline: { contract: { rows: [] } }, truncated: ['name'], actions: [{ action: 'rotate_key' }, { action: 'close' }] },
    )
    const hidden = scenario(record, 'restricted', ['contract', 'rotate_key'])
    assert.deepEqual([Object.keys(hidden.record.values), hidden.record.actions.map((action) => action.action)], [['name', 'owner_id'], ['close']])
    assert.equal(hidden.fileUrl('contract'), null)
    const lost = scenario(record, 'missing', ['contract', 'owner_id', 'name'])
    assert.deepEqual([Object.keys(lost.record.values), Object.keys(lost.record.labels), Object.keys(lost.record.links), Object.keys(lost.record.inline), [...lost.record.truncated]], [[], [], [], [], []])
    assert.equal(lost.fileUrl('contract'), null)
    assert.equal(record.fileUrl('contract'), '/f/contract', 'the fake still answers')
    const first = scenario(testing.fakeRecord({ name: 'A' }, { state: 'error', error: { code: 'x', message: 'y' } }), 'pending')
    assert.deepEqual([first.record, first.state, first.error, first.fileUrl('contract')], [null, 'loading', null, null])
    // A record already `null` (a failed read) takes `restricted` and `missing` without throwing.
    const failed = testing.fakeRecord(null, { state: 'error' })
    assert.equal(scenario(failed, 'restricted', ['name']).record, null)
    assert.equal(scenario(failed, 'missing', ['name']).record, null)
    assert.throws(() => scenario(record, 'missing'), TypeError)
    assert.throws(() => scenario(record, 'stale', ['name']), TypeError)
    const ended = scenario(record, 'stale')
    assert.equal(ended.fileUrl('contract'), null)
    assert.equal(record.fileUrl('contract'), null, 'the fake is retired too')
    assert.deepEqual(await record.record.actions[0].run(), { kind: 'refused', code: 'stale' })
    assert.throws(() => scenario({}, 'pending'), TypeError)

    // A copy retired while its move is in flight answers `stale`, and logs it: on an unmount for a page,
    // on an update for a record, and through a copy of a copy.
    /** @type {(result: unknown) => void} */
    let release = () => {}
    const slow = () => new Promise((resolve) => (release = resolve))
    const finished = { kind: 'done', outcome: { status: 'completed' } }
    kit.defineScreen('kit-scenario-board', { mode: 'index', render() {} })
    const slowPage = testing.fakePage([{ id: 7, values: { title: 'S' }, moves: [{ action: 'ship', result: slow }] }])
    const board = await testing.mountScreen('kit-scenario-board', { mode: 'index', page: scenario(slowPage, 'restricted', ['title']) })
    const shipping = board.el.page.rows[0].moves[0].run()
    board.unmount()
    release(finished)
    assert.deepEqual(await shipping, { kind: 'refused', code: 'stale' })
    assert.deepEqual(slowPage.runs.map((run) => run.result), [{ kind: 'refused', code: 'stale' }])
    const again = slowPage.rows[0].moves[0].run()
    release(finished)
    assert.deepEqual(await again, finished, 'the fake itself stays live')

    kit.defineScreen('kit-scenario-review', { mode: 'detail', render() {} })
    const slowRecord = testing.fakeRecord({ name: 'R' }, { actions: [{ action: 'rotate_key', result: slow }] })
    const review = await testing.mountScreen('kit-scenario-review', { mode: 'detail', detail: scenario(scenario(slowRecord, 'missing', ['name']), 'restricted', ['nothing']) })
    const rotating = review.el.detail.record.actions[0].run()
    await review.update(testing.fakeRecord({ name: 'R' }))
    release(finished)
    assert.deepEqual(await rotating, { kind: 'refused', code: 'stale' })
    assert.deepEqual(slowRecord.runs.map((run) => run.result), [{ kind: 'refused', code: 'stale' }])
    review.unmount()

    // Retired before the result comes: the run ends `stale` at once, logged once, and the dialog slot
    // is free for the original's next move.
    /** @type {(result: unknown) => void} */
    let never = () => {}
    const hanging = testing.fakePage([{ id: 8, values: { title: 'H' }, moves: [{ action: 'ship', result: () => new Promise((resolve) => (never = resolve)) }, { action: 'hold' }] }])
    const hangingBoard = await testing.mountScreen('kit-scenario-board', { mode: 'index', page: scenario(hanging, 'restricted', ['title']) })
    const stuck = hangingBoard.el.page.rows[0].moves[0].run()
    hangingBoard.unmount()
    assert.deepEqual(await stuck, { kind: 'refused', code: 'stale' })
    assert.deepEqual(await hanging.rows[0].moves[1].run(), finished, 'not busy: the slot was released')
    never(finished)
    await testing.settle()
    assert.deepEqual(hanging.runs.map((run) => [run.action, run.result.kind]), [['ship', 'refused'], ['hold', 'done']], 'each run logged once')

    // Replacing a snapshot retires that one only: the record replaced by its own copy, then the copy
    // by a copy of it. The new snapshot's file and actions work; the old one's are retired.
    const original = testing.fakeRecord({ name: 'Acme', contract: { name: 'c.pdf' } }, { files: { contract: '/f/c' }, actions: [{ action: 'close' }] })
    const replaced = await testing.mountScreen('kit-scenario-review', { mode: 'detail', detail: original })
    const narrowed = scenario(original, 'restricted', ['name'])
    await replaced.update(narrowed)
    assert.equal(narrowed.fileUrl('contract'), '/f/c')
    assert.deepEqual(await narrowed.record.actions[0].run(), finished)
    assert.equal(original.fileUrl('contract'), null)
    assert.deepEqual(await original.record.actions[0].run(), { kind: 'refused', code: 'stale' })
    const narrower = scenario(narrowed, 'missing', ['nothing'])
    await replaced.update(narrower)
    assert.equal(narrower.fileUrl('contract'), '/f/c')
    assert.deepEqual(await narrower.record.actions[0].run(), finished)
    assert.equal(narrowed.fileUrl('contract'), null)
    assert.deepEqual(await narrowed.record.actions[0].run(), { kind: 'refused', code: 'stale' })
    assert.equal(scenario(narrowed, 'restricted', ['contract']).fileUrl('contract'), null, "a copy's own removals still hold")
    replaced.unmount()
  }))

/** The names `testing.d.ts` declared before the harness states. */
const TESTING_BEFORE_STATES = ['setupDom', 'fakeHost', 'mount', 'settle', 'fakeDisplayHost', 'mountDisplay', 'fakeForm', 'mountForm', 'fakePage', 'fakeRecord', 'mountScreen']

test('the ABI and the kit are the previous ones; testing.d.ts only adds the states; every earlier consumer compiles against the earlier declarations; the typed consumers compile and refuse misuse', () => {
  const previous = (name) => readFileSync(testUrl(`fixtures/kit/v1-previous-m58/${name}`), 'utf8')
  for (const name of ['abi.d.ts', 'kit.d.ts']) assert.equal(readFileSync(kitFile(name), 'utf8'), previous(name), `${name} is unchanged`)
  const testingDeclarations = readFileSync(kitFile('testing.d.ts'), 'utf8')
  const declared = (text, name) => text.split('\n').filter((line) => new RegExp(`export declare (function|const) ${name}\\b`).test(line)).join('\n')
  for (const name of TESTING_BEFORE_STATES) assert.equal(declared(testingDeclarations, name), declared(previous('testing.d.ts'), name), `${name} is unchanged`)
  // Everything before is kept as it was; what follows declares only the states.
  const before = previous('testing.d.ts').replace(/export \{\};\n$/, '')
  assert.ok(testingDeclarations.startsWith(before), 'the earlier declarations are unchanged')
  const added = testingDeclarations.slice(before.length)
  assert.deepEqual([...added.matchAll(/^export (?:declare function|type) (\w+)/gm)].map(([, name]) => name).filter((name, i, all) => all.indexOf(name) === i), ['ScenarioState', 'PageName', 'RecordName', 'scenario'])
  assert.doesNotMatch(added, /\bany\b/, 'no `any` in the new declarations')

  const stage = testUrl('../test-dist/previous-m58-consumer/')
  rmSync(stage, { recursive: true, force: true })
  const consumer = new URL('ui/test/kit-consumer/', stage)
  const declarations = new URL('ui/test-dist/kit/v1/', stage)
  mkdirSync(consumer, { recursive: true })
  mkdirSync(declarations, { recursive: true })
  const files = readdirSync(testUrl('kit-consumer/')).filter((name) => name.endsWith('.js') && !name.includes('typed'))
  for (const name of files) copyFileSync(testUrl(`kit-consumer/${name}`), new URL(name, consumer))
  for (const name of ['abi.d.ts', 'kit.d.ts', 'testing.d.ts']) copyFileSync(testUrl(`fixtures/kit/v1-previous-m58/${name}`), new URL(name, declarations))
  const config = JSON.parse(readFileSync(testUrl('kit-consumer/jsconfig.json'), 'utf8'))
  config.compilerOptions.paths = { '/vendor/backroom/kit/v1/kit.js': ['../../test-dist/kit/v1/kit.d.ts'] }
  delete config.include
  config.files = files
  writeFileSync(new URL('jsconfig.json', consumer), JSON.stringify(config))
  const tscPath = testUrl('../node_modules/typescript/bin/tsc').pathname
  const tsc = spawnSync(process.execPath, [tscPath, '-p', new URL('jsconfig.json', consumer).pathname], { encoding: 'utf8' })
  assert.equal(tsc.status, 0, tsc.stdout + tsc.stderr)
  rmSync(stage, { recursive: true, force: true })

  const own = spawnSync(process.execPath, [tscPath, '-p', testUrl('kit-consumer/jsconfig.json').pathname], { encoding: 'utf8' })
  assert.equal(own.status, 0, own.stdout + own.stderr)
  assert.match(readFileSync(testUrl('kit-consumer/expect-errors-typed.js'), 'utf8'), /scenario\(page, 'restricted', \['numbr'\]\)/)
  assert.match(readFileSync(testUrl('kit-consumer/jsconfig.json'), 'utf8'), /"skipLibCheck": false/, 'the generated types are checked too')
})
