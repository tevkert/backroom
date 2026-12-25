// SPA tests: the client halves of the protocol's exchanges (`crates/backroom-contract/exchanges/`).
// Each test scripts the fetch mock with the exchange's replies, given concrete bodies here, and
// checks what the client sent and did. Every scripted reply is held to its step: the status and
// headers come from the exchange, and every fact of the step must hold on the body, so a body
// written here can't drift from what the server half proves the server sends.
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { incidental, mount, record, sleep, test, testUrl } from './harness.mjs'
import { article, cacheApi, m10Manifest, m9Manifest, waitFor } from './fixtures.mjs'

const EXCHANGES = testUrl('../../crates/backroom-contract/exchanges/')

/** `JSON.parse` that keeps an integer beyond 2^53 as its exact digits (a `BigInt`). */
const parseExact = (text) => JSON.parse(text, (_key, value, context) => (typeof value === 'number' && !Number.isSafeInteger(value) && /^-?\d+$/.test(context?.source ?? '') ? BigInt(context.source) : value))

const exchange = (name) => parseExact(readFileSync(new URL(`${name}.json`, EXCHANGES), 'utf8'))

// ── The fact checker, for the checks the exchanges' SPA halves use ─────────────────────────────

const SUPPORTED = new Set(['at', 'header', 'text', 'is', 'not', 'present', 'absent', 'type', 'contains'])
const plausible = (name) => /^[A-Za-z0-9_:.-]+$/.test(name)
const wholeTemplate = (text) => {
  const name = /^\{(.+)\}$/.exec(text)?.[1]
  return name && plausible(name) ? name : null
}
/** `text` with each `{name}` replaced by its captured value. */
function fillText(text, known) {
  return text.replace(/\{([^{}]*)\}/g, (all, name) => {
    if (!plausible(name)) return all
    if (!(name in known)) throw new Error(`no captured value \`${name}\``)
    const value = known[name]
    return typeof value === 'string' ? value : String(value)
  })
}
/** An operand with its templates filled: a whole template keeps the captured value's type. */
function fillValue(value, known) {
  if (typeof value !== 'string') return value
  const name = wholeTemplate(value)
  if (name) {
    if (!(name in known)) throw new Error(`no captured value \`${name}\``)
    return known[name]
  }
  return fillText(value, known)
}
const pointer = (json, at) => {
  if (at === '') return json
  let here = json
  for (const raw of at.split('/').slice(1)) {
    const key = raw.replace(/~1/g, '/').replace(/~0/g, '~')
    if (here === null || typeof here !== 'object' || !Object.hasOwn(here, key)) return undefined
    here = here[key]
  }
  return here
}
const typeOf = (value) => {
  if (value === null) return 'null'
  if (typeof value === 'bigint' || (typeof value === 'number' && Number.isInteger(value))) return 'integer'
  if (typeof value === 'number') return 'number'
  if (Array.isArray(value)) return 'array'
  return typeof value
}
const scalar = (value) => value === null || typeof value !== 'object'
/** A key as text: a string, or an integer as its digits; anything else isn't a key. */
const idText = (value) => (typeof value === 'string' ? value : typeof value === 'bigint' || Number.isSafeInteger(value) ? String(value) : null)
const numeric = (value) => typeof value === 'number' || typeof value === 'bigint'
/** Whether two JSON scalars are equal; numbers compare exactly, an identity as text. */
function same(found, wanted, identity) {
  if (found === undefined) return false
  if (identity && idText(found) !== null && idText(wanted) !== null) return idText(found) === idText(wanted)
  if (numeric(found) && numeric(wanted)) return String(found) === String(wanted)
  return found === wanted
}

/** A fact as text, with its exact integers as digits. */
const describe = (fact) => JSON.stringify(fact, (_key, value) => (typeof value === 'bigint' ? String(value) : value))

/** Why `fact` doesn't hold on `observed` (`{ json, headers, text }`), or `null` when it does. */
export function failure(fact, observed, known = {}) {
  try {
    return check(fact, observed, known)
  } catch (error) {
    return error.message
  }
}

