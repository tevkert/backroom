// SPA tests: how soon a page asks for what it shows (search, the manifest, a list's side reads, the board).
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { auditPage, incidental, isCount, mount, shellRead, sleep, test } from './harness.mjs'
import { AWAITING, chartData, field, fine, hover, isRows, listPage, listWidget, m10Manifest, m12Manifest, m17Board, m17PageApi, m17PageSchema, manifest, metricItem, metricSummary, dashboardItem, valueCard, widgetItem, widgetSlot, withDashboard } from './fixtures.mjs'

const searchSchema = () => manifest({ fields: [field('id', { type: 'integer' }, { writable: false, show_in_list: true }), field('title', { type: 'string' }, { searchable: true, show_in_list: true })] })
const searchApi = (method, path) => (shellRead(method, path) ? incidental(method, path) : isRows(path) ? listPage([{ id: 1, title: 'a' }]) : incidental(method, path))
const searches = (app, q) => app.calls.filter((call) => isRows(call.path) && new URLSearchParams(call.path.split('?')[1] ?? '').get('q') === q).length
const enter = (app, input, init = {}) => input.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true, ...init }))

// The host's own timer, taken before any test holds timers, so a poll keeps running while they're held.
const realSetTimeout = globalThis.setTimeout
const wait = (ms) => new Promise((resolve) => realSetTimeout(resolve, ms))
const until = async (check, ms = 3000) => {
  for (let waited = 0; !check() && waited < ms; waited += 10) await wait(10)
  return check()
}

// Holds back the page's timers until `release`: first only the typing pause's (150 ms), so typing
// still settles, then, after `widen`, every timer with a delay. A search seen while they're held
// came from the key itself, not from a timer, however slow the host is. Each timer is scheduled for
// real, so clearing it works as usual; one that comes due while held waits for `release`, one that
// comes due after it runs then, and one cleared before it runs never does.
const holdTimers = (typingPause = 150) => {
  const { setTimeout: realSet, clearTimeout: realClear } = globalThis
  let holds = (delay) => delay === typingPause
  let released = false
  const pending = new Map()
  const due = new Map()
  globalThis.setTimeout = (fn, delay, ...args) => {
    if (!(delay > 0) || !holds(delay)) return realSet(fn, delay, ...args)
    const run = () => {
      pending.delete(id)
      fn(...args)
    }
    const id = realSet(() => (released ? run() : due.set(id, run)), delay)
    pending.set(id, delay)
    return id
  }
  globalThis.clearTimeout = (id) => {
    pending.delete(id)
    due.delete(id)
    realClear(id)
  }
  return {
    widen() {
      holds = () => true
    },
    // The held timers of this length not yet cleared, whether or not they've come due.
    holding: (delay = typingPause) => [...pending.values()].filter((d) => d === delay).length,
    release() {
      if (released) return
      released = true
      globalThis.setTimeout = realSet
      globalThis.clearTimeout = realClear
      for (const run of due.values()) realSet(run, 0)
      due.clear()
    },
  }
}

test('Enter runs the typed search at once and only once; Enter again on the same search asks again', async () => {
  const app = await mount('/resources/articles', searchSchema(), searchApi)
  const search = app.$('input[aria-label="Search"]')
  const pause = holdTimers()
  try {
    await app.type(search, 'hello')
    assert.equal(searches(app, 'hello'), 0, 'typing alone sends nothing while the pause is held')
    assert.ok(pause.holding() >= 1, 'typing started the typing pause, and it is held')
    pause.widen()
    const sent = enter(app, search)
    assert.equal(sent, false, 'the key press is consumed, so a surrounding form never submits')
    assert.ok(await until(() => searches(app, 'hello') === 1), 'the search went out without waiting for a timer')
    assert.equal(pause.holding(), 0, 'Enter dropped the pending typing pause')
    pause.release()
    await wait(300)
    assert.equal(searches(app, 'hello'), 1, 'the timers held meanwhile sent nothing more')
    const again = holdTimers()
    again.widen()
    try {
      enter(app, search)
      assert.ok(await until(() => searches(app, 'hello') === 2), 'Enter on the shown search reads it again without waiting for a timer')
    } finally {
      again.release()
    }
    await wait(300)
    assert.equal(searches(app, 'hello'), 2, 'and only once, timers held meanwhile included')
  } finally {
    pause.release()
  }
})

test('Enter while an input method is composing leaves the search to the typing pause', async () => {
  const app = await mount('/resources/articles', searchSchema(), searchApi)
  const search = app.$('input[aria-label="Search"]')
  await app.type(search, 'kan')
  assert.equal(enter(app, search, { isComposing: true }), true, 'the composing Enter is left alone')
  await sleep(10)
  assert.equal(searches(app, 'kan'), 0, 'no search while composing')
  await sleep(300)
  assert.equal(searches(app, 'kan'), 1, 'the pause sends it once')
})

test('typing searches after a short pause', async () => {
  const app = await mount('/resources/articles', searchSchema(), searchApi)
  const search = app.$('input[aria-label="Search"]')
  await app.type(search, 'quick')
  assert.equal(searches(app, 'quick'), 0, 'not on the key itself')
  await sleep(190)
  assert.equal(searches(app, 'quick'), 1, 'within a fifth of a second of the last key')
})

test('a newer search aborts the older one still on its way', async () => {
  const app = await mount('/resources/articles', searchSchema(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.includes('q=old')) return { ...listPage([{ id: 1, title: 'old' }]), delay: 600 }
    return isRows(path) ? listPage([{ id: 2, title: 'new' }]) : incidental(method, path)
  })
  const search = app.$('input[aria-label="Search"]')
  await app.type(search, 'old')
  enter(app, search)
  await sleep(50)
  await app.type(search, 'new')
  enter(app, search)
  await sleep(50)
  const old = app.signals.find((entry) => isRows(entry.path) && entry.path.includes('q=old'))
  assert.ok(old?.signal, 'the search was abortable')
  assert.equal(old.signal.aborted, true, 'and the newer search aborted it')
})

// The shell's own snippet, run in the window before the bundle as the shell runs it.
const SNIPPET = readFileSync(new URL('../../../crates/backroom/src/http/shell/schema-prefetch.js', import.meta.url), 'utf8')
// Run with the window's globals in place (the harness's `shell` hook), as the shell's inline script runs.
const runSnippet = () => new Function(SNIPPET)()
const schemaCalls = (app) => app.calls.filter((call) => call.method === 'GET' && call.path === '/schema')
const stored = (sample, etag, identity = null) => JSON.stringify({ etag, identity, manifest: sample })

