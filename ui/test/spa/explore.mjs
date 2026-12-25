// SPA tests: the Explore tab of a resource's list (pickers, URL, the result card, refusals).
import assert from 'node:assert/strict'
import { FixedResizeObserver, incidental, isCount, mount, shellRead, sleep, test } from './harness.mjs'
import { actionEntry, addFilter, cacheApi, chartData, choose, field, filterPanel, isRows, listPage, m8Manifest, panelButton, popTo, press, rows3, waitFor, withAction } from './fixtures.mjs'

/** What the server lists for an admin: count and the id's sums and bounds, five dimensions (one enum too wide to split). */
const EXPLORE = {
  measures: ['count', 'sum:id', 'avg:id', 'min:id', 'max:id', 'count_distinct:title'],
  dimensions: [
    { field: 'title', kind: 'text', split: true },
    { field: 'status', kind: 'enum', split: true },
    { field: 'grade', kind: 'enum' },
    { field: 'published_at', kind: 'date', hourly: true },
    { field: 'launch_on', kind: 'date' },
  ],
  units: ['hour', 'day', 'week', 'month'],
  ranges: ['today', '7d', '30d', '90d', 'all'],
}

const exploreManifest = (explore = EXPLORE) => {
  const schema = m8Manifest({ abilities: explore ? { explore } : {} })
  schema.resources[0].fields.push(
    field('grade', { type: 'string', enum: ['a', 'b'] }, { kind: 'enum', filterable: true }),
    field('launch_on', { type: ['string', 'null'], format: 'date' }, { kind: 'date', filterable: true }),
  )
  return schema
}

/** An aggregate reply as the server sends it: a metric item without a metric, with its table. */
const aggregate = (data = chartData({ with_table: true })) => ({
  body: {
    data: {
      id: 'aggregate:articles', kind: 'metric', title: 'Number of articles', resource: 'articles', metric: null, range: '30d', ranges: [],
      period: { start: '2026-11-11', end: '2026-12-10', timezone: 'UTC' }, computed_at: '2026-12-10T10:00:00Z', cached: false, data,
    },
  },
})
const refusal = (status, code, message, headers = {}) => ({ status, headers, body: { error: { code, message } } })

const isAggregate = (path) => path.split('?')[0] === '/resources/articles/aggregate'
const aggregates = (app) => app.calls.filter((call) => call.method === 'GET' && isAggregate(call.path)).map((call) => call.path)
const search = (app) => decodeURIComponent(app.dom.window.location.search)
const picker = (app, label) => app.$$('[data-explore] label').find((candidate) => candidate.firstChild?.textContent === label)?.querySelector('select, input')
const options = (select) => [...select.querySelectorAll('option')].map((option) => option.value)
const tab = (app, name) => app.$$('[role=tablist][aria-label="Show as"] [role=tab]').find((candidate) => candidate.textContent === name)
const result = (app) => app.$('[data-explore] [aria-live=polite]')

/** The list's rows and count, and `answer` for the aggregate. */
const api = (answer = () => aggregate()) => (method, path) => {
  if (isCount(path) || shellRead(method, path)) return incidental(method, path)
  if (isAggregate(path)) return answer(path)
  if (isRows(path)) return listPage(rows3())
  return incidental(method, path)
}

test('without abilities.explore there is no Explore tab, and ?explore=1 shows the list', async () => {
  const app = await mount('/resources/articles?explore=1', exploreManifest(null), api())
  assert.ok(app.$('[role=tablist][aria-label="Show as"]') === null, 'no List | Explore control')
  assert.ok(app.$('[data-explore]') === null, 'no Explore card')
  assert.ok(app.$$('tbody td').some((cell) => cell.textContent === 'First'), 'the rows')
  assert.deepEqual(aggregates(app), [])
})

