// The browser CLS check. Not part of `npm test`.
//
//   npm i --no-save playwright-core
//   # In examples/demo-app, two shells with the same env: the server, and a queue worker beside it
//   # (the live run page needs one). `DEMO_SCRAPE_MS` paces `rescrape` per product
//   # without slowing the API (`DEMO_LATENCY=false` keeps the API's own latency off).
//   export DEMO_LATENCY=false QUEUE_CONNECTION=database DEMO_SCRAPE_MS=400
//   # The product record's image box needs an attached image, set up after `db:seed`
//   # (the seeder's one transaction can't hold an upload): `demo:images` attaches one, once.
//   cargo run -q -p backroom-demo -- demo:images
//   cargo run -q -p backroom-demo -- serve --port 8015
//   cargo run -q -p backroom-demo -- queue:work --queue=scrapers,default
//   BASE_URL=http://127.0.0.1:8015 node test/cls.browser.mjs
//   # The same in Russian (the demo's catalog, `fixtures/catalog.ru.json`), plus a cold load whose catalog
//   # arrives 1,000 ms late; no English text may be visible at any settled sample.
//   CLS_LOCALE=ru BASE_URL=http://127.0.0.1:8015 node test/cls.browser.mjs
//   # Only the in-card transition checks below (no queue worker needed):
//   CLS_TRANSITIONS=only BASE_URL=http://127.0.0.1:8015 node test/cls.browser.mjs
//   # Only the filter toolbar's checks (below 640 px a phone, from 1024 px a desktop):
//   CLS_TRANSITIONS=filters CLS_WIDTHS=375,1280 BASE_URL=http://127.0.0.1:8015 node test/cls.browser.mjs
//
// The transition checks (`transitions`, at every width; `CLS_TRANSITIONS=0` skips them): changes
// made inside a card while its next data loads. Searching an empty list again, and switching its
// view tab, shift nothing and keep the empty state on screen; Orders → Next keeps every ↗ link
// icon on the previous rows mid-flight; a record's Activity tab (cold, and after the 50-row audit
// page) and an order's empty related tab draw placeholders within 32 px of the empty state that
// replaces them; and a tab switch on a scrolled record keeps the scroll where it was while the new
// tab loads.
//
// The live run (`live run`): for each width and mode the script queues two `rescrape` runs, a
// blocker (10 products) and the measured run (40 products), so with the one worker the measured
// run waits queued, then runs (its progress changing as chunks commit) and succeeds. The cold
// page must see queued → running → succeeded; the warm return (entered while the run is live)
// must see it running and succeed. Both must render a progress change while the page shows
// Running (the run card's text, not the replies; the final jump to Succeeded doesn't count).
// Either fails the check if no such change is seen (no worker, or a run too fast to watch).
//
// It logs in as the demo admin, adds its own deterministic latency to every API endpoint, and for
// every route × width × mode sums every `layout-shift` entry (including those with
// `hadRecentInput`). The sum must be 0.000. Cold runs must have shown placeholders; a fast pass
// over recorded responses must settle every gate within 50 ms and show no placeholder or stale
// look. It needs a foreground page (a background tab drops layout-shift entries).
//
// A fast-pass marker (a placeholder or the stale look) is judged by the request that drives its
// region (exact paths, the last such request to start before the marker), never another
// region's: under 40 ms it fails; from 40 to 50 ms it is inconclusive and the sample runs
// again (up to `FAST_ATTEMPTS` times), failing if it stays inconclusive; at 50 ms or more the replay
// itself took `PLACEHOLDER_MS` and the marker is what the app must show (the documented
// replay-overhead case, listed but not a failure). A marker with no driving request fails.

import { readFileSync } from 'node:fs'

let chromium
try {
  ;({ chromium } = await import('playwright-core'))
} catch {
  console.error('playwright-core is not installed. Run `npm i --no-save playwright-core` (with a local Chrome) and try again.')
  process.exit(2)
}

const failures = []
/** Fast-pass markers whose own replayed reply took `PLACEHOLDER_MS` or more (shown as specified). */
const replayOverhead = []
const FAST_ATTEMPTS = 3
const BASE = (process.env.BASE_URL ?? 'http://127.0.0.1:8001').replace(/\/$/, '')
const EMAIL = process.env.DEMO_EMAIL ?? 'admin@example.com'
const PASSWORD = process.env.DEMO_PASSWORD ?? 'password'
const CHANNEL = process.env.CHROME_CHANNEL ?? 'chrome'
const WIDTHS = process.env.CLS_WIDTHS ? process.env.CLS_WIDTHS.split(',').map(Number) : [390, 768, 1280]
const API = '/admin/api/v2/'

// The language the panel is measured in, and its catalog (the demo's).
const LOCALE = process.env.CLS_LOCALE ?? 'en'
// `CLS_VIEW_AS=mia@example.com` measures while the admin views the panel as that person (the
// banner is in every page's first paint). Pair it with `CLS_ROUTES` that person can open.
const VIEW_AS = process.env.CLS_VIEW_AS ?? null
const EN = JSON.parse(readFileSync(new URL('../../crates/backroom/lang/panel/en.json', import.meta.url), 'utf8'))
const CATALOG = LOCALE === 'en' ? null : JSON.parse(readFileSync(new URL(`./fixtures/catalog.${LOCALE}.json`, import.meta.url), 'utf8'))
const appEntry = (english) => {
  const entry = CATALOG?.app?.[english]
  return typeof entry === 'string' ? entry : entry?.label
}
/** `english` as the panel shows it in `LOCALE`: an app text, else backroom's string with that English. */
function tr(english) {
  if (!CATALOG) return english
  const app = appEntry(english)
  if (app) return app
  for (const [key, value] of Object.entries(EN.strings)) if (value === english && typeof CATALOG.strings?.[key] === 'string') return CATALOG.strings[key]
  return english
}
/** The English texts that differ in `LOCALE` (whole strings without placeholders): seen as a text node, one leaked. */
/** Record data that happens to match a translated text, and where it shows: a product's name (also a
 * placeholder, still checked; a record title in the approval queue's rows), a word in an article's body, an audit outcome in the demo's activity
 * widget. Anywhere else the text is a leak. */
const DATA = { 'Linen tote bag': 'td, dd, h1, button span', Approvals: 'li > strong', Queued: 'td' }
const LEAKS = CATALOG
  ? [
      ...Object.entries(EN.strings).filter(([key, value]) => typeof value === 'string' && !value.includes('{') && typeof CATALOG.strings?.[key] === 'string' && CATALOG.strings[key] !== value).map(([, value]) => value),
      ...Object.keys(CATALOG.app ?? {}).filter((english) => appEntry(english) && appEntry(english) !== english),
    ].filter((text) => /\p{L}{2}/u.test(text))
  : []

/** The visible text nodes of `page` that are English the catalog translates. */
async function englishShown(page) {
  if (!LEAKS.length) return []
  return page.evaluate(({ leaks, data }) => {
    const set = new Set(leaks)
    const found = new Set()
    const isData = (text, element) => Object.hasOwn(data, text) && element.closest(data[text]) !== null
    const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT)
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      const text = node.textContent.trim()
      if (!set.has(text)) continue
      const element = node.parentElement
      if (element && isData(text, element)) continue
      if (element && element.checkVisibility?.({ checkOpacity: true, checkVisibilityCSS: true }) !== false && element.closest('[aria-hidden=true]') === null) found.add(text)
    }
    for (const element of document.querySelectorAll('[aria-label], [placeholder], [title]')) {
      for (const attribute of ['aria-label', 'placeholder', 'title']) if (set.has(element.getAttribute(attribute)) && !isData(element.getAttribute(attribute), element)) found.add(`${attribute}=${element.getAttribute(attribute)}`)
    }
    return [...found]
  }, { leaks: LEAKS, data: DATA })
}

/** The added delay per endpoint class. */
function delayFor(url) {
  const path = new URL(url).pathname.slice(new URL(url).pathname.indexOf(API) + API.length)
  if (path === 'schema') return 0
  if (path === 'governance') return 250
  if (path.startsWith('widgets/slow-report')) return 1500
  if (path.startsWith('widgets/metric') || path.startsWith('metrics')) return 600
  if (path.startsWith('widgets')) return 300
  return 300
}