test('a stored manifest the shell vouches for loads with no request; a stale, foreign or later one asks', async () => {
  const sample = m10Manifest()
  // The shell's `schema_etag` matches the stored copy for this identity: the snippet fetches
  // nothing, and the app uses the copy without a request.
  let handle
  const warm = await mount('/', sample, incidental, {
    bootstrap: { schema_etag: '"v1"' },
    before: (win) => win.sessionStorage.setItem('backroom:main:schema', stored(sample, '"v1"')),
    shell: (win) => {
      runSnippet()
      handle = win.__backroomSchemaPrefetch
    },
  })
  assert.equal(handle?.warm, true, 'the snippet saw a warm copy')
  assert.equal(handle.promise, null, 'and fetched nothing')
  assert.equal(schemaCalls(warm).length, 0, `no /schema request: ${JSON.stringify(warm.calls.map((call) => call.path))}`)
  assert.equal(warm.dom.window.__backroomSchemaPrefetch, undefined, 'the snippet\'s handle was taken')
  assert.match(warm.$('nav').textContent, /Articles/)
  // A revocation's revalidation never trusts the shell's tag again: it asks the server.
  warm.dom.window.__backroomCache.revoke('item:x')
  await sleep(100)
  assert.equal(schemaCalls(warm).length, 1, 'a later revalidation asks')

  // The shell's manifest has moved on: the stored copy is revalidated with its tag.
  const stale = await mount('/', sample, incidental, {
    bootstrap: { schema_etag: '"v2"' },
    before: (win) => win.sessionStorage.setItem('backroom:main:schema', stored(sample, '"v1"')),
  })
  assert.equal(schemaCalls(stale).length, 1, 'another tag asks')
  assert.equal(stale.headers.find((entry) => entry.path === '/schema').headers['If-None-Match'], '"v1"')

  // A copy stored for someone else is never used, whatever its tag.
  const foreign = await mount('/', sample, incidental, {
    bootstrap: { schema_etag: '"v1"', identity: 'user:1' },
    before: (win) => win.sessionStorage.setItem('backroom:main:schema', stored(sample, '"v1"', 'user:2')),
  })
  assert.equal(schemaCalls(foreign).length, 1, 'another identity asks')

  // No tag from the shell (an older or second server): the usual revalidation.
  const untagged = await mount('/', sample, incidental, {
    before: (win) => win.sessionStorage.setItem('backroom:main:schema', stored(sample, '"v1"')),
  })
  assert.equal(schemaCalls(untagged).length, 1, 'no tag asks')
})

test('another tab changing the identity before the app starts makes the warm stored manifest ask', async () => {
  const sample = m10Manifest()
  let handle
  const app = await mount('/', sample, incidental, {
    bootstrap: { schema_etag: '"v1"', identity: 'user:1' },
    before: (win) => win.sessionStorage.setItem('backroom:main:schema', stored(sample, '"v1"', 'user:1')),
    shell: (win, { channels }) => {
      runSnippet()
      handle = win.__backroomSchemaPrefetch
      assert.equal(handle?.warm, true, 'warm for this identity')
      const channel = channels.find((candidate) => candidate.name === 'backroom')
      assert.ok(channel, 'the snippet listens for identity changes')
      channel.dispatchEvent(new win.MessageEvent('message', { data: { apiBase: '/admin/api/v2', identity: 'user:2' } }))
    },
  })
  assert.equal(handle.invalidated, true, 'the message invalidated the warm copy')
  assert.equal(schemaCalls(app).length, 1, 'the app asked instead of adopting it')
})

test('a malformed stored manifest is dropped and fetched anew, never crashing the start', async () => {
  const sample = m10Manifest()
  for (const [what, envelope] of [
    ['no manifest', { etag: '"v1"', identity: null }],
    ['a manifest without its actor', { etag: '"v1"', identity: null, manifest: { ...sample, actor: null } }],
    ['a manifest without resources', { etag: '"v1"', identity: null, manifest: { ...sample, resources: 'none' } }],
    ['a manifest with a null resource', { etag: '"v1"', identity: null, manifest: { ...sample, resources: [null] } }],
    ['not an envelope', ['"v1"']],
  ]) {
    const app = await mount('/', sample, incidental, {
      bootstrap: { schema_etag: '"v1"' },
      before: (win) => win.sessionStorage.setItem('backroom:main:schema', JSON.stringify(envelope)),
    })
    assert.match(app.$('nav')?.textContent ?? '', /Articles/, `${what}: the app started`)
    assert.ok(app.$('[data-crashed]') === null, `${what}: no crash`)
    assert.equal(schemaCalls(app).length, 1, `${what}: fetched`)
    assert.equal(app.headers.find((entry) => entry.path === '/schema').headers['If-None-Match'], undefined, `${what}: without the dropped copy's tag`)
  }
})

// A compressing proxy (Nginx's `gzip on`) hands the browser the manifest's tag weakened, `W/"…"`, while the
// shell names it strong. Both forms of one valid quoted tag are the same manifest; nothing else is.
const KEY = 'backroom:main:schema'
const nav = (app) => app.$('nav')?.textContent ?? ''
// A warm start fetches nothing, so the harness has no manifest reply to settle on: poll for the nav instead.
const warmMount = async (sample, { bootstrap, storage, shell }) => {
  const app = await mount('/', sample, incidental, { bootstrap, settle: 0, before: (win) => win.sessionStorage.setItem(KEY, storage), shell })
  assert.ok(await until(() => /Articles/.test(nav(app))), `the app started: ${JSON.stringify(app.calls.map((call) => call.path))}`)
  return app
}

test('behind a compressing proxy an unchanged tab asks for no manifest on either reload', async () => {
  const sample = m10Manifest()
  const cold = await mount('/', () => ({ __reply: { body: sample, headers: { etag: 'W/"v1"' } } }), incidental, {
    bootstrap: { schema_etag: '"v1"' },
    shell: () => runSnippet(),
  })
  assert.equal(schemaCalls(cold).length, 1, 'the cold start asks once')
  const kept = cold.dom.window.sessionStorage.getItem(KEY)
  assert.equal(JSON.parse(kept).etag, 'W/"v1"', 'the reply\'s own tag is stored as it came')
  for (const reload of [1, 2]) {
    let handle
    const app = await warmMount(sample, {
      bootstrap: { schema_etag: '"v1"' },
      storage: kept,
      shell: (win) => {
        runSnippet()
        handle = win.__backroomSchemaPrefetch
      },
    })
    assert.equal(handle?.warm, true, `reload ${reload}: the snippet saw the weak copy as the shell's`)
    assert.equal(handle.promise, null, `reload ${reload}: and fetched nothing`)
    assert.equal(schemaCalls(app).length, 0, `reload ${reload}: no /schema request`)
    assert.equal(app.dom.window.sessionStorage.getItem(KEY), kept, `reload ${reload}: the stored copy is untouched`)
  }
})