test('the pickers write the URL, the URL sets the pickers, and a reload restores them', async () => {
  const app = await mount('/resources/articles', exploreManifest(), api())
  assert.equal(tab(app, 'List').getAttribute('aria-selected'), 'true')
  await app.click(tab(app, 'Explore'))
  // A fresh tab counts by the first date, daily over 30 days.
  assert.equal(search(app), '?explore=1')
  assert.deepEqual(aggregates(app), ['/resources/articles/aggregate?measure=count&by=published_at%3Aday&range=30d'])
  assert.equal(picker(app, 'Measure').value, 'count')
  assert.equal(picker(app, 'Date').value, 'published_at')

  await choose(app, picker(app, 'Measure'), 'sum:id')
  await choose(app, picker(app, 'Group by'), 'status')
  await choose(app, picker(app, 'Unit'), 'week')
  assert.equal(search(app), '?explore=1&measure=sum:id&by=published_at:week&by=status&range=30d')
  await sleep(450)
  // The pickers settle before one request goes out.
  assert.deepEqual(aggregates(app).slice(1), ['/resources/articles/aggregate?measure=sum%3Aid&by=published_at%3Aweek&by=status&range=30d'])

  const reloaded = await mount('/resources/articles?explore=1&measure=sum:id&by=published_at:week&by=status&range=90d', exploreManifest(), api())
  assert.equal(tab(reloaded, 'Explore').getAttribute('aria-selected'), 'true')
  assert.deepEqual(
    ['Measure', 'Date', 'Unit', 'Group by', 'Range'].map((label) => picker(reloaded, label).value),
    ['sum:id', 'published_at', 'week', 'status', '90d'],
  )
  assert.deepEqual(aggregates(reloaded), ['/resources/articles/aggregate?measure=sum%3Aid&by=published_at%3Aweek&by=status&range=90d'])
})

test('filters, view, search and trash carry across List and Explore', async () => {
  const app = await mount('/resources/articles?view=recent&q=hi&filter[status][eq]=draft&trashed=only&sort=title', exploreManifest(), api())
  await app.click(tab(app, 'Explore'))
  assert.equal(search(app), '?view=recent&q=hi&filter[status][eq]=draft&trashed=only&explore=1')
  assert.equal(aggregates(app).at(-1), '/resources/articles/aggregate?view=recent&q=hi&filter%5Bstatus%5D%5Beq%5D=draft&trashed=only&measure=count&by=published_at%3Aday&range=30d')
  assert.equal(app.$('[data-explore] input[aria-label="Search"]').value, 'hi')

  // A picker keeps the list's part, and the list's controls keep Explore's.
  await choose(app, picker(app, 'Group by'), 'title')
  await app.type(app.$('[data-explore] input[aria-label="Search"]'), 'ho')
  // The search settles, then the request does.
  await sleep(900)
  assert.equal(search(app), '?view=recent&q=ho&filter[status][eq]=draft&trashed=only&explore=1&measure=count&by=published_at:day&by=title&range=30d')
  assert.equal(aggregates(app).at(-1), '/resources/articles/aggregate?view=recent&q=ho&filter%5Bstatus%5D%5Beq%5D=draft&trashed=only&measure=count&by=published_at%3Aday&by=title&range=30d')

  await app.click(tab(app, 'List'))
  assert.equal(search(app), '?view=recent&q=ho&filter[status][eq]=draft&trashed=only')
  assert.ok(app.$('[data-explore]') === null)
})

test('a filter changed while exploring keeps the Explore tab and its pickers', async () => {
  const app = await mount('/resources/articles?filter[status][eq]=draft&explore=1&measure=count&by=published_at:week&range=90d', exploreManifest(), api())
  await addFilter(app, 'grade')
  await app.click([...filterPanel(app).querySelectorAll('label')].find((label) => label.textContent.trim() === 'A').querySelector('input'))
  assert.equal(search(app), '?filter[status][eq]=draft&filter[grade][in]=a&explore=1&measure=count&by=published_at:week&range=90d', 'a panel pick keeps Explore')
  await press(app, 'Escape')
  await app.click(app.$('button[aria-label="Remove filter status"]'))
  assert.equal(search(app), '?filter[grade][in]=a&explore=1&measure=count&by=published_at:week&range=90d', 'a removed chip keeps Explore')
  assert.ok(app.$('[data-explore]'), 'still on the Explore tab')
  // The request follows once Explore's pause after a change has passed.
  await sleep(500)
  assert.equal(aggregates(app).at(-1), '/resources/articles/aggregate?filter%5Bgrade%5D%5Bin%5D=a&measure=count&by=published_at%3Aweek&range=90d')
})