// Each route and how it is entered in the app.
const ROUTES = [
  { name: 'dashboard', path: '/admin', link: 'Dashboard' },
  { name: 'orders', path: '/admin/resources/orders', link: 'Orders' },
  { name: 'products', path: '/admin/resources/products', link: 'Products' },
  { name: 'articles', path: '/admin/resources/articles', link: 'Articles' },
  // The demo gates no order action, so the record with pending approvals is an article (an order
  // would do too; any record with the banner exercises the same path).
  { name: 'article record', path: '/admin/resources/articles', link: 'Articles', row: true },
  { name: 'approvals', path: '/admin/approvals', link: 'Approvals' },
  { name: 'audit', path: '/admin/audit', link: 'Audit log' },
  { name: 'tokens', path: '/admin/tokens', link: 'Tokens' },
  // The runs list and a live run page, entered from the header's run indicator (they
  // have no sidebar item). The live run's progress changes every 2 s while it is measured.
  { name: 'runs', path: '/admin/runs', link: 'Runs', header: true },
  { name: 'live run', path: '/admin/runs', link: 'Runs', header: true, run: true },
  // A record with relations (the demo's product): its Details with the latest panel
  // ([trim-2]: drop this one when that trim applies), and its many tab, entered by the tab.
  { name: 'product record', path: '/admin/resources/products', link: 'Products', row: 'relations' },
  { name: 'product many tab', path: '/admin/resources/products', link: 'Products', row: 'relations', tab: true },
  // Interactive routes. An `edit` route is entered from its record by the Edit link (a
  // cold run loads the edit URL itself); a `step` is a scripted click after the page settles, and
  // every layout shift after it must have `hadRecentInput`.
  { name: 'product edit', path: '/admin/resources/products', link: 'Products', row: 'm19a:product', edit: true, step: { tab: 'Attributes' } },
  { name: 'article markdown', path: '/admin/resources/articles', link: 'Articles', row: 'm19a:article' },
  { name: 'order edit', path: '/admin/resources/orders', link: 'Orders', row: 'm19a:order', edit: true, step: { check: 'Gift wrap' } },
  // The pages (a board, and a record section sized from its inline schema). The product
  // record above also has the record widget strip and the image box.
  { name: 'operations page', path: '/admin/pages/operations', link: 'Operations' },
  { name: 'shop settings page', path: '/admin/pages/shop-settings', link: 'Shop settings' },
  // A filtered dashboard (a cold run loads the filtered URL), then a filter change: only
  // the items that read it refetch, and their new data lands in the same boxes.
  { name: 'filtered dashboard', path: '/admin?filter[period]=7d&filter[status]=paid,refunded', link: 'Dashboard', step: { filter: ['Period', '90d'] } },
]
// `CLS_ROUTES=articles,tokens` measures only those routes (for diagnosis; a full run measures all).
// `CLS_TRANSITIONS=only` measures none of them, only the transition checks; `CLS_TRANSITIONS=filters`
// only the filter toolbar's (a phone width and a desktop one).
const TRANSITIONS = process.env.CLS_TRANSITIONS ?? '1'
const MEASURED = TRANSITIONS === 'only' || TRANSITIONS === 'filters' ? [] : process.env.CLS_ROUTES ? ROUTES.filter((route) => process.env.CLS_ROUTES.split(',').includes(route.name)) : ROUTES
/**
 * The route a warm or fast pass leaves `route` for and comes back from: Tokens, or Audit from
 * Tokens. Viewing as someone (no Tokens link), another measured sidebar route.
 */
const awayFrom = (route) =>
  VIEW_AS
    ? MEASURED.find((other) => other.link !== route.link && !other.header && !other.row) ?? ROUTES[0]
    : route.link === 'Tokens' ? ROUTES[6] : ROUTES[7]

// Installed before any page script: sums every layout shift, and records whether placeholders or
// the stale look ever appeared.
const INIT = `
  window.__cls = { sum: 0, entries: [], pending: false, stale: false, since: 0 };
  new PerformanceObserver((list) => {
    for (const entry of list.getEntries()) {
      if (entry.startTime < window.__cls.since) continue;
      window.__cls.sum += entry.value;
      // Which nodes moved, and from where to where, so a failure names its cause.
      const describe = (node) => {
        if (!node || !node.tagName) return String(node && node.nodeName);
        const slot = node.closest && node.closest('[data-slot]');
        return node.tagName.toLowerCase() + (node.className && typeof node.className === 'string' ? '.' + node.className.trim().split(/\\s+/).slice(0, 3).join('.') : '') + (slot ? ' in ' + slot.getAttribute('data-slot') : '') + ' "' + (node.textContent || '').trim().slice(0, 30) + '"';
      };
      const rect = (box) => box && [Math.round(box.x), Math.round(box.y), Math.round(box.width), Math.round(box.height)].join(',');
      const sources = (entry.sources || []).map((source) => describe(source.node) + ' ' + rect(source.previousRect) + ' → ' + rect(source.currentRect));
      window.__cls.entries.push({ value: entry.value, recent: entry.hadRecentInput, at: entry.startTime, sources });
    }
  }).observe({ type: 'layout-shift', buffered: true });
  // Each marker's region and the exact API paths (query aside) whose request drives it: a dashboard
  // card its widget; a strip card its resource's metrics or its own; governance tiles the summary;
  // a list's rows the list request; the count badge \`/count\`; a record its record; approvals the
  // list or the open request; audit and tokens their lists. A region with none is unattributed.
  const regionOf = (node) => {
    const page = location.pathname.replace(/^\\/admin\\/?/, '');
    const slot = node.closest('[data-slot]');
    if (slot) {
      const id = slot.getAttribute('data-slot');
      if (id.startsWith('governance:')) return { region: id, paths: ['governance'] };
      const metric = /^metric:([^:]+):(.+)$/.exec(id);
      if (metric && page.startsWith('resources/')) return { region: id, paths: ['metrics/' + metric[1], 'metrics/' + metric[1] + '/' + metric[2]] };
      return { region: id, paths: ['widgets/' + encodeURIComponent(id)] };
    }
    const resource = /^resources\\/([^/]+)(?:\\/([^/]+))?$/.exec(page);
    if (resource && node.closest('[data-count-badge]')) return { region: page + ' count', paths: ['resources/' + resource[1] + '/count'] };
    // A latest panel reads its child's list; a record's many tab its relation route, and a
    // has-many tab its child's list (the record's own placeholder stays the record's).
    const latest = node.closest('[data-latest]');
    if (latest) return { region: latest.getAttribute('data-latest'), paths: ['resources/' + latest.getAttribute('data-latest').split('.')[1]] };
    const tab = new URLSearchParams(location.search).get('tab');
    const header = node.closest('[data-record-header]') || node.querySelector('[data-record-header]');
    if (resource && resource[2] && tab && !header && tab.startsWith('many.')) return { region: page + ' ' + tab, paths: ['resources/' + resource[1] + '/' + resource[2] + '/relations/' + tab.slice(5)] };
    if (resource && resource[2] && tab && !header && tab.startsWith('related.')) return { region: page + ' ' + tab, paths: ['resources/' + tab.split('.')[1]] };
    if (resource) return { region: page, paths: [resource[2] ? 'resources/' + resource[1] + '/' + resource[2] : 'resources/' + resource[1]] };
    if (page === 'approvals') {
      const grid = node.closest('.grid');
      const listed = !grid || grid.firstElementChild.contains(node);
      const open = new URLSearchParams(location.search).get('id');
      return listed || !open ? { region: 'approvals list', paths: ['approvals'] } : { region: 'approval ' + open, paths: ['approvals/' + encodeURIComponent(open)] };
    }
    if (page === 'audit' || page === 'tokens' || page === 'runs') return { region: page, paths: [page] };
    if (page.startsWith('runs/')) return { region: 'run', paths: [page] };
    return { region: page || 'dashboard', paths: [] };
  };
  window.__clsSeen = new WeakSet();
  window.__cls.markers = [];
  new MutationObserver(() => {
    for (const node of document.querySelectorAll('[data-pending="shown"], [data-stale]')) {
      if (window.__clsSeen.has(node)) continue;
      window.__clsSeen.add(node);
      const kind = node.hasAttribute('data-stale') ? 'stale' : 'pending';
      const at = Math.round(performance.now() - window.__cls.since);
      const region = regionOf(node);
      window.__cls.markers.push({ kind, at, ...region });
      if (!window.__cls[kind]) window.__cls[kind + 'Where'] = region.region + ' @' + at + 'ms';
      window.__cls[kind] = true;
    }
  }).observe(document, { subtree: true, childList: true, attributes: true, attributeFilter: ['data-pending', 'data-stale'] });
  // The run page's rendered status and progress (the top row of its first card), each time either
  // changes; an empty sample when the row goes away (a departure, the placeholder).
  window.__runShown = [];
  new MutationObserver(() => {
    const row = location.pathname.startsWith('/admin/runs/') ? document.querySelector('main [class~="h-[7.75rem]"] > .h-6') : null;
    const status = row && row.children[0] ? row.children[0].textContent.trim() : '';
    const progress = row && row.children[1] ? row.children[1].textContent.trim() : '';
    const last = window.__runShown[window.__runShown.length - 1];
    if (last ? last.status !== status || last.progress !== progress : status) window.__runShown.push({ status, progress });
  }).observe(document, { subtree: true, childList: true, characterData: true });
  window.__clsReset = () => {
    window.__clsSeen = new WeakSet();
    window.__cls = { ...window.__cls, sum: 0, entries: [], pending: false, stale: false, pendingWhere: '', staleWhere: '', markers: [], since: performance.now() };
  };
`