test('the weak and strong forms of one valid tag skip the manifest; another, malformed or missing tag never does', async () => {
  const sample = m10Manifest()
  const cases = [
    // [stored tag, the shell's tag, a hit]
    ['W/"v1"', '"v1"', true],
    ['"v1"', 'W/"v1"', true],
    ['W/"v1"', 'W/"v1"', true],
    ['"v1"', '"v1"', true],
    ['W/"v1"', '"v2"', false],
    ['"v1"', 'W/"v2"', false],
    ['W/"v1"', 'W/"v1x"', false],
    ['"v1"', 'v1', false],
    ['"v1"', 'W/v1', false],
    ['"v1"', '"v1', false],
    ['"v1"', 'w/"v1"', false],
    ['"v1"', ' "v1"', false],
    ['"v1"', '*', false],
    ['"v1"', '', false],
    ['v1', 'v1', false],
    ['W/v1', 'W/v1', false],
    ['"v1', '"v1', false],
    ['w/"v1"', 'w/"v1"', false],
    ['W/ "v1"', 'W/ "v1"', false],
    ['"v"1"', '"v"1"', false],
    ['"v1"x', '"v1"x', false],
    ['*', '*', false],
    ['', '', false],
  ]
  for (const [tag, shellTag, hit] of cases) {
    const what = `stored ${JSON.stringify(tag)}, shell ${JSON.stringify(shellTag)}`
    let handle
    const options = {
      bootstrap: { schema_etag: shellTag },
      storage: stored(sample, tag),
      shell: (win) => {
        runSnippet()
        handle = win.__backroomSchemaPrefetch
      },
    }
    const app = hit ? await warmMount(sample, options) : await mount('/', sample, incidental, { bootstrap: options.bootstrap, before: (win) => win.sessionStorage.setItem(KEY, options.storage), shell: options.shell })
    assert.equal(handle?.warm, hit, `${what}: the snippet's verdict`)
    assert.equal(schemaCalls(app).length, hit ? 0 : 1, `${what}: /schema requests`)
    assert.match(nav(app), /Articles/, `${what}: the app started`)
    if (hit) continue
    const valid = /^(W\/)?"[^"]*"$/.test(tag)
    // A valid stored tag revalidates as it was stored; a malformed one is dropped with its copy.
    const sent = app.headers.filter((entry) => entry.path === '/schema').map((entry) => entry.headers['If-None-Match'])
    assert.deepEqual(sent, [valid ? tag : undefined], `${what}: the conditional request`)
  }
})

test('a weak stored tag the server confirms (304) is adopted from the snippet\'s request, tag as stored', async () => {
  const sample = m10Manifest()
  const app = await mount('/', (headers) => (headers['If-None-Match'] === 'W/"v1"' ? { __reply: { status: 304, body: null, headers: { etag: '"v1"' } } } : sample), incidental, {
    before: (win) => win.sessionStorage.setItem(KEY, stored(sample, 'W/"v1"')),
    shell: () => runSnippet(),
  })
  assert.equal(schemaCalls(app).length, 1, 'only the snippet asked')
  assert.equal(app.headers.find((entry) => entry.path === '/schema').headers['If-None-Match'], 'W/"v1"', 'with the tag as it was stored')
  assert.match(nav(app), /Articles/)
  assert.equal(JSON.parse(app.dom.window.sessionStorage.getItem(KEY)).etag, 'W/"v1"', 'the stored copy keeps its tag')
})

test('a 304 reuses the stored manifest only when it names the stored tag; any other answer reads it once, unconditionally', async () => {
  const sample = m10Manifest()
  const fresh = { ...sample, resources: sample.resources.map((resource, i) => (i === 0 ? { ...resource, plural_label: 'Fresh articles' } : resource)) }
  const cases = [
    // [the 304's ETag, reused]
    ['"v1"', true],
    ['W/"v1"', true],
    ['"v2"', false],
    ['W/"v2"', false],
    [null, false],
    ['v1', false],
    ['W/v1', false],
    ['"v1"x', false],
  ]
  for (const prefetch of [false, true]) {
    for (const [validator, reused] of cases) {
      const what = `${prefetch ? 'through the snippet' : 'without it'}, a 304 with ${JSON.stringify(validator)}`
      const app = await mount(
        '/',
        (headers) => {
          if (headers['If-None-Match'] !== undefined) return { __reply: { status: 304, body: null, headers: validator === null ? {} : { etag: validator } } }
          return { __reply: { body: fresh, headers: { etag: '"v2"' } } }
        },
        incidental,
        {
          before: (win) => win.sessionStorage.setItem(KEY, stored(sample, 'W/"v1"')),
          shell: prefetch ? () => runSnippet() : undefined,
        },
      )
      const sent = app.headers.filter((entry) => entry.path === '/schema').map((entry) => entry.headers['If-None-Match'])
      assert.deepEqual(sent, reused ? ['W/"v1"'] : ['W/"v1"', undefined], `${what}: the requests`)
      assert.equal(JSON.parse(app.dom.window.sessionStorage.getItem(KEY)).etag, reused ? 'W/"v1"' : '"v2"', `${what}: the stored tag`)
      assert.match(nav(app), reused ? /Articles/ : /Fresh articles/, `${what}: the manifest shown`)
    }
  }
})

test('an unconditional read answered 304 as well fails the start once, without asking again', async () => {
  const sample = m10Manifest()
  for (const prefetch of [false, true]) {
    const app = await mount('/', () => ({ __reply: { status: 304, body: null, headers: { etag: '"v2"' } } }), incidental, {
      before: (win) => win.sessionStorage.setItem(KEY, stored(sample, '"v1"')),
      shell: prefetch ? () => runSnippet() : undefined,
    })
    const sent = app.headers.filter((entry) => entry.path === '/schema').map((entry) => entry.headers['If-None-Match'])
    assert.deepEqual(sent, ['"v1"', undefined], `${prefetch ? 'through the snippet' : 'without it'}: one conditional read, one unconditional, no more`)
    assert.ok(app.$('nav') === null, 'the stale copy is never shown')
  }
})

test('a reply whose ETag is malformed starts the app, stores nothing, and the reload reads unconditionally', async () => {
  const sample = m10Manifest()
  for (const tag of ['v1', 'W/v1', '"v1"x', '"v1']) {
    const cold = await mount('/', () => ({ __reply: { body: sample, headers: { etag: tag } } }), incidental, {
      bootstrap: { schema_etag: '"v1"' },
      shell: () => runSnippet(),
    })
    assert.match(nav(cold), /Articles/, `${tag}: the app started`)
    const kept = cold.dom.window.sessionStorage.getItem(KEY)
    assert.equal(kept, null, `${tag}: nothing stored`)
    const reload = await mount('/', () => ({ __reply: { body: sample, headers: { etag: tag } } }), incidental, {
      bootstrap: { schema_etag: '"v1"' },
      shell: () => runSnippet(),
    })
    const sent = reload.headers.filter((entry) => entry.path === '/schema').map((entry) => entry.headers['If-None-Match'])
    assert.deepEqual(sent, [undefined], `${tag}: the reload reads unconditionally`)
    assert.match(nav(reload), /Articles/, `${tag}: and starts`)
  }
})