test('the units follow the chosen date, and only split fields sit beside a date', async () => {
  const app = await mount('/resources/articles?explore=1&measure=count&by=published_at:day&range=7d', exploreManifest(), api())
  assert.deepEqual(options(picker(app, 'Unit')), ['hour', 'day', 'week', 'month'])
  await choose(app, picker(app, 'Range'), '30d')
  assert.deepEqual(options(picker(app, 'Group by')), ['', 'title', 'status'])
  // Grouping by a date takes a range other than all time.
  assert.deepEqual(options(picker(app, 'Range')), ['today', '7d', '30d', '90d'])
  // A date without hours offers no hourly unit.
  await choose(app, picker(app, 'Date'), 'launch_on')
  assert.deepEqual(options(picker(app, 'Unit')), ['day', 'week', 'month'])
  await choose(app, picker(app, 'Date'), '')
  assert.ok(picker(app, 'Unit') === undefined)
  assert.deepEqual(options(picker(app, 'Group by')), ['', 'title', 'status', 'grade'])
  assert.deepEqual(options(picker(app, 'Range')), ['today', '7d', '30d', '90d', 'all'])
  // `top` is offered for a text field only.
  assert.ok(picker(app, 'Top') === undefined)
  await choose(app, picker(app, 'Group by'), 'title')
  assert.ok(picker(app, 'Top'))
})

test('a minimum or maximum is offered ungrouped only, and hides the groupings', async () => {
  const app = await mount('/resources/articles?explore=1&measure=count&by=published_at:day&range=30d', exploreManifest(), api())
  assert.deepEqual(options(picker(app, 'Measure')), ['count', 'sum:id', 'avg:id', 'count_distinct:title'])
  await choose(app, picker(app, 'Date'), '')
  await choose(app, picker(app, 'Group by'), 'status')
  assert.ok(!options(picker(app, 'Measure')).includes('min:id'), 'grouped by a field')
  await choose(app, picker(app, 'Group by'), '')
  assert.deepEqual(options(picker(app, 'Measure')), EXPLORE.measures)
  await choose(app, picker(app, 'Measure'), 'max:id')
  assert.ok(picker(app, 'Date') === undefined)
  assert.ok(picker(app, 'Group by') === undefined)
  // The range stays, over the first date.
  await choose(app, picker(app, 'Range'), '7d')
  await sleep(450)
  assert.equal(aggregates(app).at(-1), '/resources/articles/aggregate?measure=max%3Aid&range=7d&over=published_at')
})

test('a date without hours leaves the hourly unit for days', async () => {
  const app = await mount('/resources/articles?explore=1&measure=count&by=published_at:hour&range=7d', exploreManifest(), api())
  await choose(app, picker(app, 'Date'), 'launch_on')
  assert.equal(search(app), '?explore=1&measure=count&by=launch_on:day&range=7d')
  assert.equal(picker(app, 'Unit').value, 'day')
})

test('units and ranges never ask for more than 200 points', async () => {
  const app = await mount('/resources/articles?explore=1&measure=count&by=published_at:hour&range=7d', exploreManifest({ ...EXPLORE, ranges: [...EXPLORE.ranges, 'ytd'] }), api())
  // A longer range coarsens the unit to the finest that fits, and offers only those.
  await choose(app, picker(app, 'Range'), '30d')
  assert.equal(search(app), '?explore=1&measure=count&by=published_at:day&range=30d')
  assert.deepEqual(options(picker(app, 'Unit')), ['day', 'week', 'month'])
  await choose(app, picker(app, 'Range'), 'ytd')
  assert.equal(search(app), '?explore=1&measure=count&by=published_at:week&range=ytd')
  assert.deepEqual(options(picker(app, 'Unit')), ['week', 'month'])
  await choose(app, picker(app, 'Range'), '90d')
  assert.equal(search(app), '?explore=1&measure=count&by=published_at:week&range=90d', 'a unit that fits stays')
})

test('beside a date, top stays within eight series', async () => {
  const app = await mount('/resources/articles?explore=1&measure=count&by=title&top=15', exploreManifest(), api())
  assert.equal(picker(app, 'Top').getAttribute('max'), '20')
  await choose(app, picker(app, 'Date'), 'published_at')
  assert.equal(search(app), '?explore=1&measure=count&by=published_at:day&by=title&range=30d&top=8')
  assert.equal(picker(app, 'Top').getAttribute('max'), '8')
  await app.type(picker(app, 'Top'), '12')
  assert.equal(search(app), '?explore=1&measure=count&by=published_at:day&by=title&range=30d&top=8')
})