const TYPES = new Set(['null', 'boolean', 'integer', 'number', 'string', 'array', 'object'])

function check(fact, observed, known) {
  const unsupported = Object.keys(fact).find((key) => !SUPPORTED.has(key))
  if (unsupported) return `this checker has no \`${unsupported}\``
  // A check given the wrong kind of operand would hold against anything.
  for (const key of ['present', 'absent']) if (key in fact && fact[key] !== true) return `a malformed fact: \`${key}\` takes true`
  if ('type' in fact && !TYPES.has(fact.type)) return 'a malformed fact: `type` takes a type name'
  if ('contains' in fact && typeof fact.contains !== 'string') return 'a malformed fact: `contains` takes a string' 
  const at = typeof fact.at === 'string' ? fillText(fact.at, known) : null
  let found
  if (at !== null) found = pointer(observed.json, at)
  else if (typeof fact.header === 'string') found = observed.headers[fact.header.toLowerCase()] ?? undefined
  else if (fact.text === true) found = observed.text
  else return 'a fact without `at`, `header` or `text`'
  const last = at?.split('/').at(-1) ?? ''
  const identity = last === 'id' || last.endsWith('_id')
  const shown = found === undefined ? 'nothing' : typeof found === 'string' ? found : describe(found)
  if ('is' in fact && !same(found, fillValue(fact.is, known), identity)) return `is ${String(fact.is)}: found ${shown}`
  if ('not' in fact && same(found, fillValue(fact.not, known), identity)) return `not ${String(fact.not)}: found ${shown}`
  if (fact.present === true && found === undefined) return 'present: found nothing'
  if (fact.absent === true && found !== undefined) return `absent: found ${shown}`
  if ('type' in fact && (found === undefined ? 'nothing' : typeOf(found)) !== fact.type) return `type ${fact.type}: found ${found === undefined ? 'nothing' : typeOf(found)}`
  if ('contains' in fact && !(typeof found === 'string' && found.includes(fillText(fact.contains, known)))) return `contains ${fact.contains}: found ${shown}`
  return null
}

// ── Scripted replies, held to their steps ──────────────────────────────────────────────────────

function stepOf(x, label) {
  const step = x.steps.find((candidate) => candidate.label === label)
  assert.ok(step, `${x.name} has a step \`${label}\``)
  return step
}

/**
 * The mock's reply for step `label` of `x`: its status and headers from the exchange, `body` (an
 * object, or text sent as it is) from the test, and `headers` the test adds. `known` gains the
 * step's captures. Throws when a fact of the step doesn't hold on it.
 */
function reply(x, label, body, known = {}, { headers = {}, statusText } = {}) {
  const step = stepOf(x, label)
  const text = body === null || body === undefined ? '' : typeof body === 'string' ? body : JSON.stringify(body)
  let json = null
  try {
    json = parseExact(text)
  } catch {
    json = null
  }
  for (const [name, at] of Object.entries(step.capture ?? {})) {
    if (!at.startsWith('header:')) known[name] = pointer(json, at)
  }
  const sent = {}
  for (const [name, value] of Object.entries(step.reply.headers ?? {})) sent[name.toLowerCase()] = fillText(value, known)
  for (const [name, value] of Object.entries(headers)) sent[name.toLowerCase()] = value
  for (const [name, at] of Object.entries(step.capture ?? {})) {
    if (at.startsWith('header:')) known[name] = sent[at.slice('header:'.length)]
  }
  const observed = { json, headers: sent, text }
  for (const fact of step.facts ?? []) {
    const why = failure(fact, observed, known)
    assert.equal(why, null, `${x.name}, step ${label}: ${describe(fact)}: ${why}`)
  }
  return { status: step.reply.status, headers: sent, body, ...(statusText === undefined ? {} : { statusText }) }
}