test('a 200 without a valid ETag replaces an older stored manifest: the reload reads unconditionally', async () => {
  const sample = m10Manifest()
  const fresh = { ...sample, resources: sample.resources.map((resource, i) => (i === 0 ? { ...resource, plural_label: 'Fresh articles' } : resource)) }
  for (const tag of [null, 'v2', 'W/v2', '"v2"x']) {
    const reply = () => ({ __reply: { body: fresh, headers: tag === null ? {} : { etag: tag } } })
    const first = await mount('/', reply, incidental, {
      bootstrap: { schema_etag: '"v2"' },
      before: (win) => win.sessionStorage.setItem(KEY, stored(sample, 'W/"v1"')),
      shell: () => runSnippet(),
    })
    assert.match(nav(first), /Fresh articles/, `${tag}: the new manifest is shown`)
    const carried = first.dom.window.sessionStorage.getItem(KEY)
    assert.equal(carried, null, `${tag}: the older copy is gone`)
    const reload = await mount('/', reply, incidental, {
      bootstrap: { schema_etag: '"v2"' },
      before: (win) => {
        if (carried !== null) win.sessionStorage.setItem(KEY, carried)
      },
      shell: () => runSnippet(),
    })
    const sent = reload.headers.filter((entry) => entry.path === '/schema').map((entry) => entry.headers['If-None-Match'])
    assert.deepEqual(sent, [undefined], `${tag}: the reload sends no tag`)
    assert.match(nav(reload), /Fresh articles/, `${tag}: and starts`)
  }
})

test('every manifest read, the snippet\'s included, goes past the browser\'s HTTP cache', async () => {
  const sample = m10Manifest()
  const app = await mount('/', (headers) => (headers['If-None-Match'] !== undefined ? { __reply: { status: 304, body: null, headers: { etag: '"v9"' } } } : { __reply: { body: sample, headers: { etag: '"v2"' } } }), incidental, {
    before: (win) => win.sessionStorage.setItem(KEY, stored(sample, '"v1"')),
    shell: () => runSnippet(),
  })
  const modes = app.signals.filter((entry) => entry.path === '/schema').map((entry) => entry.cache)
  assert.deepEqual(modes, ['no-store', 'no-store'], 'the snippet\'s conditional read and the unconditional one')
  const plain = await mount('/', sample, incidental, { before: (win) => win.sessionStorage.setItem(KEY, stored(sample, '"v1"')) })
  assert.deepEqual(plain.signals.filter((entry) => entry.path === '/schema').map((entry) => entry.cache), ['no-store'], 'the app\'s own read')
})

test('a weak stored tag never serves another identity, an expired view or a copy another tab invalidated', async () => {
  const sample = m10Manifest()
  const foreign = await mount('/', sample, incidental, {
    bootstrap: { schema_etag: '"v1"', identity: 'user:1' },
    before: (win) => win.sessionStorage.setItem(KEY, stored(sample, 'W/"v1"', 'user:2')),
    shell: () => runSnippet(),
  })
  assert.equal(schemaCalls(foreign).length, 1, 'another identity asks')

  const expired = { ...sample, actor: { ...sample.actor, impersonation: { read_only: true, expires_at: '2020-01-01T00:00:00Z' } } }
  const ended = await mount('/', sample, incidental, {
    bootstrap: { schema_etag: '"v1"' },
    before: (win) => win.sessionStorage.setItem(KEY, stored(expired, 'W/"v1"')),
    shell: () => runSnippet(),
  })
  assert.equal(schemaCalls(ended).length, 1, 'a view whose time ran out asks')

  let handle
  const invalidated = await mount('/', sample, incidental, {
    bootstrap: { schema_etag: '"v1"', identity: 'user:1' },
    before: (win) => win.sessionStorage.setItem(KEY, stored(sample, 'W/"v1"', 'user:1')),
    shell: (win, { channels }) => {
      runSnippet()
      handle = win.__backroomSchemaPrefetch
      assert.equal(handle?.warm, true, 'warm for this identity')
      const channel = channels.find((candidate) => candidate.name === 'backroom')
      channel.dispatchEvent(new win.MessageEvent('message', { data: { apiBase: '/admin/api/v2', identity: 'user:2' } }))
    },
  })
  assert.equal(handle.invalidated, true)
  assert.equal(schemaCalls(invalidated).length, 1, 'another tab\'s identity change asks')
})

test('a proxy that strips the manifest\'s tag leaves every start a full fetch that works', async () => {
  const sample = m10Manifest()
  const cold = await mount('/', () => ({ __reply: { body: sample } }), incidental, {
    bootstrap: { schema_etag: '"v1"' },
    shell: () => runSnippet(),
  })
  assert.equal(schemaCalls(cold).length, 1)
  assert.match(nav(cold), /Articles/, 'the app started')
  assert.equal(cold.dom.window.sessionStorage.getItem(KEY), null, 'nothing untagged is stored')
  const reload = await mount('/', () => ({ __reply: { body: sample } }), incidental, {
    bootstrap: { schema_etag: '"v1"' },
    shell: () => runSnippet(),
  })
  assert.equal(schemaCalls(reload).length, 1, 'the reload fetches the manifest')
  assert.equal(reload.headers.find((entry) => entry.path === '/schema').headers['If-None-Match'], undefined, 'unconditionally')
  assert.match(nav(reload), /Articles/, 'and starts')
})

test('a 401 on /schema clears the stored manifest, signs out on revalidation, and a late /schema never restores it', async () => {
  const sample = m12Manifest()
  // 1. Initial /schema 401 drops the stored copy.
  const initialDenied = await mount(
    '/',
    () => ({ __reply: { status: 401, body: { error: { code: 'unauthenticated', message: 'Signed out.' } } } }),
    incidental,
    {
      before: (win) => win.sessionStorage.setItem('backroom:main:schema', stored(sample, '"v1"')),
    },
  )
  assert.match(initialDenied.$('main').textContent, /Your session has ended|Signed out/, 'shows sign-in on initial /schema 401')
  assert.equal(initialDenied.dom.window.sessionStorage.getItem('backroom:main:schema'), null, 'initial /schema 401 clears stored manifest')

  // 2. Revalidation /schema 401 signs out the running app and drops stored manifest.
  let schemaCount = 0
  const revalDenied = await mount(
    '/',
    () => {
      schemaCount += 1
      if (schemaCount === 1) return { __reply: { body: sample, headers: { etag: '"v1"' } } }
      return { __reply: { status: 401, body: { error: { code: 'unauthenticated', message: 'Signed out.' } } } }
    },
    incidental,
  )
  assert.ok(revalDenied.dom.window.sessionStorage.getItem('backroom:main:schema'), 'stored after boot')
  revalDenied.dom.window.__backroomCache.revoke('item:x')
  await sleep(100)
  assert.match(revalDenied.$('main').textContent, /Your session has ended/, 'revalidation /schema 401 ends on sign-in screen')
  assert.ok(revalDenied.$('nav') === null, 'nav hidden after revalidation 401')
  assert.equal(revalDenied.dom.window.sessionStorage.getItem('backroom:main:schema'), null, 'revalidation /schema 401 clears stored manifest')

  // 3. A slow /schema revalidation that lands 200 after another request's 401 never restores storage.
  let countCalls = 0
  let lateSchemaCount = 0
  const lateReval = await mount(
    '/resources/articles',
    () => {
      lateSchemaCount += 1
      if (lateSchemaCount === 1) return { __reply: { body: sample, headers: { etag: '"v1"' } } }
      return { __reply: { body: sample, headers: { etag: '"v2"' }, delay: 250 } }
    },
    (method, path) => {
      if (isCount(path.split('?')[0])) {
        countCalls += 1
        if (countCalls >= 2) return { status: 401, body: { error: { code: 'unauthenticated', message: 'Signed out.' } } }
      }
      return incidental(method, path)
    },
  )
  assert.ok(lateReval.dom.window.sessionStorage.getItem('backroom:main:schema'), 'stored after boot')
  lateReval.dom.window.__backroomCache.revoke('item:x')
  await sleep(40)
  // Trigger a 401 on another request while /schema revalidation is still in flight.
  lateReval.dom.window.__backroomCache.afterWrite('articles')
  await sleep(50)
  assert.match(lateReval.$('main').textContent, /Your session has ended/, 'signed out by count 401')
  assert.equal(lateReval.dom.window.sessionStorage.getItem('backroom:main:schema'), null, 'cleared by count 401')
  await sleep(300)
  assert.equal(lateReval.dom.window.sessionStorage.getItem('backroom:main:schema'), null, 'late /schema 200 never restores storage')
  assert.ok(lateReval.$('nav') === null, 'stays signed out')
})