test('a link with a grouped minimum or maximum opens ungrouped, and asks nothing refused', async () => {
  const app = await mount('/resources/articles?explore=1&measure=max:id&by=status', exploreManifest(), api())
  await sleep(450)
  assert.equal(search(app), '?explore=1&measure=max:id')
  assert.deepEqual(aggregates(app), ['/resources/articles/aggregate?measure=max%3Aid'])
  assert.ok(picker(app, 'Group by') === undefined)
})

test('a link with top above eight beside a date, or a unit too fine, opens corrected', async () => {
  const app = await mount('/resources/articles?explore=1&measure=count&by=published_at:hour&by=title&range=90d&top=15', exploreManifest(), api())
  await sleep(450)
  assert.equal(search(app), '?explore=1&measure=count&by=published_at:day&by=title&range=90d&top=8')
  assert.deepEqual(aggregates(app), ['/resources/articles/aggregate?measure=count&by=published_at%3Aday&by=title&range=90d&top=8'])
  assert.equal(picker(app, 'Top').value, '8')
  assert.equal(picker(app, 'Unit').value, 'day')
})

test('the result renders through the item card, with its chart and its table', async () => {
  const app = await mount('/resources/articles?explore=1', exploreManifest(), api())
  assert.ok(result(app), 'announced politely')
  assert.match(result(app).textContent, /Number of articles/)
  assert.ok(result(app).querySelector('svg'), 'the chart')
  assert.ok(result(app).querySelector('table'), 'the table')
  assert.ok(!app.calls.some((call) => isRows(call.path)), 'no rows are read')
})

test('arriving at Explore from another page reads no rows, not even in the route preload', async () => {
  const app = await mount('/', exploreManifest(), api())
  popTo(app, '/resources/articles?explore=1')
  await sleep(400)
  assert.ok(app.$('[data-explore]'), 'the Explore card')
  assert.equal(aggregates(app).length, 1)
  assert.ok(!app.calls.some((call) => isRows(call.path)), 'no rows')
})

test('a write on the resource refetches the mounted result', async () => {
  const app = await mount('/resources/articles?explore=1', exploreManifest(), api())
  assert.equal(aggregates(app).length, 1)
  cacheApi(app).afterWrite('articles')
  await sleep(300)
  assert.equal(aggregates(app).length, 2)
})

test('a too slow aggregate shows its message', async () => {
  const app = await mount('/resources/articles?explore=1', exploreManifest(), api(() => refusal(422, 'too_slow', 'This query took too long. Narrow the range or the filters.')))
  assert.match(result(app).textContent, /This query took too long\. Narrow the range or the filters\./)
})

test('a busy 429 retries once; a quota 429 shows the limit and waits', async () => {
  const busy = await mount('/resources/articles?explore=1', exploreManifest(), api(() => refusal(429, 'rate_limited', 'Too many requests. Try again later.', { 'Retry-After': '1' })))
  // The busy reply stays on screen, dimmed and busy, while its retry is on the way.
  assert.match(result(busy).textContent, /Too many requests/)
  assert.ok(result(busy).classList.contains('opacity-60'), 'dimmed while the retry waits')
  assert.equal(result(busy).getAttribute('aria-busy'), 'true')
  await sleep(2600)
  assert.equal(aggregates(busy).length, 2, 'one retry after a second, then no more')
  assert.ok(!result(busy).classList.contains('opacity-60'), 'the retry answered: shown as it is')
  assert.ok(!result(busy).hasAttribute('aria-busy'))

  // A busy reply to the same query after an answer retries again.
  let replies = 0
  const again = await mount('/resources/articles?explore=1', exploreManifest(), api(() => ((replies += 1) % 2 === 1 ? refusal(429, 'rate_limited', 'Too many requests. Try again later.', { 'Retry-After': '1' }) : aggregate())))
  await sleep(1300)
  assert.equal(aggregates(again).length, 2, 'busy, then answered')
  cacheApi(again).afterWrite('articles')
  await sleep(1500)
  assert.equal(aggregates(again).length, 4, 'busy again, then retried')

  const spent = await mount('/resources/articles?explore=1', exploreManifest(), api(() => refusal(429, 'quota_exceeded', "You've reached your hourly limit for this. Try again later.", { 'Retry-After': '1200' })))
  assert.match(result(spent).textContent, /Explore limit reached; try again in \d+ minutes?\./)
  await sleep(1300)
  assert.equal(aggregates(spent).length, 1, 'no retry')
})