async function login(context) {
  const page = await context.newPage()
  await page.goto(`${BASE}/login`)
  await page.fill('input[name=email]', EMAIL)
  await page.fill('input[name=password]', PASSWORD)
  await Promise.all([page.waitForURL(/\/admin/), page.click('button[type=submit]')])
  if (LOCALE !== 'en') {
    // The Account menu's choice, as the SPA sends it.
    const status = await page.evaluate(async ({ api, locale }) => {
      const xsrf = decodeURIComponent(document.cookie.split('; ').find((part) => part.startsWith('XSRF-TOKEN='))?.split('=')[1] ?? '')
      const reply = await fetch(`${api}locale`, { method: 'POST', credentials: 'same-origin', headers: { 'X-Backroom-Identity': JSON.parse(document.getElementById('backroom-bootstrap').textContent).identity, Accept: 'application/json', 'Content-Type': 'application/json', 'X-XSRF-TOKEN': xsrf }, body: JSON.stringify({ locale }) })
      return reply.status
    }, { api: API, locale: LOCALE })
    if (status !== 204) throw new Error(`POST locale answered ${status}`)
  }
  if (VIEW_AS) {
    // "View as …", as the SPA sends it: the user's record key and the admin's identity.
    const status = await page.evaluate(async ({ api, email }) => {
      const identity = JSON.parse(document.getElementById('backroom-bootstrap').textContent).identity
      const headers = { 'X-Backroom-Identity': identity, Accept: 'application/json' }
      const users = await (await fetch(`${api}resources/users?per_page=100&count=false`, { headers })).json()
      const user = (users.data ?? []).find((row) => row.email === email)
      if (!user) return `no user ${email}`
      const xsrf = decodeURIComponent(document.cookie.split('; ').find((part) => part.startsWith('XSRF-TOKEN='))?.split('=')[1] ?? '')
      const reply = await fetch(`${api}impersonation`, { method: 'POST', credentials: 'same-origin', headers: { ...headers, 'Content-Type': 'application/json', 'X-XSRF-TOKEN': xsrf }, body: JSON.stringify({ record_id: String(user.id) }) })
      return reply.status
    }, { api: API, email: VIEW_AS })
    if (status !== 200) throw new Error(`POST impersonation answered ${status}`)
    await page.goto(`${BASE}/admin`)
    await page.waitForSelector('[data-impersonation]', { timeout: 10_000 })
  }
  await page.close()
}

/** Tracks the API requests of a page: the window ends 1 s after the last one started in it finished. */
function tracker(page) {
  // Requests started since the window opened, and when the last of them finished.
  let windowStart = Date.now()
  const started = new Set()
  let lastFinish = 0
  page.on('request', (request) => {
    if (request.url().includes(API)) started.add(request)
  })
  const done = (request) => {
    if (started.has(request)) {
      started.delete(request)
      lastFinish = Date.now()
    }
  }
  page.on('requestfinished', done)
  page.on('requestfailed', done)
  const wait = async () => {
    const begin = Date.now()
    // At least one request must have been seen or a second must pass; then 1 s of quiet after the last.
    while (started.size > 0 || Date.now() - Math.max(lastFinish, windowStart) < 1000) {
      if (Date.now() - begin > 20000) throw new Error('the window never settled')
      await page.waitForTimeout(25)
    }
  }
  wait.open = () => {
    windowStart = Date.now()
    lastFinish = 0
  }
  return wait
}

/** Per page, what each `GET` reply's path is handed to as it is delivered (`observeRun`). */
const observers = new WeakMap()

/** Every API response, delayed by class, recorded for the fast pass. */
async function delayed(page, recorded) {
  await page.route(`**${API}**`, async (route) => {
    const request = route.request()
    await new Promise((resolve) => setTimeout(resolve, delayFor(request.url())))
    try {
      const response = await route.fetch()
      const body = await response.body()
      if (request.method() === 'GET') recorded.set(request.url(), { status: response.status(), headers: response.headers(), body })
      await route.fulfill({ response, body })
      if (request.method() === 'GET') observers.get(page)?.(new URL(request.url()).pathname, body)
    } catch (error) {
      // The page closed (or navigated away) while the reply was held: nothing to measure.
      if (!page.isClosed()) throw error
    }
  })
}

/** Closes a page whose routes may still hold replies, without failing on them. */
async function closePage(page) {
  await page.unrouteAll({ behavior: 'ignoreErrors' })
  await page.close()
}

/** The fast pass: every request answered from the recording, no network, no delay. */
async function replayed(page, recorded) {
  await page.route(`**${API}**`, async (route) => {
    const hit = recorded.get(route.request().url())
    if (hit) return route.fulfill({ status: hit.status, headers: hit.headers, body: hit.body })
    // The run page marks the viewer's unread run notice read (a fire-and-forget write; whether the
    // recorded run reply still names one depends on when the warm pass's run finished). Answered
    // as the server would, without the run, so nothing refetches.
    const read = route.request().method() === 'POST' && /\/notifications\/([^/?]+)\/read$/.exec(new URL(route.request().url()).pathname)
    if (read) return route.fulfill({ status: 200, contentType: 'application/json', body: JSON.stringify({ data: { id: decodeURIComponent(read[1]), read: true, run_id: null } }) })
    failures.push(`fast pass: no recorded response for ${route.request().method()} ${route.request().url()}`)
    await route.abort()
  })
}

/** An article with pending approvals (its record page has the banner), and its title for search. */
let pendingRecord = null
async function findPendingRecord(page) {
  if (pendingRecord) return pendingRecord
  pendingRecord = await page.evaluate(async (api) => {
    const approvals = await (await fetch(`${api}approvals?status=pending&resource=articles&limit=1`, { headers: { 'X-Backroom-Identity': JSON.parse(document.getElementById('backroom-bootstrap').textContent).identity, Accept: 'application/json' } })).json()
    const id = approvals.data?.[0]?.target_ids?.[0]
    if (!id) return null
    const record = await (await fetch(`${api}resources/articles/${encodeURIComponent(id)}`, { headers: { 'X-Backroom-Identity': JSON.parse(document.getElementById('backroom-bootstrap').textContent).identity, Accept: 'application/json' } })).json()
    return { id, number: record.data?.title }
  }, API)
  if (!pendingRecord?.number) throw new Error('No article with pending approvals: seed the demo (it has some) before running this.')
  return pendingRecord
}

/**
 * A record with a latest panel and a many tab: the first resource whose manifest lists both,
 * its first record, the title to search it by, and the many tab's label.
 */
let relationRecord = null
async function findRelationRecord(page) {
  if (relationRecord) return relationRecord
  relationRecord = await page.evaluate(async (api) => {
    const get = async (path) => (await fetch(`${api}${path}`, { headers: { 'X-Backroom-Identity': JSON.parse(document.getElementById('backroom-bootstrap').textContent).identity, Accept: 'application/json' } })).json()
    const schema = await get('schema')
    const resource = schema.resources.find((candidate) => (candidate.related ?? []).some((list) => list.kind === 'latest') && (candidate.related ?? []).some((list) => list.kind === 'many'))
    if (!resource?.title_field) return null
    const page = await get(`resources/${resource.slug}?per_page=1&fields=${resource.id_field},${resource.title_field}`)
    const row = page.data?.[0]
    if (!row) return null
    return { slug: resource.slug, id: String(row[resource.id_field]), number: row[resource.title_field], tab: resource.related.find((list) => list.kind === 'many').label }
  }, API)
  if (!relationRecord?.number) throw new Error('No record with a latest panel and a many tab: seed the demo\'s relations before running this.')
  return relationRecord
}

/**
 * The rich form records: a product (tabs and an aside on its wide form), the seeded Markdown
 * article with a struct, and a pending order without gift wrap (its click shows the gift message).
 */
const m19aRecords = new Map()
async function findM19aRecord(page, which) {
  if (m19aRecords.has(which)) return m19aRecords.get(which)
  const record = await page.evaluate(async ({ api, which }) => {
    const get = async (path) => (await fetch(`${api}${path}`, { headers: { 'X-Backroom-Identity': JSON.parse(document.getElementById('backroom-bootstrap').textContent).identity, Accept: 'application/json' } })).json()
    if (which === 'product') {
      const row = (await get('resources/products?per_page=1&count=false')).data?.[0]
      return row && { slug: 'products', id: String(row.id), number: row.name }
    }
    if (which === 'article') {
      const row = (await get('resources/articles?filter[slug][eq]=release-notes-0-1&count=false')).data?.[0]
      return row && { slug: 'articles', id: String(row.id), number: row.title }
    }
    const row = (await get('resources/orders?filter[status][eq]=pending&per_page=50&count=false')).data?.find((order) => order.gift === false)
    return row && { slug: 'orders', id: String(row.id), number: row.number }
  }, { api: API, which })
  if (!record?.number) throw new Error(`No ${which} record for the form steps: seed the demo (db:seed) before running this.`)
  m19aRecords.set(which, record)
  return record
}