test('a 401 to the first screen\'s read before the app mounts ends on the sign-in screen', async () => {
  const sample = m12Manifest()
  const app = await mount('/resources/articles', sample, (method, path) => {
    if (isRows(path) || isCount(path.split('?')[0])) return { status: 401, body: { error: { code: 'unauthenticated', message: 'Signed out.' } } }
    return incidental(method, path)
  }, {
    bootstrap: { schema_etag: '"v1"' },
    before: (win) => win.sessionStorage.setItem('backroom:main:schema', stored(sample, '"v1"')),
  })
  assert.match(app.$('main').textContent, /Your session has ended/, 'the sign-in screen')
  assert.ok(app.$('nav') === null, 'no navigation')
  assert.equal(app.dom.window.sessionStorage.getItem('backroom:main:schema'), null, 'the stored manifest is gone')
  const after = app.calls.filter((call) => !isRows(call.path) && !isCount(call.path.split('?')[0]))
  assert.deepEqual(after.map((call) => call.path), [], 'nothing else was asked')
})

test('a write while a navigation waits for its rows makes the page read its count, view counts and metrics again', async () => {
  const schema = m12Manifest()
  schema.resources[0].views = [{ name: 'recent', label: 'Recent', help: null, badge: null, count: true }]
  schema.resources[0].metrics = [metricSummary()]
  let written = false
  const app = await mount('/', schema, (method, path) => {
    const route = path.split('?')[0]
    if (isCount(route)) return { body: { total: written ? 9 : 7, exact: true } }
    if (route === '/resources/articles/views') return { body: { data: [{ name: 'recent', count: written ? 2 : 1, exact: true }] } }
    if (route === '/metrics/articles') return { body: { data: [metricItem({ value: written ? 30 : 3 })] } }
    if (isRows(path)) return { ...listPage([{ id: 1, title: 'Hello', status: 'draft' }]), delay: 400 }
    return incidental(method, path)
  })
  const asked = (test) => app.calls.filter((call) => test(call.path.split('?')[0])).length
  app.$$('nav a').find((anchor) => anchor.textContent.trim().startsWith('Articles')).click()
  // Within the navigation's hold (the page isn't mounted yet), the side reads have answered.
  await sleep(15)
  assert.equal(asked(isCount), 1, 'the count left with the rows')
  assert.equal(asked((route) => route === '/metrics/articles'), 1, 'and the metrics')
  assert.ok(app.dom.window.__backroomPeek(['count', 'articles', '']), 'and the count is stored')
  // A write lands before the page mounts: what the preload read is stale.
  written = true
  app.dom.window.__backroomCache.afterWrite('articles')
  await sleep(700)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles')
  assert.equal(asked(isCount), 2, 'the count is read again')
  assert.equal(asked((route) => route === '/resources/articles/views'), 2, 'and the view counts')
  assert.equal(asked((route) => route === '/metrics/articles'), 2, 'and the metrics')
  assert.equal(app.$('[data-count-badge]').textContent, '9')
})

test('a search the first screen started is aborted when a newer one replaces it before its reply', async () => {
  const app = await mount('/resources/articles?q=old', searchSchema(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.includes('q=old')) return { ...listPage([{ id: 1, title: 'stale' }]), delay: 600 }
    return isRows(path) ? listPage([{ id: 2, title: 'new' }]) : incidental(method, path)
  })
  const search = app.$('input[aria-label="Search"]')
  await app.type(search, 'new')
  enter(app, search)
  await sleep(50)
  const old = app.signals.find((entry) => isRows(entry.path) && entry.path.includes('q=old'))
  assert.ok(old?.signal, 'the first screen\'s search was abortable')
  assert.equal(old.signal.aborted, true, 'and the newer search aborted it')
  await sleep(700)
  assert.ok(!app.dom.window.__backroomCache.dump().includes('stale'), 'its late reply was never stored')
})

test('an aborted search whose reply arrives anyway is never stored', async () => {
  const app = await mount('/resources/articles', searchSchema(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.includes('q=old')) return { ...listPage([{ id: 1, title: 'stale' }]), delay: 300 }
    return isRows(path) ? listPage([{ id: 2, title: 'new' }]) : incidental(method, path)
  })
  const search = app.$('input[aria-label="Search"]')
  await app.type(search, 'old')
  enter(app, search)
  await sleep(50)
  await app.type(search, 'new')
  enter(app, search)
  // The scripted server ignores the abort: the old reply still arrives.
  await sleep(400)
  assert.ok(app.signals.find((entry) => entry.path.includes('q=old'))?.signal?.aborted, 'aborted')
  assert.ok(!app.dom.window.__backroomCache.dump().includes('stale'), 'its reply was dropped')
  assert.match(app.$('tbody').textContent, /new/)
})

test('a hover over a page link reads its items but loads no chart code; the click does', async () => {
  // A board with a chart on it: a navigation to it loads the chart code beside its data.
  const board = m17Board()
  board.items = [...board.items, widgetSlot('trend', 'chart')]
  const pageApi = m17PageApi()
  const app = await mount('/', m17PageSchema([board]), (method, path, body) => (path === '/pages/ops/items/trend' ? { body: { data: widgetItem('trend', chartData()) } } : pageApi(method, path, body)), { before: fine })
  const warmups = () => app.dom.window.__backroomSplit.chartWarmups()
  const before = warmups()
  const link = app.$$('nav a').find((anchor) => anchor.textContent === 'Operations')
  await hover(app, link)
  assert.ok(app.calls.some((call) => call.path === '/pages/ops/items/health'), 'the hover read the board')
  assert.equal(warmups(), before, 'but asked for no chart code')
  link.click()
  await sleep(100)
  assert.equal(warmups(), before + 1, 'the navigation did')
})