test('loading grammar: a picker change dims the shown result as a change, inert, under the card\'s hairline; a refresh dims it quietly', async () => {
  const delays = { change: 500, refresh: 0 }
  const app = await mount('/resources/articles?explore=1', exploreManifest(), api((path) => ({ ...aggregate(), delay: path.includes('by=status') ? delays.change : delays.refresh })))
  const bar = () => app.$('[data-explore] .list-progress')
  const shown = () => bar()?.getAttribute('data-list-progress') === 'shown'
  assert.ok(bar(), 'the result has the list\'s hairline')
  assert.ok(!result(app).hasAttribute('data-stale') && !result(app).hasAttribute('inert'))

  await choose(app, picker(app, 'Group by'), 'status')
  // The pickers settle (300 ms), then the request starts; the hairline shows from 100 ms.
  await sleep(450)
  assert.equal(result(app).getAttribute('data-stale'), 'change', 'the previous result dims as a change')
  assert.ok(result(app).hasAttribute('inert'), 'and is inert')
  assert.equal(result(app).getAttribute('aria-busy'), 'true')
  assert.ok(shown(), 'under the card\'s hairline')
  assert.ok(result(app).querySelector('[data-stale]') === null, 'dimmed once, not by the card as well')
  assert.ok(await waitFor(() => !result(app).hasAttribute('inert')), 'the new result landed')
  assert.ok(!result(app).hasAttribute('data-stale'))

  // The same query revalidating in the background: the quiet look, nothing inert, no hairline.
  delays.change = 400
  cacheApi(app).afterWrite('articles')
  assert.ok(await waitFor(() => result(app).getAttribute('data-stale') === 'refresh'), 'a refresh dims the quiet way')
  assert.ok(!result(app).hasAttribute('inert'))
  assert.ok(!shown())
})

test('the chart\'s table toggle looks pressed while the table shows', async () => {
  const app = await mount('/resources/articles?explore=1', exploreManifest(), api(() => aggregate(chartData())))
  const toggle = () => result(app).querySelector('button[aria-pressed]')
  assert.equal(toggle().getAttribute('aria-pressed'), 'false')
  assert.ok(!toggle().classList.contains('bg-muted') && toggle().classList.contains('text-muted-foreground'), toggle().className)
  await app.click(toggle())
  assert.equal(toggle().getAttribute('aria-pressed'), 'true')
  assert.ok(toggle().classList.contains('bg-muted') && toggle().classList.contains('text-foreground'), toggle().className)
  assert.ok(!toggle().classList.contains('text-muted-foreground'), toggle().className)
  assert.ok(result(app).querySelector('table'), 'the table')
})

test('typing in Top is one history entry per edit, not one per keystroke', async () => {
  const app = await mount('/resources/articles?explore=1&measure=count&by=title', exploreManifest(), api())
  const depth = app.dom.window.history.length
  const top = () => picker(app, 'Top')
  top().focus()
  await app.type(top(), '1')
  await app.type(top(), '12')
  assert.equal(search(app), '?explore=1&measure=count&by=title&top=12')
  assert.equal(app.dom.window.history.length, depth + 1, 'the first keystroke pushes, the next ones rewrite it')
  top().blur()
  top().focus()
  await app.type(top(), '5')
  assert.equal(app.dom.window.history.length, depth + 2, 'a new edit is a new entry')
  app.dom.window.history.back()
  await sleep(100)
  assert.equal(search(app), '?explore=1&measure=count&by=title&top=12', 'Back undoes the last edit whole')
})

test('the Range names its periods as the date filter does', async () => {
  const app = await mount('/resources/articles?explore=1&measure=count&by=status', exploreManifest(), api())
  const labels = () => [...picker(app, 'Range').querySelectorAll('option')].map((option) => option.textContent)
  assert.deepEqual(labels(), ['Today', 'Last 7 days', 'Last 30 days', 'Last 90 days', 'All time'])
  await choose(app, picker(app, 'Date'), 'published_at')
  assert.deepEqual(labels(), ['Today', 'Last 7 days', 'Last 30 days', 'Last 90 days'])
})