/** A request's header, by any case. */
const sentHeader = (app, method, prefix, name) => {
  const entry = app.headers.find((candidate) => candidate.method === method && candidate.path.startsWith(prefix))
  const found = Object.entries(entry?.headers ?? {}).find(([key]) => key.toLowerCase() === name.toLowerCase())
  return found?.[1]
}

const pageText = (app) => app.dom.window.document.body.textContent

// ── The checker against the shared vectors ─────────────────────────────────────────────────────

test('the fact checker holds the shared vectors it can run', () => {
  const cases = parseExact(readFileSync(testUrl('../../crates/backroom-contract/facts.json'), 'utf8'))
  let ran = 0
  for (const item of cases.checks) {
    if (Object.keys(item.fact).some((key) => !SUPPORTED.has(key))) continue
    const headers = Object.fromEntries(Object.entries(item.headers ?? {}).map(([name, value]) => [name.toLowerCase(), value]))
    const why = failure(item.fact, { json: item.json ?? null, headers, text: item.text ?? '' }, item.known ?? {})
    assert.equal(why === null, item.holds, `${item.name}: ${why}`)
    ran++
  }
  assert.ok(ran >= 20, `${ran} cases`)
})

// ── If-Match ───────────────────────────────────────────────────────────────────────────────

test('the if-match exchange: a save sends the version it read, and a stale one is a conflict', async () => {
  const x = exchange('if-match')
  const known = {}
  const read = reply(x, 'read', record(article({ title: 'Hello' }), { version: 'v1' }), known)
  known.value = 'Mine'
  known.other_value = 'Theirs'
  known.v2 = 'v2'
  const stale = reply(x, 'stale', { error: { code: 'record_changed', message: 'This record changed.', key: 'error.record_changed', params: {}, current_version: 'v2' } }, known)
  const app = await mount('/resources/articles/records/1/edit', m9Manifest(), (method, path) => {
    if (method === 'PATCH' && path === '/resources/articles/records/1') return stale
    if (path === '/resources/articles/records/1') return read
    return incidental(method, path)
  })
  await app.type(app.fieldInput('title'), 'Mine')
  await app.submit()
  assert.ok(await waitFor(() => /changed since you opened it/.test(pageText(app))), 'the conflict is shown')
  assert.deepEqual(app.preconditions, ['"v1"'], 'the version it read, quoted')
})

// ── revalidation ───────────────────────────────────────────────────────────────────────────

test('the revalidate exchange: the manifest is kept with its tag and revalidated with If-None-Match', async () => {
  const x = exchange('revalidate')
  const known = {}
  const schema = { ...m10Manifest(), endpoints: [] }
  const first = reply(x, 'first', schema, known, { headers: { etag: '"m1"' } })
  const fresh = await mount('/', () => ({ __reply: first }), incidental)
  const stored = fresh.dom.window.sessionStorage.getItem('backroom:main:schema')
  assert.ok(stored, 'the manifest is kept')
  assert.equal(JSON.parse(stored).etag, '"m1"')

  const again = reply(x, 'again', null, known, { headers: { etag: known.tag } })
  let sent = null
  const revalidated = await mount('/', (headers) => {
    sent = headers['If-None-Match'] ?? null
    return { __reply: sent === known.tag ? again : first }
  }, incidental, { before: (w) => w.sessionStorage.setItem('backroom:main:schema', stored) })
  assert.equal(sent, '"m1"', 'the second load sends the tag it kept')
  assert.ok(revalidated.$$('aside a').some((link) => link.textContent.includes('Articles')), 'and renders the manifest it kept')
})

// ── identity changed ───────────────────────────────────────────────────────────────────────