test('a navigation to a page whose board shows only figures loads no chart code', async () => {
  const app = await mount('/', m17PageSchema([m17Board()]), m17PageApi(), { before: fine })
  const warmups = () => app.dom.window.__backroomSplit.chartWarmups()
  const before = warmups()
  app.$$('nav a').find((anchor) => anchor.textContent === 'Operations').click()
  await sleep(100)
  assert.ok(app.calls.some((call) => call.path === '/pages/ops/items/health'), 'the board was read')
  assert.equal(warmups(), before, 'and no chart code asked for')
})

// A split part's component swaps in for its fallback the moment the part arrives: no Suspense
// boundary holds the empty box up for its few hundred milliseconds of reveal throttling.
const splitBox = (win) => {
  const element = win.document.createElement('div')
  win.document.body.append(element)
  return element
}

/** A load the test settles by hand: each call adds one to `loads`. */
function deferredLoads() {
  const loads = []
  const load = () => new Promise((resolve, reject) => loads.push({ resolve, reject }))
  return { load, loads }
}

test('a split part that arrives just after its screen mounted draws at once, not after a reveal delay', async () => {
  const app = await mount('/', m10Manifest(), incidental)
  const win = app.dom.window
  const { splitComponent, render } = win.__backroomSplit
  const { load, loads } = deferredLoads()
  const split = splitComponent(load, () => 'waiting')
  const element = splitBox(win)
  render(element, split.Component)
  await sleep(20)
  assert.equal(element.textContent, 'waiting', 'the fallback while the part loads')
  assert.equal(loads.length, 1, 'one load')
  const arrived = Date.now()
  loads[0].resolve(() => 'drawn')
  for (let waited = 0; element.textContent !== 'drawn' && waited < 1000; waited += 5) await sleep(5)
  const took = Date.now() - arrived
  assert.equal(element.textContent, 'drawn')
  assert.ok(took < 150, `drawn ${took} ms after the part arrived`)
  // Every later instance draws the loaded part from its first render.
  const later = splitBox(win)
  render(later, split.Component)
  await sleep(0)
  assert.equal(later.textContent, 'drawn')
  assert.ok(split.loaded())
})

test('a split screen unmounted before its part arrives takes the late part quietly', async () => {
  const app = await mount('/', m10Manifest(), incidental)
  const win = app.dom.window
  const { splitComponent, render } = win.__backroomSplit
  const { load, loads } = deferredLoads()
  const split = splitComponent(load, () => 'waiting')
  const errors = []
  const original = win.console.error
  win.console.error = (...args) => errors.push(args.map(String).join(' '))
  const failed = []
  const seen = (error) => failed.push(error)
  process.on('uncaughtException', seen)
  try {
    const element = splitBox(win)
    const unmount = render(element, split.Component)
    await sleep(20)
    unmount()
    loads[0].resolve(() => 'drawn')
    await sleep(50)
    assert.equal(element.textContent, '', 'nothing drawn into the unmounted root')
  } finally {
    process.off('uncaughtException', seen)
    win.console.error = original
  }
  assert.deepEqual(failed, [])
  assert.deepEqual(errors, [])
  assert.ok(split.loaded(), 'the part is kept for the next screen')
})

test('a split part that fails shows the error at once, and the screen mounted again loads it', async () => {
  const app = await mount('/', m10Manifest(), incidental)
  const win = app.dom.window
  // A reload a moment ago: this failure is shown, not reloaded for.
  win.sessionStorage.setItem('backroom:main:chunk-reload', String(Date.now()))
  const { splitComponent, render } = win.__backroomSplit
  const { load, loads } = deferredLoads()
  const split = splitComponent(load, () => 'waiting')
  const first = splitBox(win)
  const unmount = render(first, split.Component)
  await sleep(20)
  const failedAt = Date.now()
  loads[0].reject(new Error('offline'))
  for (let waited = 0; !first.querySelector('[data-crashed]') && waited < 1000; waited += 5) await sleep(5)
  assert.ok(first.querySelector('[data-crashed]'), `the error boundary shows it (${first.innerHTML})`)
  assert.ok(Date.now() - failedAt < 150, 'at once')
  unmount()
  const second = splitBox(win)
  render(second, split.Component)
  await sleep(20)
  assert.equal(loads.length, 2, 'mounted again, it loads the part anew')
  assert.equal(second.textContent, 'waiting')
  loads[1].resolve(() => 'drawn')
  await sleep(30)
  assert.equal(second.textContent, 'drawn', 'and draws it')
})

// The chart code (the bundle's largest part) loads ahead only for a screen that draws a chart as
// it opens: a list of plain figures never downloads it.
const chartReply = (name) => ({ ...metricItem({ name }), data: chartData() })

/** How many times a navigation to the list set up by `setUp` asked for the chart code ahead. */
async function listWarmups(setUp, api = () => null) {
  const schema = m12Manifest()
  setUp(schema.resources[0])
  const app = await mount('/', schema, (method, path) => {
    const route = path.split('?')[0]
    const scripted = api(route)
    if (scripted) return scripted
    if (route === '/metrics/articles') return { body: { data: (schema.resources[0].metrics ?? []).map((summary) => (summary.shape === 'chart' ? chartReply(summary.name) : metricItem({ name: summary.name, label: summary.label }))) } }
    if (isRows(path)) return listPage([{ id: 1, title: 'Hello', status: 'draft' }])
    return incidental(method, path)
  })
  const warmups = () => app.dom.window.__backroomSplit.chartWarmups()
  const before = warmups()
  app.$$('nav a').find((anchor) => anchor.textContent.trim().startsWith('Articles')).click()
  await sleep(300)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles')
  return warmups() - before
}

test('a list whose strip shows only figures loads no chart code; one that shows a chart does', async () => {
  const figures = await listWarmups((resource) => {
    resource.metrics = [metricSummary(), metricSummary({ name: 'published', label: 'Published' })]
  })
  assert.equal(figures, 0, 'figures only: no chart code')
  const charted = await listWarmups((resource) => {
    resource.metrics = [metricSummary(), metricSummary({ name: 'orders', label: 'Orders', kind: 'trend', shape: 'chart', span: 2, rows: 2 })]
  })
  assert.equal(charted, 1, 'a chart card: its code loads beside the data')
  const widget = await listWarmups(
    (resource) => {
      resource.list_widgets = [listWidget('sales', 'Sales', false, { shape: 'chart', span: 2, rows: 2 })]
    },
    (route) => (route === '/resources/articles/list-widgets/sales' ? { body: { data: widgetItem('sales', chartData()) } } : null),
  )
  assert.equal(widget, 1, 'a chart list widget: likewise')
})