/** The scripted step, and the layout shifts after it that weren't the user's (none may be). */
async function stepShifts(page, route) {
  await page.evaluate(() => window.__clsReset())
  if (route.step.tab) await page.locator(`main [role=tab]:has-text("${tr(route.step.tab)}")`).first().click()
  if (route.step.check) await page.locator(`form label:has(span:text-is("${tr(route.step.check)}")) input[type=checkbox]`).first().click()
  // A filter's refetch lands after the input window, so its data must not move anything.
  if (route.step.filter) await page.locator(`[data-board-filters] select[aria-label="${tr(route.step.filter[0])}"]`).selectOption(route.step.filter[1])
  await page.waitForTimeout(route.step.filter ? 1500 : 500)
  const { entries } = await measure(page)
  return entries.filter((entry) => !entry.recent)
}

/** The record a row route opens: an article with pending approvals, or a record with relations. */
async function rowRecord(page, route) {
  if (route.row === 'relations') return findRelationRecord(page)
  if (String(route.row).startsWith('m19a:')) return findM19aRecord(page, route.row.slice(5))
  const record = await findPendingRecord(page)
  return { ...record, slug: 'articles' }
}

/** Clicks a sidebar link; below `lg` the sidebar is a drawer, opened from the menu button first. */
async function clickNav(page, label) {
  const menu = page.locator(`button[aria-label="${tr('Open menu')}"]`)
  if (await menu.isVisible()) await menu.click()
  await page.locator(`aside nav a:has-text("${tr(label)}")`).locator('visible=true').first().click()
}

/** The products a blocker run and the measured live run rescrape (disjoint; `per_page` 50 holds both). */
const BLOCKER_TARGETS = 10
const LIVE_TARGETS = 40
/** How long a live run may take to end once its page is open. */
const LIVE_TIMEOUT_MS = 60_000

/**
 * The live run the run page is measured on: the warm pass's run, which the fast pass
 * replays (its recorded active list holds it). Started fresh for each width and mode.
 */
let liveRun = null
function findLiveRun() {
  if (!liveRun) throw new Error('No live run was started for this width.')
  return liveRun
}

/**
 * Queues the demo's `rescrape` twice: a blocker, then the run to watch, which the one worker takes
 * only after the blocker ends (so the page sees it queued first). Returns the watched run's id.
 */
async function startLiveRun(page) {
  const started = await page.evaluate(async ({ api, blocker, live }) => {
    const products = await (await fetch(`${api}resources/products?per_page=50&count=false`, { headers: { 'X-Backroom-Identity': JSON.parse(document.getElementById('backroom-bootstrap').textContent).identity, Accept: 'application/json' } })).json()
    const ids = (products.data ?? []).map((row) => String(row.id))
    if (ids.length < blocker + live) return { error: `the demo lists ${ids.length} products; the live run needs ${blocker + live}` }
    const xsrf = decodeURIComponent(document.cookie.split('; ').find((part) => part.startsWith('XSRF-TOKEN='))?.split('=')[1] ?? '')
    const queue = async (targets) => {
      const reply = await fetch(api + 'resources/products/actions/rescrape', {
        method: 'POST',
        credentials: 'same-origin',
        headers: { 'X-Backroom-Identity': JSON.parse(document.getElementById('backroom-bootstrap').textContent).identity, Accept: 'application/json', 'Content-Type': 'application/json', 'X-XSRF-TOKEN': xsrf },
        body: JSON.stringify({ target_ids: targets, input: {} }),
      })
      const body = await reply.json()
      return reply.status === 202 && body.run_id ? { id: body.run_id } : { error: `HTTP ${reply.status} ${JSON.stringify(body).slice(0, 200)}` }
    }
    const first = await queue(ids.slice(0, blocker))
    const second = await queue(ids.slice(blocker, blocker + live))
    return first.id && second.id ? { run: second.id } : { error: `rescrape didn't queue: ${first.error ?? 'ok'}; ${second.error ?? 'ok'}` }
  }, { api: API, blocker: BLOCKER_TARGETS, live: LIVE_TARGETS })
  if (started.error) throw new Error(`No live run: ${started.error} (the demo needs its queued \`rescrape\` and a queue worker).`)
  return started.run
}

/**
 * Every reply the page was given for run `id`'s own reads (its page's and its completion
 * watcher's), in order: the run's status and progress. The page must go through `delayed`.
 */
function observeRun(page, id) {
  const seen = []
  const path = `${API}runs/${encodeURIComponent(id)}`
  observers.set(page, (replied, body) => {
    if (replied !== path) return
    try {
      const run = JSON.parse(body.toString('utf8')).data
      if (run?.status) seen.push({ status: run.status, progress: JSON.stringify(run.progress) })
    } catch {
      // Not a run (an error envelope): nothing to watch.
    }
  })
  return seen
}

/** Waits until the page has seen its run end (or `LIVE_TIMEOUT_MS` passes), then for that paint. */
async function untilEnded(page, seen) {
  const begin = Date.now()
  while (!seen.some((reply) => !['queued', 'running'].includes(reply.status)) && Date.now() - begin < LIVE_TIMEOUT_MS) await page.waitForTimeout(100)
  await page.waitForTimeout(300)
}

/** The run page's rendered samples (`window.__runShown`) from index `from` on. */
function shownSince(page, from = 0) {
  return page.evaluate((index) => window.__runShown.slice(index), from)
}

/** How many times the rendered progress changed between two samples that both show Running. */
function runningChanges(shown) {
  return shown.filter((sample, index) => index > 0 && sample.status === tr('Running') && shown[index - 1].status === tr('Running') && sample.progress !== shown[index - 1].progress).length
}

/**
 * What a live-run window must have seen (none of it is a pass): `queued → running → succeeded` on a
 * cold page; on the warm return, `running → succeeded` (still `queued` at first is fine); and, in
 * what the page rendered (`shown`), at least one progress change while it showed Running. The
 * problems found, or none.
 */
function liveProblems(seen, shown, { cold }) {
  const statuses = seen.map((reply) => reply.status).filter((status, index, all) => index === 0 || all[index - 1] !== status)
  const path = statuses.join(' → ')
  const allowed = cold ? ['queued → running → succeeded'] : ['running → succeeded', 'queued → running → succeeded']
  const problems = []
  if (!allowed.includes(path)) problems.push(`the run page saw ${path || 'no reply'}, not ${allowed.join(' or ')}`)
  if (runningChanges(shown) === 0) problems.push(`the run page rendered no progress change while it showed Running (it rendered ${rendered(shown)})`)
  if (problems.length) problems.push('(is a worker running beside the server, with DEMO_SCRAPE_MS=400?)')
  return problems
}

/** The replies a live-run window saw, for the log: `queued 0/40 ×3 → running 10/40 (1 failed) → …`. */
function replies(seen) {
  const words = seen.map(({ status, progress }) => {
    const { total, done, failed } = JSON.parse(progress)
    return `${status} ${done}/${total ?? '?'}${failed ? ` (${failed} failed)` : ''}`
  })
  const runs = []
  for (const word of words) {
    if (runs.at(-1)?.word === word) runs.at(-1).count += 1
    else runs.push({ word, count: 1 })
  }
  return runs.map(({ word, count }) => (count > 1 ? `${word} ×${count}` : word)).join(' → ') || 'no reply'
}

/** What a live-run window rendered, for the log: `Queued 0 of 40 → Running 10 of 40 → … → (gone)`. */
function rendered(shown) {
  return shown.map(({ status, progress }) => (status ? `${status} ${progress}` : '(gone)')).join(' → ') || 'nothing'
}

async function enter(page, route, { beforeClick } = {}) {
  if (route.header) {
    // The header's run indicator opens the active runs; the live run is entered by its row link.
    const run = route.run ? findLiveRun() : null
    if (!run) await beforeClick?.()
    await page.locator('[data-header-slot="runs"] a').click()
    if (run) {
      const link = page.locator(`main tbody tr a[href$="/runs/${encodeURIComponent(run)}"]`).first()
      await link.waitFor()
      await beforeClick?.()
      await link.click()
    }
    return
  }
  if (!route.row) await beforeClick?.()
  await clickNav(page, route.link)
  if (route.row) {
    // The record is entered by its row link in its list, found by its title.
    const order = await rowRecord(page, route)
    await page.fill(`input[aria-label="${CATALOG?.strings?.['list.search'] ?? EN.strings['list.search']}"]`, order.number)
    const link = page.locator(`main tbody tr a[href$="/resources/${order.slug}/records/${encodeURIComponent(order.id)}"]`).first()
    await link.waitFor()
    if (route.tab) {
      // The many tab is entered from its record, by the tab.
      await link.click()
      const tab = page.locator(`[role=tab]:has-text("${tr(order.tab)}")`).first()
      await tab.waitFor()
      await beforeClick?.()
      await tab.click()
    } else if (route.edit) {
      // The edit form is entered from its record, by the Edit link.
      await link.click()
      const edit = page.locator(`main [data-record-header] button:has-text("${tr('Edit')}"), main button:text-is("${tr('Edit')}")`).first()
      await edit.waitFor()
      await beforeClick?.()
      await edit.click()
    } else {
      await beforeClick?.()
      await link.click()
    }
  }
}