test('the identity-changed exchange: a read refused for an ended identity starts over as the current one', async () => {
  const x = exchange('identity-changed')
  const ended = reply(x, 'ended', { error: { code: 'identity_changed', message: 'You are now someone else.', key: 'error.identity_changed', params: {} } })
  const app = await mount('/resources/articles', m10Manifest(), (method, path) => (path.startsWith('/resources/articles?') ? ended : incidental(method, path)), { bootstrap: { identity: 'id-ended' } })
  assert.ok(await waitFor(() => (app.dom.window.__backroomReloads ?? 0) > 0), 'the page starts over')
  assert.equal(sentHeader(app, 'GET', '/resources/articles?', 'X-Backroom-Identity'), 'id-ended', 'the read named the identity it was built for')
  assert.equal(app.dom.window.__backroomReloads, 1, 'one reset')
})

// ── signed out ─────────────────────────────────────────────────────────────────────────────

test('the signed-out exchange: a read answered 401 signs the page out', async () => {
  const x = exchange('signed-out')
  const out = reply(x, 'signed-out', { error: { code: 'unauthenticated', message: 'Sign in again.', key: 'error.unauthenticated', params: {} } })
  let signedOut = 0
  const app = await mount('/resources/articles', m10Manifest(), (method, path) => (path.startsWith('/resources/articles?') ? out : incidental(method, path)), {
    before: (w) => w.addEventListener('backroom:signed-out', () => signedOut++),
  })
  assert.ok(await waitFor(() => signedOut > 0), 'SIGNED_OUT is dispatched')
  assert.equal(signedOut, 1)
  assert.ok(app.dom)
})

// ── CSRF mismatch ──────────────────────────────────────────────────────────────────────────

test('the csrf-mismatch exchange: a stale token asks for a reload; it is no denial, sign-out or read-only refusal', async () => {
  const x = exchange('csrf-mismatch')
  const known = { value: 'Mine' }
  const refused = reply(x, 'stale-token', { message: 'CSRF token mismatch.' }, known)
  let signedOut = 0
  let readOnly = 0
  const app = await mount('/resources/articles/records/1/edit', m9Manifest(), (method, path) => {
    if (method === 'PATCH') return refused
    if (path === '/resources/articles/records/1') return { body: record(article(), { version: 'v1' }) }
    return incidental(method, path)
  }, {
    before: (w) => {
      w.addEventListener('backroom:signed-out', () => signedOut++)
      w.addEventListener('backroom:read-only-refused', () => readOnly++)
    },
  })
  await app.type(app.fieldInput('title'), 'Mine')
  await app.submit()
  assert.ok(await waitFor(() => /This page has expired\. Reload it and try again\./.test(pageText(app))), pageText(app))
  assert.doesNotMatch(pageText(app), /CSRF token mismatch/, 'the framework\'s words never show')
  assert.equal(signedOut, 0)
  assert.equal(readOnly, 0)
  assert.ok(app.$('form'), 'the form stays, with its input')
  assert.equal(app.fieldInput('title').value, 'Mine')
})

// ── the previous API version ───────────────────────────────────────────────────────────────

test('the api-version exchange: a read on another API version is an expired page, read once', async () => {
  const x = exchange('api-version')
  const moved = reply(x, 'previous', { error: { code: 'api_version', message: 'This API moved.', key: 'error.api_version', params: { base: '/admin/api/v2' } } }, { api: '/admin/api/v2' })
  const app = await mount('/resources/articles/records/7', m9Manifest(), (method, path) => (path.startsWith('/resources/articles/records/7') ? moved : incidental(method, path)))
  assert.ok(await waitFor(() => /This page has expired/.test(pageText(app))), pageText(app))
  await sleep(300)
  assert.equal(app.calls.filter((call) => call.path.startsWith('/resources/articles/records/7')).length, 1, 'never retried')
})

// ── error bodies ───────────────────────────────────────────────────────────────────────────