test('a chart folded away below the strip\'s first row of figures loads no chart code ahead, until expanded', async () => {
  const schema = m12Manifest()
  schema.resources[0].metrics = [
    ...['a', 'b', 'c', 'd'].map((name) => metricSummary({ name, label: name })),
    metricSummary({ name: 'orders', label: 'Orders', kind: 'trend', shape: 'chart', span: 2, rows: 2 }),
  ]
  const app = await mount('/', schema, (method, path) => {
    const route = path.split('?')[0]
    if (route === '/metrics/articles') return { body: { data: schema.resources[0].metrics.map((summary) => (summary.shape === 'chart' ? chartReply(summary.name) : metricItem({ name: summary.name, label: summary.label }))) } }
    if (isRows(path)) return listPage([{ id: 1, title: 'Hello', status: 'draft' }])
    return incidental(method, path)
  })
  const warmups = () => app.dom.window.__backroomSplit.chartWarmups()
  const before = warmups()
  app.$$('nav a').find((anchor) => anchor.textContent.trim().startsWith('Articles')).click()
  await sleep(300)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles')
  assert.equal(warmups() - before, 0, 'folded chart loads no chart code on navigation')
  const more = app.$('[data-insights]')
  assert.ok(more !== null, 'the expand toggle is present')
  await app.click(more)
  assert.equal(warmups() - before, 1, 'expanding the folded strip warms the chart code')
})

test('custom list widget and custom page elements load no chart code ahead', async () => {
  const widget = await listWarmups(
    (resource) => {
      resource.list_widgets = [listWidget('sales', 'Sales', false, { shape: 'chart', span: 2, rows: 2, element: 'ext-sales' })]
    },
    (route) => (route === '/resources/articles/list-widgets/sales' ? { body: { data: widgetItem('sales', chartData()) } } : null),
  )
  assert.equal(widget, 0, 'a custom list widget element draws itself, not the built-in chart')

  const schema = m17PageSchema([{ ...m17Board(), items: [widgetSlot('trend', 'chart')] }], { element: 'ext-ops' })
  const app = await mount('/', schema, (method, path) => {
    if (path === '/pages/ops/items/trend') return { body: { data: widgetItem('trend', chartData()) } }
    return incidental(method, path)
  })
  const warmups = () => app.dom.window.__backroomSplit.chartWarmups()
  const before = warmups()
  app.$$('nav a').find((anchor) => anchor.textContent.trim().startsWith('Operations')).click()
  await sleep(300)
  assert.equal(app.dom.window.location.pathname, '/admin/pages/ops')
  assert.equal(warmups() - before, 0, 'a custom page element draws itself, not the built-in chart')
})

test('switching to a chart-bearing tab on a page warms the chart code, by click or history', async () => {
  const schema = m17PageSchema([], {
    tabs: [
      { id: 'summary', label: 'Summary', sections: [{ ...m17Board(), items: [widgetSlot('health', 'value')] }] },
      { id: 'charts', label: 'Charts', sections: [{ ...m17Board(), items: [widgetSlot('trend', 'chart')] }] },
    ],
  })
  const app = await mount('/pages/ops', schema, (method, path) => {
    if (path === '/pages/ops/items/health') return { body: { data: widgetItem('health', valueCard(3)) } }
    if (path === '/pages/ops/items/trend') return { body: { data: widgetItem('trend', chartData()) } }
    return incidental(method, path)
  })
  const warmups = () => app.dom.window.__backroomSplit.chartWarmups()
  const before = warmups()
  assert.equal(before, 0, 'initial figures-only tab does not warm charts')
  const chartsTab = app.$$('[role=tab]').find((tab) => tab.textContent.trim() === 'Charts')
  assert.ok(chartsTab !== undefined)
  await app.click(chartsTab)
  await sleep(80)
  assert.equal(warmups() - before, 1, 'clicking the chart tab warms the chart code')
  const summaryTab = app.$$('[role=tab]').find((tab) => tab.textContent.trim() === 'Summary')
  await app.click(summaryTab)
  await sleep(80)
  assert.equal(warmups() - before, 1, 'switching back to figures does not warm charts again')
  // History navigation back to the chart tab also warms it.
  app.dom.window.history.pushState({}, '', '/admin/pages/ops?tab=charts')
  app.dom.window.dispatchEvent(new app.dom.window.PopStateEvent('popstate'))
  await sleep(80)
  assert.equal(warmups() - before, 2, 'history navigation to the chart tab warms the chart code')
})

test('a phone dashboard with charts hidden below the fold loads no chart code until expanded', async () => {
  const items = [
    ...Array.from({ length: 19 }, (_, index) => widgetSlot(`v${index}`, 'value')),
    widgetSlot('trend', 'chart'),
  ]
  const schema = withDashboard(m12Manifest(), items)
  const app = await mount(
    '/resources/articles',
    schema,
    (method, path) => {
      if (path.startsWith('/widgets/trend')) return { body: { data: widgetItem('trend', chartData()) } }
      if (path.startsWith('/widgets/')) return { body: { data: widgetItem(path.split('/').pop(), valueCard(1)) } }
      if (isRows(path)) return listPage([{ id: 1, title: 'Hello', status: 'draft' }])
      return incidental(method, path)
    },
    {
      before: (window) => {
        window.matchMedia = (query) => ({ matches: query === '(max-width: 39.999rem)', addEventListener() {}, removeEventListener() {} })
      },
    },
  )
  const warmups = () => app.dom.window.__backroomSplit.chartWarmups()
  const before = warmups()
  app.$$('nav a').find((anchor) => anchor.textContent.trim() === 'Dashboard').click()
  await sleep(300)
  assert.equal(app.dom.window.location.pathname, '/admin/')
  assert.equal(warmups() - before, 0, 'hidden below-the-fold chart is not preloaded on phone')
  const button = app.$('[data-insights]')
  assert.ok(button !== null, 'Show more insights toggle is shown')
  await app.click(button)
  assert.equal(warmups() - before, 1, 'expanding the phone dashboard warms the chart code')
})

test('a dashboard of figures loads no chart code ahead; one with a chart does', async () => {
  const warmupsFor = async (items) => {
    const app = await mount('/resources/articles', withDashboard(m12Manifest(), items), (method, path) => {
      if (path.startsWith('/widgets/')) return { body: { data: path.includes('trend') ? widgetItem('trend', chartData()) : metricItem() } }
      if (isRows(path)) return listPage([{ id: 1, title: 'Hello', status: 'draft' }])
      return incidental(method, path)
    })
    const warmups = () => app.dom.window.__backroomSplit.chartWarmups()
    const before = warmups()
    app.$$('nav a').find((anchor) => anchor.textContent.trim() === 'Dashboard').click()
    await sleep(300)
    assert.equal(app.dom.window.location.pathname, '/admin/')
    return warmups() - before
  }
  assert.equal(await warmupsFor([dashboardItem()]), 0, 'figures only')
  assert.equal(await warmupsFor([dashboardItem(), widgetSlot('trend', 'chart')]), 1, 'a chart')
})

test('a split part that fails to load ahead of time is no unhandled rejection', async () => {
  const app = await mount('/', m10Manifest(), incidental)
  const win = app.dom.window
  // A reload a moment ago: this failure is shown, not reloaded for.
  win.sessionStorage.setItem('backroom:main:chunk-reload', String(Date.now()))
  const unhandled = []
  const seen = (reason) => unhandled.push(reason)
  process.on('unhandledRejection', seen)
  try {
    win.__backroomSplit.splitComponent(() => Promise.reject(new Error('offline')), () => null).warm()
    await sleep(50)
  } finally {
    process.off('unhandledRejection', seen)
  }
  assert.equal(unhandled.length, 0, String(unhandled[0]))
})