async function measure(page) {
  return page.evaluate(() => ({ sum: window.__cls.sum, entries: window.__cls.entries, pending: window.__cls.pending, stale: window.__cls.stale, where: [window.__cls.pendingWhere, window.__cls.staleWhere].filter(Boolean).join('; ') }))
}

/**
 * The markers since the last reset, each with the duration of the request that drove it (`own`, or
 * `null`): of the requests to its region's exact paths, the last one to start before the marker.
 */
async function markersWithReplies(page) {
  return page.evaluate((api) => {
    const replies = performance
      .getEntriesByType('resource')
      .filter((entry) => entry.name.includes(api) && entry.startTime >= window.__cls.since)
      .map((entry) => ({ path: new URL(entry.name).pathname.split(api)[1], name: entry.name.split(api)[1], start: entry.startTime, ms: entry.duration }))
    return window.__cls.markers.map((marker) => {
      const shownAt = window.__cls.since + marker.at
      const driver = replies.filter((reply) => marker.paths.includes(reply.path) && reply.start <= shownAt).sort((a, b) => b.start - a.start)[0]
      return { ...marker, own: driver ? driver.ms : null, replies: driver ? `${driver.name} ${Math.round(driver.ms)}ms` : `none of ${marker.paths.join(', ') || 'no paths'}` }
    })
  }, API)
}

/** One fast-pass sample of `route`: its CLS, and its failures, inconclusive markers and replay-overhead markers. */
async function fastSample(context, recorded, route) {
  const fast = await context.newPage()
  await replayed(fast, recorded)
  await fast.goto(`${BASE}/admin`)
  await fast.waitForTimeout(300)
  await enter(fast, route)
  await fast.waitForTimeout(300)
  await enter(fast, awayFrom(route))
  await fast.waitForTimeout(300)
  await enter(fast, route, {
    beforeClick: () =>
      fast.evaluate(() => {
        window.__clsReset()
        performance.clearMarks()
      }),
  })
  await fast.waitForTimeout(400)
  const result = await measure(fast)
  const gates = await gateDurations(fast)
  const markers = await markersWithReplies(fast)
  await closePage(fast)
  const sample = { sum: result.sum, failures: [], inconclusive: [], overhead: [] }
  // Every in-app arrival on a new pathname records its gate marks. A tab route's window opens at the
  // tab's click, which only changes `?tab=` on the record's pathname, so it has none to record.
  if (!gates.length && !route.tab) sample.failures.push('no gate marks were recorded')
  if (result.sum > 0) sample.failures.push(`CLS ${result.sum.toFixed(3)}`)
  for (const gate of gates) if (gate.ms > 50) sample.failures.push(`gate ${gate.id} took ${gate.ms.toFixed(0)} ms`)
  for (const marker of markers) {
    const what = `the ${marker.kind === 'stale' ? 'stale look' : 'placeholder'} in ${marker.region} at ${marker.at} ms`
    if (marker.own === null) sample.failures.push(`${what}, with no request of its own (${marker.replies})`)
    else if (marker.own < 40) sample.failures.push(`${what}; its own reply: ${marker.replies}`)
    else if (marker.own < 50) sample.inconclusive.push(`${what}; its own reply: ${marker.replies}`)
    else sample.overhead.push(`${what}; its own replayed reply took ${Math.round(marker.own)} ms: ${marker.replies}`)
  }
  return sample
}

/** Gate durations of the last navigation, from the router's User Timing marks. */
async function gateDurations(page) {
  return page.evaluate(() => {
    const marks = performance.getEntriesByType('mark').filter((mark) => mark.name.startsWith('backroom:gate:'))
    const byId = new Map()
    for (const mark of marks) {
      const [, , id, edge] = mark.name.split(':')
      byId.set(id, { ...(byId.get(id) ?? {}), [edge]: mark.startTime })
    }
    return [...byId.entries()].filter(([, value]) => value.start !== undefined && value.end !== undefined).map(([id, value]) => ({ id, ms: value.end - value.start }))
  })
}

// ── The transition checks ────────────────────────────────────────────────────────────────────────

/** Every API reply delayed by `delayOf(url)` ms (the schema never). */
async function withLatency(page, delayOf) {
  await page.route(`**${API}**`, async (route) => {
    const url = route.request().url()
    const ms = url.includes(`${API}schema`) ? 0 : delayOf(url)
    if (ms) await new Promise((resolve) => setTimeout(resolve, ms))
    try {
      await route.continue()
    } catch (error) {
      if (!page.isClosed()) throw error
    }
  })
}

/** A GET of the API from inside the page, as the SPA sends it. */
function apiGet(page, path) {
  return page.evaluate(async ({ api, path }) => {
    const reply = await fetch(`${api}${path}`, { headers: { 'X-Backroom-Identity': JSON.parse(document.getElementById('backroom-bootstrap').textContent).identity, Accept: 'application/json' } })
    return reply.json()
  }, { api: API, path })
}

/** An in-app navigation to `path` (the router's own history entry), keeping the SPA's memory. */
function navigateInApp(page, path) {
  return page.evaluate((path) => {
    history.pushState({ backroomIndex: history.length + 1000 }, '', path)
    dispatchEvent(new PopStateEvent('popstate', { state: history.state }))
  }, path)
}

/**
 * Records the box of the tab card (the record's tab panel's first child) every frame until it has
 * no placeholder for `quiet` ms, or `limit` ms pass: `{ placeholder, final }` heights (the last
 * frame with a placeholder in the card, and the last frame), or `null` when no placeholder showed.
 */
function tabCardHeights(page, { quiet = 600, limit = 6000 } = {}) {
  return page.evaluate(({ quiet, limit }) => new Promise((resolve) => {
    const started = performance.now()
    let placeholder = null
    let final = null
    let settledAt = null
    const frame = () => {
      // The card after the tab bar (inside its tab panel, when it has one).
      let card = document.querySelector('main [role=tablist]')?.parentElement?.nextElementSibling
      if (card?.hasAttribute('data-tab-panel')) card = card.firstElementChild
      const now = performance.now()
      if (card) {
        const height = Math.round(card.getBoundingClientRect().height)
        const pending = card.querySelector('[data-pending]') !== null
        if (pending) {
          placeholder = height
          settledAt = null
        } else if (placeholder !== null) settledAt ??= now
        final = height
      }
      if (now - started > limit || (settledAt !== null && now - settledAt > quiet)) resolve(placeholder === null ? null : { placeholder, final })
      else requestAnimationFrame(frame)
    }
    requestAnimationFrame(frame)
  }), { quiet, limit })
}

/** An order whose Notes tab is empty, and that tab's label and key. */
let emptyNotesOrder = null
async function findEmptyNotesOrder(page) {
  if (emptyNotesOrder) return emptyNotesOrder
  const schema = await apiGet(page, 'schema')
  const orders = schema.resources.find((resource) => resource.slug === 'orders')
  const notes = (orders?.related ?? []).find((list) => list.resource === 'notes' && list.tab)
  if (!notes) throw new Error('The demo\'s orders have no Notes tab.')
  const rows = (await apiGet(page, 'resources/orders?per_page=50&count=false')).data ?? []
  for (const row of rows) {
    const tab = await apiGet(page, `resources/orders/${encodeURIComponent(row.id)}/tabs/${encodeURIComponent(notes.tab)}?per_page=1`)
    if ((tab.data ?? []).length === 0) {
      emptyNotesOrder = { id: String(row.id), label: notes.label, key: notes.key }
      return emptyNotesOrder
    }
  }
  throw new Error('No order with an empty Notes tab in the first 50.')
}

/**
 * An empty list searched again (`type`) or switched to another view (`view`): no layout shift,
 * and the empty state stays on screen while the next query loads.
 */