test('the error-bodies exchange: a backroom envelope gives its code and message; a framework body gives http_error and the status text', async () => {
  const x = exchange('error-bodies')
  const known = { missing_resource: 'no-such-resource' }
  const envelope = reply(x, 'backroom', { error: { code: 'not_found', message: 'No such resource.', key: 'error.not_found', params: {}, trace_id: '0af7651916cd43dd8448eb211c80319c' } }, known)
  const framework = reply(x, 'framework', { message: 'Method Not Allowed' }, known, { statusText: 'Method Not Allowed' })
  const app = await mount('/', m10Manifest(), (method, path) => {
    if (path === '/resources/no-such-resource') return envelope
    // The mock answers `/schema` itself, whatever the method: another read-only route stands in.
    if (method === 'DELETE' && path === '/inbox') return framework
    return incidental(method, path)
  })
  const cache = cacheApi(app)
  const first = await cache.request('GET', '/resources/no-such-resource').catch((error) => error)
  assert.equal(first.status, 404)
  assert.equal(first.body.code, 'not_found')
  assert.equal(first.body.message, 'No such resource.')
  const second = await cache.request('DELETE', '/inbox').catch((error) => error)
  assert.equal(second.status, 405)
  assert.equal(second.body.code, 'http_error')
  assert.equal(second.body.message, 'Method Not Allowed')
})

// ── too large ──────────────────────────────────────────────────────────────────────────────

test('the too-large exchange: the value limit\'s envelope keeps its key and limit; the byte limit is an http_error', async () => {
  const x = exchange('too-large')
  const known = { value: 'Mine' }
  const values = reply(x, 'values', { error: { code: 'too_large', message: 'The request holds more than 100000 JSON values.', key: 'error.json_too_large', params: { max: 100000 }, trace_id: '0af7651916cd43dd8448eb211c80319c' } }, known)
  const bytes = reply(x, 'bytes', { message: 'The POST data is too large.' }, known, { statusText: 'Payload Too Large' })
  let sent = 0
  const app = await mount('/', m10Manifest(), (method, path) => (method === 'PATCH' && path === '/resources/articles/records/1' ? (++sent === 1 ? values : bytes) : incidental(method, path)))
  const cache = cacheApi(app)
  const first = await cache.request('PATCH', '/resources/articles/records/1', { title: 'Mine' }).catch((error) => error)
  assert.equal(first.status, 413)
  assert.equal(first.body.code, 'too_large')
  assert.equal(first.sent.key, 'error.json_too_large')
  assert.equal(first.sent.params.max, 100000)
  assert.match(first.body.message, /100000 JSON values/)
  const second = await cache.request('PATCH', '/resources/articles/records/1', { title: 'Mine' }).catch((error) => error)
  assert.equal(second.status, 413)
  assert.equal(second.body.code, 'http_error')
  assert.equal(second.body.message, 'Payload Too Large')
})

// ── large integers ────────────────────────────────────────────────────────────────────────

test('the large-integers exchange: an integer above 2^53 is read and sent back as its exact digits', async () => {
  const x = exchange('large-integers')
  const known = { integer_field: 'related_id' }
  const digits = '9007199254740993'
  const row = `{"id":1,"title":"Wide","related_id":${digits}}`
  const read = reply(x, 'read', `{"data":${row},"labels":{},"version":"v1","actions":{}}`, known)
  const write = reply(x, 'write', `{"data":${row},"version":"v2","links":{}}`, known)
  // The digits as a string pass `is` (the field is a key, compared as text), never `type`.
  const text = `{"id":1,"title":"Wide","related_id":"${digits}"}`
  assert.throws(() => reply(x, 'read', `{"data":${text},"labels":{},"version":"v1","actions":{}}`, { ...known }), /type integer/)
  const app = await mount('/', m10Manifest(), (method, path) => {
    if (path === '/resources/large-integers/records/1') return method === 'PATCH' ? write : read
    return incidental(method, path)
  })
  const cache = cacheApi(app)
  const got = await cache.request('GET', '/resources/large-integers/records/1')
  const value = got.data.related_id
  assert.equal(typeof value, 'object', 'not a rounded number')
  assert.equal(String(value), digits)
  await cache.request('PATCH', '/resources/large-integers/records/1', { related_id: value })
  assert.equal(app.raws.at(-1), `{"related_id":${digits}}`, 'the same digits go back')
})