test('parts that fail together while the page reloads for a newer build all wait for the reload', async () => {
  const app = await mount('/', m10Manifest(), incidental)
  const win = app.dom.window
  win.sessionStorage.removeItem('backroom:main:chunk-reload')
  const reloads = win.__backroomReloads ?? 0
  const { part } = win.__backroomSplit
  const first = part(() => Promise.reject(new Error('gone')))
  const second = part(() => Promise.reject(new Error('gone too')))
  const outcome = (promise) => Promise.race([promise.then(() => 'loaded', () => 'failed'), sleep(100).then(() => 'waiting')])
  const [a, b] = await Promise.all([outcome(first()), outcome(second())])
  assert.equal(a, 'waiting', 'the first failure reloads')
  assert.equal(b, 'waiting', 'the second waits for that reload instead of failing')
  assert.equal(win.__backroomReloads, reloads + 1, 'one reload')
})

test('a screen whose part failed offline loads it when mounted again', async () => {
  const app = await mount('/', m10Manifest(), incidental)
  const win = app.dom.window
  win.sessionStorage.setItem('backroom:main:chunk-reload', String(Date.now()))
  const { splitComponent, render } = win.__backroomSplit
  let online = false
  const split = splitComponent(() => (online ? Promise.resolve(() => 'drawn') : Promise.reject(new Error('offline'))), () => null)
  const box = () => {
    const element = win.document.createElement('div')
    win.document.body.append(element)
    return element
  }
  const first = box()
  const unmount = render(first, split.Component)
  // React holds a suspended tree back a few hundred milliseconds before it shows what happened.
  await sleep(600)
  assert.ok(first.querySelector('[data-crashed]'), `offline: the error (${first.innerHTML})`)
  unmount()
  online = true
  const second = box()
  render(second, split.Component)
  await sleep(600)
  assert.equal(second.textContent, 'drawn', 'back online: the screen loads')
})

test('an identity change forgets a failed preload\'s navigation and a pending manifest revalidation', async () => {
  const app = await mount('/', m10Manifest(), (method, path) => (path === '/boom' ? { status: 500, body: { error: { code: 'server_error', message: 'No.' } } } : incidental(method, path)))
  const cache = app.dom.window.__backroomCache
  // A preload that failed, then read again successfully: its navigation goes with its error.
  await cache.load(['probe', 'x'], '/boom', { navigationId: 7 })
  assert.deepEqual(cache.errorNavigationKeys(), [['probe', 'x']])
  await cache.load(['probe', 'y'], '/boom', { navigationId: 8 })
  cache.setSession('another')
  assert.deepEqual(cache.errorNavigationKeys(), [], 'an identity change forgets them')
  // A revocation before the reloader is registered asks for a revalidation, but not under the next identity.
  cache.setManifestReloader(null)
  cache.revoke('item:x')
  cache.setSession('a third')
  let reloads = 0
  cache.setManifestReloader(() => reloads++)
  assert.equal(reloads, 0, 'the old identity\'s revocation asks nothing')
})

test('a successful read forgets the navigation of the preload that failed before it', async () => {
  let fail = true
  const app = await mount('/', m10Manifest(), (method, path) => (path === '/audit?probe=1' ? (fail ? { status: 500, body: { error: { code: 'server_error', message: 'No.' } } } : { body: auditPage([]) }) : incidental(method, path)))
  const cache = app.dom.window.__backroomCache
  await cache.load(['probe', 'z'], '/audit?probe=1', { navigationId: 7 })
  assert.deepEqual(cache.errorNavigationKeys(), [['probe', 'z']])
  fail = false
  await cache.load(['probe', 'z'], '/audit?probe=1')
  assert.deepEqual(cache.errorNavigationKeys(), [])
})

test('a list asks for its count beside its rows, shows the rows without waiting for it, and asks once', async () => {
  let rowsAskedAt = null
  let countAskedAt = null
  const app = await mount('/', m12Manifest(), (method, path) => {
    if (isCount(path.split('?')[0])) {
      countAskedAt ??= Date.now()
      return { body: { total: 3, exact: true }, delay: 1200 }
    }
    if (isRows(path)) {
      rowsAskedAt ??= Date.now()
      return { ...listPage([{ id: 1, title: 'Hello', status: 'draft' }]), delay: 150 }
    }
    return incidental(method, path)
  })
  app.$$('nav a').find((anchor) => anchor.textContent.trim().startsWith('Articles')).click()
  await sleep(60)
  assert.ok(rowsAskedAt !== null && countAskedAt !== null, 'both requests left before the rows came back')
  assert.ok(Math.abs(countAskedAt - rowsAskedAt) < 100, `the count left with the rows (${countAskedAt - rowsAskedAt} ms apart)`)
  await sleep(400)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles', 'the page opened on its rows')
  assert.match(app.$('tbody').textContent, /Hello/)
  assert.notEqual(app.$('[data-count-badge]').textContent, '3', 'while the count is still on its way')
  await sleep(1000)
  assert.equal(app.$('[data-count-badge]').textContent, '3')
  assert.equal(app.calls.filter((call) => isRows(call.path)).length, 1, 'the rows were asked once')
  assert.equal(app.calls.filter((call) => isCount(call.path.split('?')[0])).length, 1, 'the count was asked once')
})

test('the first screen\'s reads start before it renders, and the page adopts them', async () => {
  const app = await mount('/resources/articles', m12Manifest(), (method, path) => {
    if (isCount(path.split('?')[0])) return { body: { total: 1, exact: true } }
    if (isRows(path)) return listPage([{ id: 1, title: 'Hello', status: 'draft' }])
    return incidental(method, path)
  })
  assert.match(app.$('tbody').textContent, /Hello/)
  assert.equal(app.calls.filter((call) => isRows(call.path)).length, 1, 'the rows were asked once')
  assert.equal(app.calls.filter((call) => isCount(call.path.split('?')[0])).length, 1, 'the count was asked once')
})

test('a board asks for its server-cached items first, then the rest in board order', async () => {
  const schema = withDashboard(m10Manifest(), [widgetSlot('slow-a', 'value'), widgetSlot('slow-b', 'value'), dashboardItem({ cache_secs: 60 })])
  const app = await mount('/', schema, (method, path) => {
    if (path === AWAITING) return { body: { data: metricItem() } }
    const widget = /^\/widgets\/([^?]+)/.exec(path)
    if (widget) return { body: { data: widgetItem(widget[1], valueCard(1)) } }
    return incidental(method, path)
  })
  const asked = app.calls.filter((call) => call.path.startsWith('/widgets/')).map((call) => call.path.split('?')[0])
  assert.deepEqual(asked, [AWAITING, '/widgets/slow-a', '/widgets/slow-b'])
})