async function emptyListChange(context, width, how) {
  const name = how === 'type' ? 'empty list, typed again' : 'empty list, view tab'
  // The empty state of a search, by its help line.
  const help = CATALOG?.strings?.['list.none_match_help'] ?? EN.strings['list.none_match_help']
  const page = await context.newPage()
  await withLatency(page, () => 300)
  const settled = tracker(page)
  await page.goto(`${BASE}/admin/resources/refund-requests`)
  const search = page.locator(`input[aria-label="${tr('Search')}"]`)
  await search.waitFor()
  await settled()
  await search.fill('zzqxv')
  await page.locator(`main p:text-is("${help}")`).waitFor()
  await settled()
  settled.open()
  await page.evaluate(() => window.__clsReset())
  if (how === 'type') await search.press('k')
  else await page.locator('main [role=tablist] [role=tab][aria-selected=false]').first().click()
  // Mid-flight (the search's 250 ms pause for typing, then the 300 ms reply): sampled every frame.
  const kept = await page.evaluate((help) => new Promise((resolve) => {
    const samples = []
    const started = performance.now()
    const frame = () => {
      samples.push([...document.querySelectorAll('main p')].some((line) => line.textContent === help))
      if (performance.now() - started < 900) requestAnimationFrame(frame)
      else resolve(samples.every(Boolean))
    }
    requestAnimationFrame(frame)
  }), help)
  await settled()
  const result = await measure(page)
  results.push({ width, route: name, mode: 'trans', sum: result.sum })
  if (result.sum > 0) failures.push(`${name} @${width}: CLS ${result.sum.toFixed(3)} ${JSON.stringify(result.entries)}`)
  if (!kept) failures.push(`${name} @${width}: the empty state left the screen while the next query loaded`)
  if (!result.stale) failures.push(`${name} @${width}: the stale look never showed, so loading wasn't exercised`)
  await closePage(page)
}

/** Orders → Next with 150 ms of latency: the previous rows keep every ↗ link icon mid-flight. */
async function ordersNext(context, width) {
  const page = await context.newPage()
  await withLatency(page, (url) => (url.includes(`${API}resources/orders?`) ? 150 : 0))
  const settled = tracker(page)
  await page.goto(`${BASE}/admin/resources/orders`)
  await page.waitForSelector('main tbody[data-swap] tr')
  await settled()
  const seen = await page.evaluate(() => new Promise((resolve) => {
    const icons = () => document.querySelectorAll('main tbody[data-swap] a[aria-label] svg').length
    const before = icons()
    const first = document.querySelector('main tbody[data-swap] tr')?.textContent
    document.querySelector('button[aria-label="Next page"]').click()
    const mid = []
    const started = performance.now()
    const frame = () => {
      const body = document.querySelector('main tbody[data-swap]')
      if (body?.querySelector('tr')?.textContent === first) mid.push({ icons: icons(), inert: body.hasAttribute('inert') })
      if (performance.now() - started < 600) requestAnimationFrame(frame)
      else resolve({ before, mid })
    }
    requestAnimationFrame(frame)
  }))
  results.push({ width, route: 'orders next', mode: 'trans', sum: 0 })
  if (seen.before === 0) failures.push(`orders next @${width}: no ↗ link icon on the first page, so nothing was checked`)
  if (!seen.mid.some((sample) => sample.inert)) failures.push(`orders next @${width}: the previous rows were never seen in flight`)
  for (const sample of seen.mid) {
    if (sample.icons !== seen.before) {
      failures.push(`orders next @${width}: ${sample.icons} ↗ icons mid-flight, ${seen.before} before the click`)
      break
    }
  }
  await closePage(page)
}

/** A record's Activity tab, cold and after the audit page: its placeholder is within 32 px of what lands. */
async function activityTab(context, width) {
  const record = `${BASE}/admin/resources/system-health/records/uptime?tab=activity`
  for (const after of [null, '/admin/audit']) {
    const name = after ? 'activity after audit' : 'activity cold'
    const page = await context.newPage()
    await withLatency(page, (url) => (url.includes(`${API}audit`) ? 300 : 0))
    const settled = tracker(page)
    if (after) {
      await page.goto(`${BASE}${after}`)
      await settled()
      await navigateInApp(page, record.slice(BASE.length))
    } else await page.goto(record)
    const heights = await tabCardHeights(page)
    results.push({ width, route: name, mode: 'trans', sum: 0 })
    if (!heights) failures.push(`${name} @${width}: no placeholder was ever shown, so loading wasn't exercised`)
    else if (Math.abs(heights.final - heights.placeholder) > 32) failures.push(`${name} @${width}: the placeholder was ${heights.placeholder} px, what landed ${heights.final} px`)
    await closePage(page)
  }
}

/** An order's empty Notes tab: its placeholder is within 32 px of the empty state. */
async function emptyRelatedTab(context, width) {
  const page = await context.newPage()
  await withLatency(page, (url) => (url.includes('/tabs/') ? 300 : 0))
  const settled = tracker(page)
  await page.goto(`${BASE}/admin`)
  const order = await findEmptyNotesOrder(page)
  await page.goto(`${BASE}/admin/resources/orders/records/${encodeURIComponent(order.id)}`)
  await page.waitForSelector('main [role=tab]')
  await settled()
  await page.locator(`main [role=tab]:has-text("${tr(order.label)}")`).first().click()
  const heights = await tabCardHeights(page)
  results.push({ width, route: 'empty related tab', mode: 'trans', sum: 0 })
  if (!heights) failures.push(`empty related tab @${width}: no placeholder was ever shown, so loading wasn't exercised`)
  else if (Math.abs(heights.final - heights.placeholder) > 32) failures.push(`empty related tab @${width}: the placeholder was ${heights.placeholder} px, the empty state ${heights.final} px`)
  await closePage(page)
}

/**
 * Details → Notes on a scrolled order: the scroll stays put while the tab loads. Scrolled just far
 * enough to keep the tab bar in view: a tab whose placeholder is shorter than the screen would
 * otherwise clamp that scroll back up the moment Details left.
 */
async function scrolledTabSwitch(context, width) {
  const page = await context.newPage()
  await withLatency(page, (url) => (url.includes('/tabs/') ? 300 : 0))
  const settled = tracker(page)
  await page.goto(`${BASE}/admin`)
  const order = await findEmptyNotesOrder(page)
  await page.goto(`${BASE}/admin/resources/orders/records/${encodeURIComponent(order.id)}`)
  await page.waitForSelector('main [role=tab]')
  await settled()
  const seen = await page.evaluate((label) => new Promise((resolve) => {
    const tabs = document.querySelector('main [role=tablist]')
    // Scrolled so the tab bar is just below the sticky header, with the details below it.
    const shell = parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--shell-top')) || 48
    window.scrollTo(0, tabs.getBoundingClientRect().top + window.scrollY - shell - 16)
    const start = window.scrollY
    const tab = [...tabs.querySelectorAll('[role=tab]')].find((candidate) => candidate.textContent.includes(label))
    requestAnimationFrame(() => {
      tab.click()
      const loading = []
      const started = performance.now()
      const frame = () => {
        // The tab's region: everything after the tab bar.
        const region = [...(tabs.parentElement?.parentElement?.children ?? [])].slice([...(tabs.parentElement?.parentElement?.children ?? [])].indexOf(tabs.parentElement) + 1)
        if (region.some((element) => element.matches('[data-pending]') || element.querySelector('[data-pending]'))) loading.push(window.scrollY)
        if (performance.now() - started < 1500) requestAnimationFrame(frame)
        else resolve({ start, loading })
      }
      requestAnimationFrame(frame)
    })
  }), order.label)
  results.push({ width, route: 'scrolled tab switch', mode: 'trans', sum: 0 })
  if (seen.start <= 0) failures.push(`scrolled tab switch @${width}: the record didn't scroll, so nothing was checked`)
  else if (!seen.loading.length) failures.push(`scrolled tab switch @${width}: the tab's placeholder never showed, so loading wasn't exercised`)
  else if (seen.loading.some((y) => y !== seen.start)) failures.push(`scrolled tab switch @${width}: the scroll moved from ${seen.start} to ${[...new Set(seen.loading)].join(', ')} while the tab loaded`)
  await closePage(page)
}

/** A string of the panel's own catalog, in the measured language. */
const uiText = (key) => CATALOG?.strings?.[key] ?? EN.strings[key]

/** The products list scrolled to its filter toolbar, settled; the toolbar's locator. */
async function productsToolbar(page) {
  const settled = tracker(page)
  await page.goto(`${BASE}/admin/resources/products`)
  const bar = page.locator(`main [role=toolbar][aria-label="${uiText('filter.filters')}"]`)
  await bar.waitFor()
  await settled()
  await bar.evaluate((node) => node.scrollIntoView({ block: 'center' }))
  await page.waitForTimeout(200)
  // Layout shifts from here on whose nodes are in the toolbar, or hold it (its row moving). The
  // list below changes with every filter, so only the toolbar's own row is judged.
  await bar.evaluate((toolbar) => {
    window.__toolbarShifts = []
    new PerformanceObserver((list) => {
      for (const entry of list.getEntries()) {
        for (const source of entry.sources || []) {
          const node = source.node?.nodeType === 1 ? source.node : source.node?.parentElement
          if (node && (toolbar.contains(node) || node.contains(toolbar))) {
            const box = (rect) => rect && [Math.round(rect.x), Math.round(rect.y), Math.round(rect.width), Math.round(rect.height)].join(',')
            window.__toolbarShifts.push(`${entry.value.toFixed(4)} ${node.tagName.toLowerCase()} "${(node.textContent || '').trim().slice(0, 30)}" ${box(source.previousRect)} → ${box(source.currentRect)}`)
          }
        }
      }
    }).observe({ type: 'layout-shift' })
  })
  return { bar, settled }
}