test('a list\'s within filter on the date is Explore\'s Range, and the Range moves the filter with it', async () => {
  const app = await mount('/resources/articles?filter[published_at][within]=7d', exploreManifest(), api())
  await app.click(tab(app, 'Explore'))
  assert.equal(picker(app, 'Range').value, '7d', 'the list\'s week, not a 30-day default')
  assert.equal(aggregates(app).at(-1), '/resources/articles/aggregate?filter%5Bpublished_at%5D%5Bwithin%5D=7d&measure=count&by=published_at%3Aday&range=7d')

  // Choosing a range rewrites the filter too: its chip, the list and Explore keep one period.
  await choose(app, picker(app, 'Range'), '90d')
  assert.equal(search(app), '?filter[published_at][within]=90d&explore=1&measure=count&by=published_at:day&range=90d')
  await sleep(450)
  assert.equal(aggregates(app).at(-1), '/resources/articles/aggregate?filter%5Bpublished_at%5D%5Bwithin%5D=90d&measure=count&by=published_at%3Aday&range=90d')
  await app.click(tab(app, 'List'))
  assert.equal(search(app), '?filter[published_at][within]=90d', 'the list keeps the period Explore chose')

  // A link whose range disagrees with the filter follows the filter (nothing silently cut down).
  const link = await mount('/resources/articles?filter[published_at][within]=7d&explore=1&measure=count&by=published_at:day&range=30d', exploreManifest(), api())
  await sleep(450)
  assert.equal(picker(link, 'Range').value, '7d')
  assert.equal(search(link), '?filter[published_at][within]=7d&explore=1&measure=count&by=published_at:day&range=7d', 'the address follows')
  assert.deepEqual(aggregates(link), ['/resources/articles/aggregate?filter%5Bpublished_at%5D%5Bwithin%5D=7d&measure=count&by=published_at%3Aday&range=7d'])
  // The filter changed in the list's own controls: the Range follows it.
  popTo(link, '/resources/articles?filter[published_at][within]=30d&explore=1&measure=count&by=published_at:day&range=7d')
  await sleep(50)
  assert.equal(picker(link, 'Range').value, '30d')

  // A period the presets don't have is shown by its name, inside a range that holds it.
  const yesterday = await mount('/resources/articles?filter[published_at][within]=yesterday&explore=1', exploreManifest(), api())
  const range = picker(yesterday, 'Range')
  assert.equal(range.value, 'yesterday')
  assert.equal(range.selectedOptions[0].textContent, 'Yesterday')
  assert.deepEqual(aggregates(yesterday), ['/resources/articles/aggregate?filter%5Bpublished_at%5D%5Bwithin%5D=yesterday&measure=count&by=published_at%3Aday&range=2d'])
  assert.equal(picker(yesterday, 'Unit').value, 'day', 'two days fit hourly or daily points')

  // Without a date grouping the range is over the first date, and all time drops the filter.
  const ungrouped = await mount('/resources/articles?filter[published_at][within]=7d&explore=1&measure=count&by=status', exploreManifest(), api())
  assert.equal(picker(ungrouped, 'Range').value, '7d')
  await choose(ungrouped, picker(ungrouped, 'Range'), 'all')
  assert.equal(search(ungrouped), '?explore=1&measure=count&by=status&range=all')
  // A within filter on another date leaves the Range alone.
  const other = await mount('/resources/articles?filter[launch_on][within]=7d&explore=1', exploreManifest(), api())
  assert.equal(picker(other, 'Range').value, '30d')
})

test('back from Explore, the list toolbar\'s height is still tracked for the selection lock', async () => {
  let height = 57
  const observers = []
  class Recording extends FixedResizeObserver {
    constructor(callback) {
      super(callback)
      this.targets = new Set()
      observers.push(this)
    }
    observe(target) {
      this.targets.add(target)
      super.observe(target)
    }
    unobserve(target) { this.targets.delete(target) }
    disconnect() { this.targets.clear() }
  }
  const before = (window) => {
    window.ResizeObserver = Recording
    Object.defineProperty(window.HTMLElement.prototype, 'offsetHeight', { configurable: true, get() { return this.dataset?.toolbar !== undefined ? height : 0 } })
  }
  const schema = withAction(exploreManifest(), actionEntry({ name: 'archive', label: 'Archive', placement: ['bulk'] }))
  const app = await mount('/resources/articles', schema, api(), { before })
  await app.click(tab(app, 'Explore'))
  await app.click(tab(app, 'List'))
  await sleep(300)
  // The filter chips wrap to a second line: the row grows with no render of the list.
  height = 90
  const row = app.$('[data-toolbar]')
  for (const observer of observers) if (observer.targets.has(row)) observer.callback([{ target: row }], observer)
  app.$$('tbody input[type=checkbox]')[0].click()
  await sleep(50)
  assert.equal(app.$('[data-toolbar]').style.height, '90px', 'the selection locks the row at the height it has now')
})