/** Whether the page scrolls sideways. */
const sideways = (page) => page.evaluate(() => document.documentElement.scrollWidth > document.documentElement.clientWidth)

/**
 * A phone adds three filters (a pinned toggle, a pinned choice in its bottom sheet, and a boolean
 * from the `+ Filter` sheet): the toolbar's row never shifts, `+ Filter` stays where it is, and the
 * page never scrolls sideways.
 */
async function filtersOnPhone(context, width) {
  const name = 'filters, phone'
  const page = await context.newPage()
  const { bar, settled } = await productsToolbar(page)
  const add = bar.locator(`button[aria-label="${uiText('filter.add')}"]`)
  const before = await add.boundingBox()
  const problems = []
  const check = async (step) => {
    await settled()
    if (await sideways(page)) problems.push(`the page scrolls sideways after ${step}`)
  }
  settled.open()
  await bar.locator('[data-pin=low_stock] button').click()
  await check('the pinned toggle')
  settled.open()
  await bar.locator('[data-pin=price_band] [data-trigger]').click()
  const sheet = page.locator('[role=dialog]:has([data-filter-panel])')
  await sheet.locator('[data-filter-panel] button[aria-pressed]').nth(1).click()
  await check('the pinned choice')
  settled.open()
  await add.click()
  // The menu's sheet, at its root (the menu) or a filter's level (its panel).
  const menu = page.locator('[role=dialog]:has([role=menu], [data-filter-panel])')
  await menu.getByRole('menuitem', { name: tr('On sale'), exact: true }).click()
  await menu.locator('[data-filter-panel] [data-segmented] button').first().click()
  if (await menu.isVisible()) await menu.locator(`button:has-text("${uiText('filter.done')}")`).last().click()
  await menu.waitFor({ state: 'detached' })
  await check('the menu\'s boolean')
  const active = await bar.locator('[data-filter] [data-values], [data-pin] button[aria-pressed=true]').count()
  if (active !== 3) problems.push(`${active} filters show, not 3`)
  const after = await add.boundingBox()
  if (Math.round(after.x) !== Math.round(before.x) || Math.round(after.y) !== Math.round(before.y)) problems.push(`+ Filter moved from ${Math.round(before.x)},${Math.round(before.y)} to ${Math.round(after.x)},${Math.round(after.y)}`)
  const shifts = await page.evaluate(() => window.__toolbarShifts)
  results.push({ width, route: name, mode: 'trans', sum: shifts.reduce((sum, line) => sum + Number(line.split(' ')[0]), 0) })
  if (shifts.length) problems.push(`the toolbar shifted: ${JSON.stringify(shifts)}`)
  for (const problem of problems) failures.push(`${name} @${width}: ${problem}`)
  await closePage(page)
}

/**
 * On a desktop, an open filter popover stays where it opened while the chip it belongs to widens
 * (values added to it), and with both pinned filters and a chip on, the pinned slots stay where
 * they were, on the search's row.
 */
async function filtersOnDesktop(context, width) {
  const name = 'filters, desktop'
  const page = await context.newPage()
  const { bar, settled } = await productsToolbar(page)
  const problems = []
  const pins = () => bar.locator('[data-pin]').evaluateAll((slots) => slots.map((slot) => ({ x: Math.round(slot.getBoundingClientRect().x), y: Math.round(slot.getBoundingClientRect().y) })))
  const before = await pins()
  const popover = page.locator('[role=dialog]:has([data-filter-panel])')
  const stays = async (where, act) => {
    const from = await popover.boundingBox()
    const chip = await bar.locator('[data-chip=supplier_id]').boundingBox()
    await act()
    await settled()
    const to = await popover.boundingBox()
    const wider = await bar.locator('[data-chip=supplier_id]').boundingBox()
    if (!from || !to) problems.push(`${where}: the popover closed`)
    else if (Math.round(from.x) !== Math.round(to.x) || Math.round(from.y) !== Math.round(to.y)) problems.push(`${where}: the popover moved from ${Math.round(from.x)},${Math.round(from.y)} to ${Math.round(to.x)},${Math.round(to.y)}`)
    if (chip && wider && wider.width <= chip.width) problems.push(`${where}: the chip didn't widen (${chip.width} → ${wider.width}), so nothing was tested`)
  }
  // From the menu: Supplier's checklist, its first value, then a second while the menu stays open.
  settled.open()
  await bar.locator(`button[aria-label="${uiText('filter.add')}"]`).click()
  await page.getByRole('menuitem', { name: tr('Supplier'), exact: true }).click()
  const boxes = popover.locator('input[type=checkbox]')
  await boxes.nth(0).waitFor()
  await boxes.nth(0).check()
  await settled()
  await stays('the menu', () => boxes.nth(1).check())
  await page.keyboard.press('Escape')
  await popover.waitFor({ state: 'detached' })
  // From the chip itself: a third value.
  await bar.locator('[data-chip=supplier_id] [data-values]').click()
  await boxes.nth(2).waitFor()
  await stays('the chip', () => boxes.nth(2).check())
  await page.keyboard.press('Escape')
  await popover.waitFor({ state: 'detached' })
  // Both pinned filters on.
  settled.open()
  await bar.locator('[data-pin=low_stock] button').click()
  await settled()
  await bar.locator('[data-pin=price_band] [data-trigger]').click()
  await popover.locator('button[aria-pressed]').first().click()
  await settled()
  // The pinned slots kept their row and the first its place (the second follows the first's text,
  // which an active toggle sets in medium weight), and the search, both slots and Columns share
  // the first row: chips wrap inside the toolbar, never pushing it under the search.
  const after = await pins()
  if (after[0].y !== before[0].y || after[0].x !== before[0].x || after[1].y !== before[1].y) problems.push(`the pinned slots moved: ${JSON.stringify(before)} → ${JSON.stringify(after)}`)
  const spread = await bar.evaluate((toolbar, label) => {
    const columns = toolbar.parentElement.querySelector(`button[aria-label="${label}"]`)
    const nodes = [toolbar.parentElement.firstElementChild, ...toolbar.querySelectorAll('[data-pin]'), columns]
    const middles = nodes.map((node) => node.getBoundingClientRect()).map((box) => Math.round(box.top + box.height / 2))
    return Math.max(...middles) - Math.min(...middles)
  }, uiText('list.columns'))
  if (spread > 4) problems.push(`the search, the pinned slots and Columns aren't one row: their middles are ${spread} px apart`)
  if (await sideways(page)) problems.push('the page scrolls sideways')
  // No CLS sum here: the toolbar's later items (+ Filter, Clear) move on as chips are added, as they must.
  console.log(`${name} @${width}: ${problems.length ? 'failed' : 'passed'}`)
  for (const problem of problems) failures.push(`${name} @${width}: ${problem}`)
  await closePage(page)
}

async function transitionChecks(context, width) {
  if (TRANSITIONS === 'filters') {
    if (width < 640) await filtersOnPhone(context, width)
    else if (width >= 1024) await filtersOnDesktop(context, width)
    return
  }
  await emptyListChange(context, width, 'type')
  await emptyListChange(context, width, 'view')
  await ordersNext(context, width)
  await activityTab(context, width)
  await emptyRelatedTab(context, width)
  await scrolledTabSwitch(context, width)
  if (width < 640) await filtersOnPhone(context, width)
  else if (width >= 1024) await filtersOnDesktop(context, width)
}

const results = []
/** What each live-run window saw, for the log. */
const live = []
const browser = await chromium.launch({ channel: CHANNEL, headless: process.env.HEADED !== '1' })
try {
  for (const width of WIDTHS) {
    const context = await browser.newContext({ viewport: { width, height: 900 } })
    await context.addInitScript(INIT)
    await login(context)
    const recorded = new Map()

    // A cold load whose catalog arrives 1,000 ms late still paints once, in the language.
    if (CATALOG) {
      const late = await context.newPage()
      await late.route('**/admin/lang/**', async (route) => {
        await new Promise((resolve) => setTimeout(resolve, 1000))
        await route.continue()
      })
      await delayed(late, recorded)
      const settled = tracker(late)
      await late.goto(`${BASE}/admin`)
      await settled()
      const result = await measure(late)
      results.push({ width, route: 'late catalog', mode: 'cold', sum: result.sum })
      if (result.sum > 0) failures.push(`late catalog @${width}: CLS ${result.sum.toFixed(3)} ${JSON.stringify(result.entries)}`)
      if ((await late.evaluate(() => document.documentElement.lang)) !== LOCALE) failures.push(`late catalog @${width}: <html lang> isn't ${LOCALE}`)
      for (const text of await englishShown(late)) failures.push(`late catalog @${width}: English shown in ${LOCALE}: ${JSON.stringify(text)}`)
      await closePage(late)
    }

    for (const route of MEASURED) {
      // Cold: a fresh page, so the session storage and the SPA cache are empty.
      const cold = await context.newPage()
      await delayed(cold, recorded)
      const settled = tracker(cold)
      let coldSeen = []
      if (route.edit) {
        await cold.goto(`${BASE}/admin`)
        const order = await rowRecord(cold, route)
        await cold.evaluate(() => window.__clsReset())
        settled.open()
        await cold.goto(`${BASE}/admin/resources/${order.slug}/records/${encodeURIComponent(order.id)}/edit`)
      } else if (route.row) {
        await cold.goto(`${BASE}/admin`)
        const order = await rowRecord(cold, route)
        await cold.goto(`${BASE}${route.path}?q=${encodeURIComponent(order.number)}`)
        const link = cold.locator(`main tbody tr a[href$="/resources/${order.slug}/records/${encodeURIComponent(order.id)}"]`).first()
        await link.waitFor()
        if (route.tab) {
          // The many tab is entered from its record, by the tab; the window opens at that click.
          await link.click()
          const tab = cold.locator(`[role=tab]:has-text("${tr(order.tab)}")`).first()
          await tab.waitFor()
          await cold.evaluate(() => window.__clsReset())
          settled.open()
          await tab.click()
        } else {
          await cold.evaluate(() => window.__clsReset())
          settled.open()
          await link.click()
        }
      } else if (route.run) {
        // A fresh run: its page is open from before it starts until after it ends.
        await cold.goto(`${BASE}/admin`)
        const run = await startLiveRun(cold)
        coldSeen = observeRun(cold, run)
        await cold.goto(`${BASE}${route.path}/${encodeURIComponent(run)}`)
      } else {
        await cold.goto(`${BASE}${route.path}`)
      }
      await settled()
      if (route.run) {
        await untilEnded(cold, coldSeen)
        const shown = await shownSince(cold)
        for (const problem of liveProblems(coldSeen, shown, { cold: true })) failures.push(`cold ${route.name} @${width}: ${problem}`)
        if (!(await cold.locator('main').textContent())?.includes(tr('Succeeded'))) failures.push(`cold ${route.name} @${width}: the page doesn't show the run succeeded`)
        live.push(`cold ${width}: ${replies(coldSeen)}\n  rendered: ${rendered(shown)}`)
      }
      const coldResult = await measure(cold)
      for (const text of await englishShown(cold)) failures.push(`cold ${route.name} @${width}: English shown in ${LOCALE}: ${JSON.stringify(text)}`)
      results.push({ width, route: route.name, mode: 'cold', sum: coldResult.sum })
      if (coldResult.sum > 0) failures.push(`cold ${route.name} @${width}: CLS ${coldResult.sum.toFixed(3)} ${JSON.stringify(coldResult.entries)}`)
      if (!coldResult.pending) failures.push(`cold ${route.name} @${width}: no placeholder was ever shown, so loading wasn't exercised`)
      if (route.step) {
        const unprompted = await stepShifts(cold, route)
        results.push({ width, route: `${route.name} step`, mode: 'cold', sum: unprompted.reduce((sum, entry) => sum + entry.value, 0) })
        if (unprompted.length) failures.push(`cold ${route.name} @${width}: shifts after the step without recent input ${JSON.stringify(unprompted)}`)
      }
      await closePage(cold)

      // Warm: a first visit, a departure, and an in-app return.
      const warm = await context.newPage()
      await delayed(warm, recorded)
      const waitWarm = tracker(warm)
      await warm.goto(`${BASE}/admin`)
      let warmSeen = []
      let windowFrom = 0
      let shownFrom = 0
      if (route.run) {
        // Another fresh run, live across the first visit, the departure and the return.
        liveRun = await startLiveRun(warm)
        warmSeen = observeRun(warm, liveRun)
      }
      await waitWarm()
      await enter(warm, route)
      await waitWarm()
      const away = awayFrom(route)
      await enter(warm, away)
      await waitWarm()
      // The window opens at the return's click (for the record, at its row link's click).
      await enter(warm, route, {
        beforeClick: async () => {
          await warm.evaluate(() => window.__clsReset())
          waitWarm.open()
          windowFrom = warmSeen.length
          if (route.run) shownFrom = await warm.evaluate(() => window.__runShown.length)
        },
      })
      await waitWarm()
      if (route.run) {
        await untilEnded(warm, warmSeen)
        const watched = warmSeen.slice(windowFrom)
        const shown = await shownSince(warm, shownFrom)
        for (const problem of liveProblems(watched, shown, { cold: false })) failures.push(`warm ${route.name} @${width}: ${problem}`)
        live.push(`warm ${width}: ${replies(watched)}\n  rendered: ${rendered(shown)}`)
      }
      const warmResult = await measure(warm)
      for (const text of await englishShown(warm)) failures.push(`warm ${route.name} @${width}: English shown in ${LOCALE}: ${JSON.stringify(text)}`)
      results.push({ width, route: route.name, mode: 'warm', sum: warmResult.sum })
      if (warmResult.sum > 0) failures.push(`warm ${route.name} @${width}: CLS ${warmResult.sum.toFixed(3)} ${JSON.stringify(warmResult.entries)}`)
      if (route.step) {
        const unprompted = await stepShifts(warm, route)
        results.push({ width, route: `${route.name} step`, mode: 'warm', sum: unprompted.reduce((sum, entry) => sum + entry.value, 0) })
        if (unprompted.length) failures.push(`warm ${route.name} @${width}: shifts after the step without recent input ${JSON.stringify(unprompted)}`)
      }
      await closePage(warm)
    }

    // The fast pass: the warm procedure again over the recorded responses. An inconclusive sample
    // (a marker whose own reply took 40 to 50 ms) runs again; one that stays inconclusive fails.
    for (const route of MEASURED) {
      let sample
      let attempts = 0
      do {
        sample = await fastSample(context, recorded, route)
        attempts += 1
      } while (sample.inconclusive.length && !sample.failures.length && attempts < FAST_ATTEMPTS)
      results.push({ width, route: route.name, mode: 'fast', sum: sample.sum, attempts })
      const at = `fast ${route.name} @${width}`
      for (const failure of sample.failures) failures.push(`${at}: ${failure}`)
      for (const marker of sample.inconclusive) failures.push(`${at}: still inconclusive after ${attempts} samples: ${marker}`)
      for (const marker of sample.overhead) replayOverhead.push(`${at}: ${marker}`)
    }

    if (TRANSITIONS !== '0') await transitionChecks(context, width)

    // The chart live region updates on ArrowRight on the dashboard's line chart.
    if (width === 1280 && TRANSITIONS !== 'only' && TRANSITIONS !== 'filters') {
      const page = await context.newPage()
      await page.goto(`${BASE}/admin`)
      await page.waitForSelector('[data-shape=chart] svg.ts-chart')
      const chart = page.locator('[data-shape=chart] svg.ts-chart').first()
      const live = page.locator('[data-shape=chart] .chart-view [role=status]').first()
      await chart.focus()
      const first = (await live.textContent())?.trim() ?? ''
      await page.keyboard.press('ArrowRight')
      await page.waitForTimeout(100)
      const next = (await live.textContent())?.trim() ?? ''
      if (!next || next === first) failures.push(`the chart live region did not change on ArrowRight (${JSON.stringify(first)} → ${JSON.stringify(next)})`)
      await page.close()
    }
    await context.close()
  }
} finally {
  await browser.close()
}

for (const result of results) console.log(`${result.mode.padEnd(5)} ${String(result.width).padStart(4)} ${result.route.padEnd(14)} CLS ${result.sum.toFixed(3)}${result.attempts > 1 ? ` (${result.attempts} samples)` : ''}`)
if (live.length) console.log(`\nThe live run page saw (status done/total, in order):\n${live.join('\n')}`)
if (replayOverhead.length) console.log(`\n${replayOverhead.length} fast-pass marker(s) whose own replayed reply took 50 ms or more (shown as specified):\n${replayOverhead.join('\n')}`)
if (failures.length) {
  console.error(`\n${failures.length} failure(s):\n${failures.join('\n')}`)
  process.exit(1)
}
console.log('\nAll routes, widths, and modes: CLS 0.000.')