test('List and Explore swap like tabs: the card keeps its height until the other side lands, and the count keeps its slot', async () => {
  const app = await mount('/resources/articles', exploreManifest(), (method, path) => {
    if (isCount(path)) return { body: { total: 3, exact: true } }
    if (isAggregate(path)) return { ...aggregate(), delay: 400 }
    return api()(method, path)
  }, { before: (window) => Object.defineProperty(window.HTMLElement.prototype, 'offsetHeight', { configurable: true, get() { return this.hasAttribute('data-tab-panel') ? 640 : 0 } }) })
  const panel = () => app.$('[data-tab-panel]')
  const badge = app.$('[data-count-badge]')
  assert.equal(badge.textContent, '3')
  assert.equal(panel().style.minHeight, '')
  await app.click(tab(app, 'Explore'))
  assert.equal(panel().style.minHeight, '640px', 'the list\'s height holds while the aggregate loads')
  assert.ok(app.$('[data-count-badge]') === badge, 'the count\'s slot stays in the title row')
  assert.equal(badge.textContent, '', 'empty: Explore counts nothing there')
  assert.ok(await waitFor(() => result(app).querySelector('table')), 'the result lands')
  assert.equal(panel().style.minHeight, '', 'and the height lets go')
  await app.click(tab(app, 'List'))
  assert.ok(await waitFor(() => app.$('[data-count-badge]')?.textContent === '3'), 'the count is back in its slot')
})

test('Enter in the search asks for the aggregate at once, and again on the same search', async () => {
  const app = await mount('/resources/articles?explore=1', exploreManifest(), api())
  await sleep(400)
  const search = app.$('[data-explore] input[aria-label="Search"]')
  assert.ok(search, 'the list\'s search, on the Explore tab')
  const asked = (q) => aggregates(app).filter((path) => new URLSearchParams(path.split('?')[1]).get('q') === q).length
  await app.type(search, 'abc')
  search.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }))
  await sleep(60)
  assert.equal(asked('abc'), 1, 'without the typing pause or the pickers\' pause')
  await sleep(500)
  assert.equal(asked('abc'), 1, 'and only once')
  search.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }))
  await sleep(60)
  assert.equal(asked('abc'), 2, 'Enter on the shown search reads it again')
  // A picker still waits for its pause.
  const before = aggregates(app).length
  await choose(app, picker(app, 'Measure'), 'sum:id')
  await sleep(100)
  assert.equal(aggregates(app).length, before, 'a picker change waits')
  await sleep(400)
  assert.equal(aggregates(app).length, before + 1)

  // Returning to the already-settled search via Enter reloads immediately and never leaks into the next picker change.
  await app.type(search, 'a')
  search.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }))
  await sleep(60)
  const beforeReturn = asked('a')
  assert.equal(beforeReturn, 1, 'settled on q=a')
  await app.type(search, 'b')
  // Wait past the 150ms search debounce so URL moves to q=b, while Explore's 300ms aggregate pause is still running.
  await sleep(190)
  assert.equal(asked('b'), 0, 'q=b aggregate still waiting on picker pause')
  await app.type(search, 'a')
  search.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }))
  await sleep(60)
  assert.equal(asked('a'), beforeReturn + 1, 'Enter back to already-settled q=a reloads immediately')
  const beforePicker = aggregates(app).length
  await choose(app, picker(app, 'Measure'), 'count')
  await sleep(100)
  assert.equal(aggregates(app).length, beforePicker, 'subsequent picker change still respects its 300ms pause')
  await sleep(400)
  assert.equal(aggregates(app).length, beforePicker + 1)
})
