// SPA tests: the shell, navigation, theme, branding, the command palette and the language catalog.
import assert from 'node:assert/strict'
import { readdirSync, readFileSync } from 'node:fs'
import { FixedResizeObserver, auditPage, current, governance, inbox, incidental, mount, shellRead, sleep, test, testUrl } from './harness.mjs'
import { AWAITING, cacheApi, card, chartData, dashboardItem, entry, field, fmt, go, group, heading, i18nCore, linkManifest, lists, m10Manifest, m12Manifest, m30Banner, m30BannerSchema, m30Panels, m31Api, m31Bar, m31Key, m31Manifest, m31Trigger, m32Until, m33One, m33ShellApp, m8Manifest, mainReady, manifest, metricItem, pick, ruBootstrap, series, shellFirst, tile, valueCard, waitFor, widgetItem, widgetSlot, withCount, withDashboard } from './fixtures.mjs'

test('sidebar links navigate inside the app without reloading it', async () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false, show_in_list: true })] })
  const app = await mount('/', schema, (method, path) =>
    shellRead(method, path) ? incidental(method, path) : path.startsWith('/resources/') ? { body: { data: [{ id: 1 }], page: 1, per_page: 25, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {} } } : incidental(method, path))
  const link = app.$$('nav a').find((anchor) => anchor.textContent.trim() === 'Articles')
  const clicked = new app.dom.window.MouseEvent('click', { bubbles: true, cancelable: true, button: 0 })
  link.dispatchEvent(clicked)
  await sleep(400)
  assert.equal(clicked.defaultPrevented, true, 'the browser must not follow the link')
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles')
  assert.equal(app.calls.filter((call) => call.path === '/schema').length, 1)
  assert.ok(app.$$('h1').some((heading) => heading.textContent === 'Articles'))
})

test('the theme toggle flips the theme you see', async () => {
  const app = await mount('/', manifest({ fields: [] }), incidental, {
    before: (window) => {
      window.matchMedia = () => ({ matches: true, addEventListener() {}, removeEventListener() {} })
    },
  })
  const html = app.dom.window.document.documentElement
  const button = () => app.$('button[aria-label="Toggle theme"]')
  const stored = () => app.dom.window.localStorage.getItem('backroom:theme')
  // A loaded machine can hand the test back before the header has rendered.
  await waitFor(() => button())
  assert.equal(html.classList.contains('dark'), true, 'system dark applies')
  await app.click(button())
  await waitFor(() => stored() === 'light')
  assert.equal(html.classList.contains('dark'), false, 'one click switches to light')
  await app.click(button())
  await waitFor(() => stored() === 'dark')
  await app.click(button())
  await waitFor(() => stored() === null)
  assert.equal(html.classList.contains('dark'), true)
  assert.match(button().title, /System/)
})

test('the index state lives in the URL and comes back after reload and Back', async () => {
  const rows = Array.from({ length: 25 }, (_, index) => ({ id: index + 1, title: `row ${index + 1}`, status: 'draft' }))
  const path = '/resources/articles?q=ro&sort=-title&page=2&filter%5Bstatus%5D%5Bin%5D=draft'
  const app = await mount(path, m8Manifest(), withCount(() => ({ body: { data: rows, page: 2, per_page: 25, total: 100, has_more: true, has_more_exact: true, total_exact: true, labels: {} } }), 100))
  assert.deepEqual(lists(app), ['/resources/articles?q=ro&sort=-title&page=2&filter%5Bstatus%5D%5Bin%5D=draft'])
  assert.equal(app.$('input[aria-label="Search"]').value, 'ro')
  assert.equal(app.$('[data-chip=status]')?.getAttribute('aria-label'), 'status is Draft', 'the chip comes from the URL')
  await app.click(app.button('3'))
  assert.match(app.dom.window.location.search, /page=3/)
  app.dom.window.history.back()
  await sleep(250)
  assert.match(app.dom.window.location.search, /page=2/)
  assert.equal(lists(app).at(-1), '/resources/articles?q=ro&sort=-title&page=2&filter%5Bstatus%5D%5Bin%5D=draft')
})

test('⌘K never opens a result of the previous query, and Esc gives focus back', async () => {
  const app = await mount('/', m8Manifest(), (method, path) =>
    path.includes('q=rust')
      ? { body: { data: [{ resource: 'articles', id: 1, title: 'Rust', subtitle: null }] } }
      : path.startsWith('/search')
        ? { body: { data: [{ resource: 'articles', id: 2, title: 'Go', subtitle: null }] }, delay: 600 }
        : incidental(method, path))
  const trigger = app.$('button[data-backroom-target="search"]')
  trigger.focus()
  await app.click(trigger)
  const input = app.$('input[role=combobox]')
  await app.type(input, 'rust')
  await sleep(250)
  await app.type(input, 'go')
  await sleep(200)
  assert.ok(!app.$$('[role=option]').some((option) => option.textContent.includes('Rust')), 'old hits are gone while the new query loads')
  input.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
  await sleep(50)
  assert.ok(app.$('[role=dialog]') === null)
  assert.ok(app.dom.window.document.activeElement === trigger)
})

test('a slow earlier range never overrides the latest one on a card', async () => {
  const app = await mount('/', withDashboard(m10Manifest(), [tile('waiting', 'Waiting for you'), dashboardItem()]), (method, path) => {
    if (path === '/governance') return { body: governance({ waiting: { count: 0, oldest: null }, agent_actions: null, refused: null, active_tokens: null }) }
    if (path === AWAITING) return { body: { data: metricItem() } }
    if (path.endsWith('range=30d')) return { delay: 150, status: 500, body: { error: { code: 'internal', message: 'The metric failed.' } } }
    if (path.endsWith('range=90d')) return { body: { data: metricItem({ value: 9, range: '90d', change: null, previous: 0 }) } }
    return incidental(method, path)
  })
  const pick = (range) => {
    const select = app.$('[aria-label="Awaiting review"] select')
    Object.getOwnPropertyDescriptor(app.dom.window.HTMLSelectElement.prototype, 'value').set.call(select, range)
    select.dispatchEvent(new app.dom.window.Event('change', { bubbles: true }))
  }
  pick('90d')
  await sleep(10)
  pick('30d')
  await sleep(10)
  pick('90d')
  await sleep(300)
  const card = app.$('[aria-label="Awaiting review"]')
  assert.match(card.textContent, /9/)
  assert.doesNotMatch(card.textContent, /The metric failed\./)
})

test('branding: logo, environment chip, and an accent for both themes, clamped when too light', async () => {
  const app = await mount('/', m10Manifest(), incidental, {
    bootstrap: { logo: '/brand/logo.svg', accent: '#ffffff', environment: { label: 'production', warning: true } },
  })
  assert.equal(app.$('aside img')?.getAttribute('src'), '/brand/logo.svg')
  const chip = app.$$('aside span').find((span) => span.textContent === 'production')
  assert.ok(chip?.className.includes('bg-warning-soft'), chip?.className)
  const css = app.$('#backroom-accent')?.textContent ?? ''
  assert.match(css, /^:root\{--brand:oklch\(0\.550 /, 'a white accent is darkened for light mode')
  assert.match(css, /\.dark\{--brand:oklch\(1\.000 /, 'and kept light for dark mode')
  assert.match(css, /--brand-soft:/)
  assert.equal(app.$('link[rel=icon]')?.getAttribute('href'), '/brand/logo.svg')
})

test('the brand with its environment badge and panel switcher sits in a bar as tall as the page header, clear of its edges', async () => {
  const environment = { label: 'local', warning: false }
  const classes = (element) => (element?.className ?? '').split(' ')
  const app = await mount('/', m10Manifest(), incidental, { bootstrap: { environment, panels: m30Panels } })
  const row = app.$('aside [data-brand-row]')
  // At least the page header's height, padded, its content centred: the two lines never touch the top.
  for (const name of ['min-h-14', 'py-1.5', 'items-center']) assert.ok(classes(row).includes(name), `${name}: ${row.className}`)
  assert.ok(!classes(row).includes('h-12'), 'no fixed height shorter than the stack')
  assert.ok(classes(app.$('header[data-page-header]')).includes('h-14'), 'the page header beside it is as tall')
  assert.ok(row.contains(app.$('aside [data-panel-switcher]')), 'the switcher is in the row')
  const text = row.querySelector('[data-brand-text]')
  for (const name of ['flex', 'flex-col', 'justify-center']) assert.ok(classes(text).includes(name), `${name}: ${text.className}`)
  assert.ok(classes(text.firstElementChild).includes('leading-tight'), 'the name on a tight line')
  const badge = text.querySelector('[data-environment]')
  assert.equal(badge?.textContent, 'local')
  assert.ok(classes(badge).includes('leading-3.5'), 'the badge on a short one')
  // The top bar shows the same block, its badge under the name, inside its own header.
  const top = await mount('/', m31Manifest(), m31Api(), { bootstrap: { environment, panels: m30Panels } })
  const header = top.$('header')
  assert.ok(classes(header).includes('h-14'))
  const topText = header.querySelector('[data-brand-text]')
  assert.ok(topText?.querySelector('[data-environment]')?.textContent === 'local', 'the badge in the top bar')
  assert.ok(classes(topText).includes('flex-col'))
  // Without an environment, the name stands alone.
  const plain = await mount('/', m10Manifest(), incidental)
  assert.ok(plain.$('aside [data-brand-row] [data-environment]') === null)
  assert.equal(plain.$('aside [data-brand-text]').children.length, 1)
})

test('the newest badge request wins over an older one that lands later', async () => {
  let badges = 0
  const schema = m12Manifest({ badge: { tone: 'warning', view: null } })
  const app = await mount('/', schema, (method, path) => {
    if (path === '/badges') {
      badges += 1
      const count = badges
      return { body: { data: { articles: { count, exact: true, tone: 'warning', view: null, label: null } }, pages: {} }, delay: count === 1 ? 600 : 0 }
    }
    return incidental(method, path)
  })
  // A refresh with no write in between (another tab decided a request, or the tab came back).
  app.dom.window.dispatchEvent(new app.dom.window.Event('backroom:approvals-changed'))
  await sleep(900)
  assert.equal(badges, 2)
  assert.equal(app.$('nav [data-tone]')?.textContent, '2', 'the older answer never overwrote the newer one')
})

test('the progress bar appears after 250 ms and stays at least 200 ms', async () => {
  const slow = await mount('/', m10Manifest(), (method, path) => (path.startsWith('/audit') ? { body: auditPage([]), delay: 400 } : incidental(method, path)))
  go(slow, 'Audit')
  await sleep(200)
  assert.ok(slow.$('[data-progress]') === null, 'absent at 200 ms')
  await sleep(130)
  assert.ok(slow.$('[data-progress]'), 'present by 330 ms')
  const quick = await mount('/', m10Manifest(), (method, path) => (path.startsWith('/audit') ? { body: auditPage([]), delay: 260 } : incidental(method, path)))
  go(quick, 'Audit')
  await sleep(400)
  assert.ok(quick.$('[data-progress]'), 'still present at 400 ms after a 260 ms reply')
  await sleep(120)
  assert.ok(quick.$('[data-progress]') === null, 'gone by 520 ms')
})

test('a value card colours its change by polarity, and its spark has a table popover', async () => {
  const { kind: _, ...spark } = chartData()
  const schema = withDashboard(m10Manifest(), [widgetSlot('up', 'value'), widgetSlot('refunds', 'value')])
  const app = await mount('/', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.startsWith('/widgets/up')) return { body: { data: widgetItem('up', valueCard(12, { compare: { label: 'previous', value: 10, change: 20, values: null }, spark })) } }
    return { body: { data: widgetItem('refunds', valueCard(12, { compare: { label: 'previous', value: 10, change: 20, values: null }, polarity: 'lower_is_better' })) } }
  })
  const change = (id) => [...app.$(`[data-slot="${id}"]`).querySelectorAll('span')].find((span) => span.textContent.includes('▲'))
  assert.match(change('up').className, /text-positive/)
  assert.match(change('refunds').className, /text-critical/, 'lower is better: a rise is bad')
  await app.click(app.$('[data-slot="up"] button[aria-label="Table for up"]'))
  assert.ok(app.$('[data-slot="up"] [role=dialog]') === null, 'not inside the clipping card')
  const popover = app.$('[role=dialog][aria-label="up (table)"]')
  assert.ok(popover, 'an overlay, not a layout change')
  assert.equal(popover.parentElement, app.dom.window.document.body, 'portalled to the body')
  assert.equal(popover.style.position, 'fixed')
  assert.match(popover.className, /max-h-64/)
  assert.equal(popover.querySelectorAll('tbody tr').length, 3)
  popover.querySelector('.chart-table').dispatchEvent(new app.dom.window.Event('scroll'))
  await sleep(30)
  assert.ok(app.$('[role=dialog][aria-label="up (table)"]'), 'scrolling its own table keeps the popover open')
  app.$('main').dispatchEvent(new app.dom.window.Event('scroll'))
  await sleep(30)
  assert.ok(app.$('[role=dialog][aria-label="up (table)"]') === null, 'scrolling the page closes it')
})

test('a range switch keeps the card\'s height classes', async () => {
  const app = await mount('/', withDashboard(m10Manifest(), [dashboardItem()]), (method, path) => {
    if (path.startsWith(`${AWAITING}?range=90d`)) return { body: { data: metricItem({ value: 9, range: '90d', change: null }) }, delay: 100 }
    if (path === AWAITING) return { body: { data: metricItem() } }
    return incidental(method, path)
  })
  const classes = () => [...app.$('[data-slot="metric:articles:awaiting"]').querySelectorAll('*')].slice(0, 4).map((element) => element.className.baseVal ?? element.className)
  const before = classes()
  const select = app.$('[data-slot="metric:articles:awaiting"] select')
  Object.getOwnPropertyDescriptor(app.dom.window.HTMLSelectElement.prototype, 'value').set.call(select, '90d')
  select.dispatchEvent(new app.dom.window.Event('change', { bubbles: true }))
  await sleep(60)
  assert.equal(classes()[0], before[0], 'the frame keeps its classes while loading')
  await sleep(150)
  assert.match(app.$('[data-slot="metric:articles:awaiting"]').textContent, /9/)
  assert.equal(classes()[0], before[0])
})

test('one item\'s 404 never stops the other items\' polls', async () => {
  const schema = withDashboard(m10Manifest(), [widgetSlot('gone', 'value'), widgetSlot('keeps-polling', 'value', { poll: 5 })])
  const app = await mount('/', schema, (method, path) => {
    if (path.startsWith('/widgets/gone')) return { status: 404, body: { error: { code: 'not_found', message: 'Not found.' } } }
    if (path.startsWith('/widgets/keeps-polling')) return { body: { data: widgetItem('keeps-polling', valueCard(1)) } }
    return incidental(method, path)
  })
  assert.match(app.$('[data-slot="gone"]').textContent, /Not available/)
  // A unique id: earlier tests' apps keep polling their own items through the shared fetch.
  await sleep(5800)
  assert.equal(app.calls.filter((call) => call.path.startsWith('/widgets/keeps-polling')).length, 2, 'the live item still polls')
})

test('a failing item answers with its envelope, and the card keeps its trace', async () => {
  const failing = { ...widgetItem('broken', undefined), data: undefined, error: { code: 'internal_error', message: 'The report failed.', trace_id: 'trace-xyz' } }
  const app = await mount('/', withDashboard(m10Manifest(), [widgetSlot('broken', 'value')]), (method, path) => {
    if (path.startsWith('/widgets/broken')) return { status: 500, body: { data: failing } }
    return incidental(method, path)
  })
  const slot = app.$('[data-slot="broken"]')
  assert.match(slot.textContent, /The report failed\./, 'the item\'s own message, not a generic one')
  assert.match(slot.querySelector('[data-status]').getAttribute('title'), /trace-xyz/, 'the status icon carries the trace')
})

test('the bell renders in the first frame with the same box, its unread count an absolute badge', async () => {
  const first = []
  let observer
  const app = await mount('/', m10Manifest(), (method, path) => (path === '/inbox' ? { body: inbox({ notifications_unread: 4 }), delay: 150 } : incidental(method, path)), {
    settle: 0,
    before: (window) => {
      observer = new window.MutationObserver(() => {
        // The window may already be closed when a last mutation is delivered.
        const slot = window.document?.querySelector('[data-header-slot="bell"]')
        if (slot && !first.length) first.push(slot.className, slot.firstElementChild?.className)
      })
      observer.observe(window.document, { subtree: true, childList: true })
    },
  })
  await mainReady(app)
  observer.disconnect()
  assert.ok(first.length, 'the bell is in the first frame')
  await waitFor(() => /4/.test(app.$('[data-header-slot="bell"]')?.textContent ?? ''))
  const slot = app.$('[data-header-slot="bell"]')
  assert.deepEqual([slot.className, slot.firstElementChild?.className], first, 'the same box after the count lands')
  assert.match(slot.className, /size-8/)
  const badge = slot.querySelector('[data-count]')
  assert.equal(badge.textContent, '4')
  assert.match(badge.className, /absolute/)
  assert.ok(!app.calls.some((call) => call.path.startsWith('/notifications')), 'nothing is read until the popover opens')
})

test('the sidebar renders nav links in their group after its resources', async () => {
  const nav = [
    { label: 'Status', group: 'Ops', icon: 'clock', href: 'https://status.example.com', external: true, spa: null },
    { label: 'Drafts', group: 'Content', icon: 'link', href: '/admin/resources/articles?filter[status][eq]=draft', external: false, spa: '/resources/articles?filter[status][eq]=draft' },
    { label: 'Horizon', group: null, icon: null, href: '/horizon', external: false, spa: null },
  ]
  const app = await mount('/', linkManifest(nav), (method, path) => (shellRead(method, path) ? incidental(method, path) : path.startsWith('/resources/') ? { body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } } : incidental(method, path)))
  const sections = app.$$('aside nav > div').slice(1).map((section) => [section.querySelector('p').textContent, [...section.querySelectorAll('a')].map((link) => link.textContent.trim())])
  assert.deepEqual(sections, [['Content', ['Articles', 'Drafts']], ['Resources', ['Notes', 'Horizon']], ['Ops', ['Status']], ['Governance', ['Audit log', 'Tokens']]])
  const link = (text) => app.$$('aside nav a').find((anchor) => anchor.textContent.trim() === text)
  assert.equal(link('Status').getAttribute('href'), 'https://status.example.com')
  assert.equal(link('Status').getAttribute('target'), '_blank')
  assert.equal(link('Status').getAttribute('rel'), 'noopener noreferrer')
  assert.ok(link('Status').querySelectorAll('svg').length === 2, 'its icon and the external hint')
  assert.equal(link('Horizon').getAttribute('href'), '/horizon')
  assert.equal(link('Horizon').getAttribute('target'), null)
  assert.equal(link('Drafts').getAttribute('href'), '/admin/resources/articles?filter[status][eq]=draft')
  const clicked = new app.dom.window.MouseEvent('click', { bubbles: true, cancelable: true, button: 0 })
  link('Drafts').dispatchEvent(clicked)
  await sleep(250)
  assert.equal(clicked.defaultPrevented, true)
  assert.equal(app.dom.window.location.pathname + app.dom.window.location.search, '/admin/resources/articles?filter[status][eq]=draft')
})

test('an empty nav adds nothing to the sidebar', async () => {
  const app = await mount('/', linkManifest([]), incidental)
  assert.deepEqual(app.$$('aside nav a').map((anchor) => anchor.textContent.trim()), ['Dashboard', 'Approvals', 'Articles', 'Notes', 'Audit log', 'Tokens'])
  assert.equal(app.$$('aside nav a[target]').length, 0)
})

// ---------------------------------------------------------------------------------------------
// The SPA's text.

test('no English is written in the source outside en.json', async () => {
  const { lint } = await import(testUrl('./i18n-lint.mjs').href)
  // Not words: the palette's shortcut glyph and the approval queue's keyboard letters.
  const allowed = new Set([...['j', 'k', 'a', 'r', 'o'].map((key) => `pages/Approvals.tsx|${key}`)])
  const hits = lint(testUrl('..').pathname).filter((hit) => !allowed.has(`${hit.file}|${hit.text}`))
  assert.deepEqual(hits.map((hit) => `${hit.file}:${hit.line}: ${hit.text}`), [])
})

test('every key the source names has its English in en.json', async () => {
  const { readdirSync, statSync } = await import('node:fs')
  const { join } = await import('node:path')
  const en = JSON.parse(readFileSync(testUrl('../../crates/backroom/lang/panel/en.json'), 'utf8'))
  const walk = (dir) => readdirSync(dir).flatMap((name) => (statSync(join(dir, name)).isDirectory() ? walk(join(dir, name)) : /\.tsx?$/.test(name) ? [join(dir, name)] : []))
  const missing = []
  for (const path of walk(testUrl('../src').pathname)) {
    const source = readFileSync(path, 'utf8')
    for (const [, key] of source.matchAll(/\bt\(\s*'([a-z0-9_.]+)'/g)) if (!(key in en.strings)) missing.push(`${path.split('/src/')[1]}: ${key}`)
    for (const [, key] of source.matchAll(/<T k="([a-z0-9_.]+)"/g)) if (!(key in en.strings)) missing.push(`${path.split('/src/')[1]}: ${key}`)
  }
  assert.deepEqual(missing, [])
})

test('no language menu while English is the only language', async () => {
  const app = await mount('/', manifest({ fields: [] }), incidental)
  await app.click(app.$$('aside button').find((button) => button.textContent.includes('user:1')))
  assert.ok(!app.$$('[role=menuitem]').some((item) => item.textContent.includes('Browser language')))
})

test('t looks up, falls back to English, fills params and keeps {{ }} literal', async () => {
  const core = await i18nCore({ locale: 'ru', name: 'Русский', strings: { 'list.selected': '{{буквально}} выбрано: {count}', 'list.search': 'Поиск' } })
  assert.equal(core.t('list.search'), 'Поиск')
  assert.equal(core.t('list.selected', { count: 1500 }), `{буквально} выбрано: ${new Intl.NumberFormat('ru').format(1500)}`)
  // A key the catalog lacks: the English template, under English rules and English digits.
  assert.equal(core.t('list.clear_filters'), 'Clear filters')
  assert.equal(core.t('run.targets', { count: 1 }), '1 target')
  assert.equal(core.t('run.targets', { count: 21 }), '21 targets')
  assert.equal(core.t('run.targets', { count: 1000 }), '1,000 targets')
  // An absent param leaves its placeholder.
  assert.equal(core.t('list.page'), 'Page {page}')
})

test('a catalog can name no inherited member: `{__proto__}` stays literal, `constructor` is no entry', async () => {
  const core = await i18nCore(JSON.parse('{"locale":"ru","name":"Русский","strings":{"record.yes_since":"Да с {__proto__} {constructor} {since}","__proto__":"x"},"app":{"title":"Заголовок"}}'))
  assert.equal(core.t('record.yes_since', { since: '1 мая' }), 'Да с {__proto__} {constructor} 1 мая')
  assert.equal(core.appText('constructor'), 'constructor')
  assert.equal(core.appText('toString'), 'toString')
  assert.equal(core.serverText('As sent.', 'constructor'), 'As sent.')
  assert.equal(core.serverText('As sent.', '__proto__'), 'x', 'an own `__proto__` key is an ordinary entry')
})

test('a catalog whose locale Intl cannot use loads as English', async () => {
  const core = await i18nCore(null)
  const warned = []
  const [fetch, warn] = [globalThis.fetch, console.warn]
  console.warn = (...args) => warned.push(args.join(' '))
  try {
    for (const locale of ['uk-u', 'pt-BR-BR', 'ru']) {
      globalThis.fetch = async () => new Response(JSON.stringify({ locale, name: 'X', strings: {} }), { headers: { 'content-type': 'application/json' } })
      const loaded = await core.loadCatalog('/admin/lang/x.json')
      assert.equal(loaded?.locale ?? null, locale === 'ru' ? 'ru' : null, locale)
    }
    assert.equal(warned.filter((line) => line.includes('language catalog')).length, 2)
  } finally {
    globalThis.fetch = fetch
    console.warn = warn
  }
})

test('serverText translates a keyed message, looks an unkeyed one up as app text, and keeps English otherwise', async () => {
  const ru = await i18nCore({ locale: 'ru', name: 'Русский', strings: { 'error.validation_failed': 'Данные неверны.', 'validation.max': 'Не больше {max}.' }, app: { 'Stock is low.': 'Мало на складе.' } })
  assert.equal(ru.serverText('The given data was invalid.', 'error.validation_failed'), 'Данные неверны.')
  assert.equal(ru.serverText('At most 5.', 'validation.max', { max: 5 }), 'Не больше 5.')
  assert.equal(ru.serverText('Stock is low.'), 'Мало на складе.')
  assert.equal(ru.serverText('Something else.', 'error.not_in_the_catalog'), 'Something else.')
  assert.equal(ru.serverClauses('Done. 2 failed.', [{ key: 'error.validation_failed' }, { key: 'error.not_in_the_catalog' }]), 'Done. 2 failed.', 'a clause the catalog lacks keeps the whole English')
  const en = await i18nCore(null)
  assert.equal(en.activeLocale(), 'en')
  assert.equal(en.serverText('The server said this.', 'error.validation_failed'), 'The server said this.', 'English is the message the server sent')
})

test('the accent style goes before the app stylesheets, so theirs win', async () => {
  const link = (window, href) => {
    const element = window.document.createElement('link')
    element.rel = 'stylesheet'
    element.href = href
    element.setAttribute('data-backroom-stylesheet', '')
    window.document.head.append(element)
  }
  const app = await mount('/', m10Manifest(), incidental, {
    bootstrap: { accent: '#4f46e5' },
    before: (window) => {
      link(window, '/brand/theme.css')
      link(window, '/brand/more.css')
    },
  })
  const order = [...app.dom.window.document.head.children].map((element) => element.id || element.getAttribute('href')).filter((name) => name === 'backroom-accent' || name?.startsWith('/brand/'))
  assert.deepEqual(order, ['backroom-accent', '/brand/theme.css', '/brand/more.css'])

  const plain = await mount('/', m10Manifest(), incidental, { bootstrap: { accent: '#4f46e5' } })
  const accent = plain.$('#backroom-accent')
  assert.equal(accent?.parentElement, plain.dom.window.document.head, 'without them, it is appended to the head')
  assert.ok(plain.$('#backroom-bootstrap').compareDocumentPosition(accent) & plain.dom.window.Node.DOCUMENT_POSITION_FOLLOWING)
})

test('a remounted banner revalidates with the held ETag and keeps showing on 304', async () => {
  let hasBanner = true
  const schema = () => {
    const body = m30BannerSchema()
    body.panel.has_banner = hasBanner
    return body
  }
  let served = 0
  const remount = await mount('/', schema, (method, path) => {
    if (path !== '/banner') return incidental(method, path)
    served++
    return served === 1 ? { body: { banner: m30Banner({ dismissible: false }) }, headers: { ETag: '"b1"' } } : { status: 304, body: null, headers: { ETag: '"b1"' } }
  })
  assert.ok(remount.$('[data-banner]'), 'shown')
  hasBanner = false
  cacheApi(remount).revoke('m30:nothing')
  for (let tries = 0; tries < 20 && remount.$('[data-banner]'); tries++) await sleep(50)
  assert.ok(remount.$('[data-banner]') === null, 'unmounted with has_banner off')
  hasBanner = true
  cacheApi(remount).revoke('m30:nothing-again')
  for (let tries = 0; tries < 20 && remount.headers.filter((call) => call.path === '/banner').length < 2; tries++) await sleep(50)
  await sleep(100)
  const reads = remount.headers.filter((call) => call.path === '/banner')
  assert.equal(reads.length, 2, 'the remount reads it again')
  assert.equal(reads[1].headers['If-None-Match'], '"b1"', 'with the held ETag')
  assert.ok(remount.$('[data-banner]'), 'and a 304 keeps it shown')
})

test('a banner reply without a well-formed link renders without one, and the shell stays up', async () => {
  for (const link of [undefined, { label: 1, href: '/x' }, 'https://example.com', null]) {
    const banner = { id: 'nolink', tone: 'info', message: 'Hello **there**.', dismissible: false }
    if (link !== undefined) banner.link = link
    // Off the wire on purpose (the server drops a bad link): the SPA's own guard is under test.
    const app = await mount('/', m30BannerSchema(), (method, path) => (path === '/banner' ? { body: { banner }, __unchecked: link !== null /* a malformed banner the server never sends: the SPA's own guard is under test */ } : incidental(method, path)))
    const shown = app.$('[data-banner]')
    assert.ok(shown, `shown with link ${JSON.stringify(link)}`)
    assert.ok(shown.querySelector(':scope > a') === null, 'no link')
    assert.ok(app.$('aside nav'), 'the shell is still mounted')
  }
  const odd = await mount('/', m30BannerSchema(), (method, path) => (path === '/banner' ? { body: { banner: { id: 'odd', message: 'Hi.', tone: 'loud', link: null } }, __unchecked: true /* a tone the server never sends */ } : incidental(method, path)))
  assert.ok(odd.$('[data-banner]').className.includes('bg-muted'), 'an unknown tone is neutral')
  assert.ok(odd.$('[data-banner] button') === null, 'and without `dismissible: true` it has no close button')
})

test('of two nav entries on one path, the one whose query matches the URL best is the only one highlighted', async () => {
  const schema = m31Manifest({ navigation: 'sidebar' })
  const orders = schema.resources.find((resource) => resource.slug === 'orders')
  orders.home = '?view=unpaid'
  schema.resources.find((resource) => resource.slug === 'articles').home = '?filter[active][eq]=true'
  schema.nav = [
    { key: 'unpaid', label: 'Unpaid orders', group: 'Shop', icon: null, href: '/admin/resources/orders?filter[status][eq]=pending', external: false, spa: '/resources/orders?filter[status][eq]=pending', new_tab: false },
    { key: 'all', label: 'All orders', group: 'Shop', icon: null, href: '/admin/resources/orders', external: false, spa: '/resources/orders', new_tab: false },
  ]
  const app = await mount('/', schema, m31Api())
  const current = () => app.$$('aside nav a[aria-current=page]').map((anchor) => anchor.textContent.replace(/\d+$/, '').trim())
  const go = async (to) => {
    app.dom.window.history.pushState({}, '', `/admin${to}`)
    app.dom.window.dispatchEvent(new app.dom.window.PopStateEvent('popstate', { state: {} }))
    await sleep(120)
  }
  const cases = [
    ['/resources/orders?filter[status][eq]=pending', ['Unpaid orders'], 'the filter link, not Orders'],
    ['/resources/orders?filter%5Bstatus%5D%5Beq%5D=pending&page=2', ['Unpaid orders'], 'encoded, with a page'],
    ['/resources/orders?view=unpaid', ['Orders'], 'the resource\'s home view'],
    ['/resources/orders', ['Orders'], 'the unfiltered list: the resource wins a tie with the bare link'],
    ['/resources/orders?filter[status][eq]=paid', ['Orders'], 'another value: not the pending link'],
    ['/resources/orders/records/7', ['Orders'], 'a record'],
    ['/resources/articles?filter[active][eq]=true', ['Articles'], 'a home with a filter'],
    ['/resources/refunds', ['Refunds'], 'another resource'],
    ['/', ['Dashboard'], 'home'],
  ]
  for (const [to, expected, why] of cases) {
    await go(to)
    assert.deepEqual(current(), expected, `${to}: ${why}`)
  }
})

test('linkMatch: a link matches its path and every parameter it names, the closer the higher', async () => {
  const app = await mount('/', m10Manifest(), () => ({ body: { data: [] } }))
  const { linkMatch } = app.dom.window.__backroomPresentation
  assert.equal(linkMatch('/resources/orders', '?a=1&b=2', '/resources/orders?a=1'), 10_000 + '/resources/orders'.length)
  assert.equal(linkMatch('/resources/orders', '?a=1', '/resources/orders?a=1&b=2'), null, 'a parameter the URL lacks')
  assert.equal(linkMatch('/resources/orders', '?a=2', '/resources/orders?a=1'), null, 'another value')
  assert.equal(linkMatch('/resources/orders/records/7', '', '/resources/orders'), '/resources/orders'.length, 'below the path')
  assert.equal(linkMatch('/resources/ordersx', '', '/resources/orders'), null, 'a longer name is another path')
  assert.equal(linkMatch('/x', '', '/'), null, 'home is only itself')
})

test('the nav model keys every entry and group the same way for every layout', async () => {
  for (const navigation of ['top_bar', undefined]) {
    const app = await mount('/', m31Manifest({ navigation }), m31Api())
    const model = app.dom.window.__backroomNav()
    assert.deepEqual(model.head.map((entry) => entry.key), ['nav:dashboard', 'nav:approvals'])
    assert.deepEqual(model.groups.map((group) => [group.key, group.title]), [
      ['nav:group:shop', 'Shop'], ['nav:group:resources', 'Resources'], ['nav:group:ops', 'Ops'], ['nav:group:help', 'Help'],
    ], 'menu_order first, then as declared')
    assert.deepEqual(model.groups[0].entries.map((entry) => [entry.key, entry.label, entry.active]), [
      ['nav:resource:orders', 'Orders', false], ['nav:resource:refunds', 'Refunds', false],
      ['nav:link:0', 'Storefront', false], ['nav:link:2', 'All orders', false], ['nav:page:sales', 'Sales', false],
    ], 'resources, then nav links, then pages')
    assert.deepEqual(model.groups[2].entries.map((entry) => entry.key), ['nav:resource:tasks', 'nav:resource:jobs'], 'in_navigation: false is left out')
    assert.deepEqual([model.governance.key, ...model.governance.entries.map((entry) => entry.key)], ['nav:group:governance', 'nav:audit', 'nav:tokens'])
  }
  const app = await mount('/resources/orders', m31Manifest(), m31Api())
  const model = app.dom.window.__backroomNav()
  assert.equal(model.head[0].active, false)
  const shop = model.groups[0].entries
  assert.deepEqual(shop.map((entry) => entry.active), [true, false, false, false, false], 'a nav link to the current path is never active')
})

// Translated navigation groups.

test('translated groups keep their keys, titles and menu_order in both layouts', async () => {
  const catalog = { locale: 'ru', name: 'Русский', strings: {}, app: { Shop: 'Магазин', help: 'Помощь', Ops: 'Операции' } }
  for (const navigation of ['top_bar', undefined]) {
    const schema = m31Manifest({ navigation, menu_order: ['help', 'Shop'], group_keys: { Shop: 'shop', Ops: 'ops', help: 'help' } })
    schema.nav = schema.nav.map((item) => (item.label === 'Docs' ? { ...item, group: 'help' } : item))
    const app = await mount('/', schema, m31Api((_, path) => (path === '/admin/lang/ru.test.json' ? { body: catalog } : null)), { bootstrap: ruBootstrap })
    const model = app.dom.window.__backroomNav()
    assert.deepEqual(model.groups.map((group) => [group.key, group.title]), [
      ['nav:group:help', 'Помощь'], ['nav:group:shop', 'Магазин'], ['nav:group:resources', 'Resources'], ['nav:group:ops', 'Операции'],
    ], `${navigation}: the server's keys, translated titles, menu_order first`)
    if (navigation) {
      assert.ok(m31Trigger(app, 'Магазин'), 'the menu is titled in Russian')
      assert.ok([...m31Bar(app).querySelectorAll(':scope > a')].some((anchor) => anchor.textContent.startsWith('Docs')), 'the group of one is its link')
    } else {
      const titles = app.$$('aside nav p').map((title) => title.textContent)
      assert.deepEqual(titles, ['Помощь', 'Магазин', 'Resources', 'Операции', 'Governance'])
    }
  }
})

test('the top bar\'s left cluster shrinks below lg, and a long brand truncates in it', async () => {
  const app = await mount('/', m31Manifest(), m31Api(), { bootstrap: { panels: m30Panels } })
  const left = app.$('header [data-top-left]').className.split(' ')
  assert.ok(left.includes('min-w-0') && left.includes('lg:shrink-0') && !left.includes('shrink-0'), left.join(' '))
  const trigger = app.$('header [data-top-left] [data-panel-switcher]').className.split(' ')
  assert.ok(trigger.includes('max-w-full') && !trigger.includes('w-full'), trigger.join(' '))
  // The sidebar's switcher still fills its row.
  const sidebar = await mount('/', m31Manifest({ navigation: undefined }), m31Api(), { bootstrap: { panels: m30Panels } })
  assert.ok(sidebar.$('aside [data-panel-switcher]').className.split(' ').includes('w-full'))
})

test('Space on a link item follows it, with focus back on the trigger', async () => {
  const app = await mount('/', m31Manifest(), m31Api())
  const shop = m31Trigger(app, 'Shop')
  await app.click(shop)
  const sales = app.$$('[role=menu] [role=menuitem]').find((item) => item.textContent === 'Sales')
  sales.focus()
  assert.equal(m31Key(app, sales, ' '), false, 'the page does not scroll')
  await sleep(30)
  // The keydown alone doesn't follow it; the keyup does, while focus is still on the link
  // (a keyup on the trigger would click it open again in Firefox).
  assert.ok(app.$('[role=menu]') !== null && app.dom.window.document.activeElement === sales, 'nothing happens on keydown')
  assert.notEqual(app.dom.window.location.pathname, '/admin/pages/sales')
  assert.equal(sales.dispatchEvent(new app.dom.window.KeyboardEvent('keyup', { key: ' ', bubbles: true, cancelable: true })), false)
  await sleep(100)
  assert.ok(app.$('[role=menu]') === null, 'the menu closed')
  assert.ok(app.dom.window.document.activeElement === shop, 'focus is on the trigger')
  assert.equal(app.dom.window.location.pathname, '/admin/pages/sales')
})

test('the top-stack is measured again when a revalidated manifest switches layout', async () => {
  let navigation
  const observed = []
  const disconnected = []
  const schema = () => m31Manifest({ navigation })
  const app = await mount('/', () => schema(), m31Api(), {
    before: (window) => {
      window.ResizeObserver = class extends FixedResizeObserver {
        observe(target) {
          if (target.hasAttribute?.('data-shell-top')) observed.push(target)
          super.observe(target)
        }
        disconnect() {
          disconnected.push(this)
        }
      }
    },
  })
  assert.equal(observed.length, 1, 'the sidebar layout\'s stack')
  const first = observed[0]
  navigation = 'top_bar'
  app.dom.window.__backroomCache.revoke('item:none')
  for (let tries = 0; tries < 20 && !m31Bar(app); tries++) await sleep(50)
  assert.ok(m31Bar(app), 'the top bar now')
  assert.ok(!first.isConnected, 'the old stack is gone')
  assert.equal(observed.length, 2, 'the new stack is observed')
  assert.ok(observed[1].isConnected && observed[1] === app.$('[data-shell-top]'), 'the live one')
  assert.ok(disconnected.length >= 1, 'the old observer was disconnected')
  assert.equal(app.dom.window.document.documentElement.style.getPropertyValue('--shell-top'), '200px')
})

test('choosing a link in the drawer closes it', async () => {
  const app = await mount('/', m31Manifest({ navigation: undefined }), m31Api())
  await app.click(app.$('button[aria-label="Open menu"]'))
  const drawer = app.$('button[aria-label="Close menu"]').closest('aside')
  await app.click(drawer.querySelector('nav a[href$="/resources/orders"]'))
  assert.equal(app.dom.window.location.pathname, '/admin/resources/orders')
  assert.ok(app.$('button[aria-label="Close menu"]') === null, 'the drawer closed')
})

test('the mobile menu is a modal dialog: focus moves in, Escape closes it and focus returns', async () => {
  const app = await mount('/', m10Manifest(), () => ({ body: { data: [] } }))
  const document = app.dom.window.document
  const trigger = app.$('button[aria-label="Open menu"]')
  assert.equal(trigger.getAttribute('aria-expanded'), 'false')
  trigger.focus()
  await app.click(trigger)
  const dialog = app.$('[role=dialog][aria-modal=true]')
  assert.ok(dialog, 'the drawer is a modal dialog')
  assert.equal(dialog.getAttribute('aria-label'), 'Navigation')
  assert.equal(trigger.getAttribute('aria-expanded'), 'true')
  assert.equal(trigger.getAttribute('aria-controls'), dialog.id)
  assert.ok(dialog.contains(document.activeElement), 'focus is inside')
  assert.ok(document.getElementById('root').inert, 'the app behind it is inert')
  document.activeElement.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
  await sleep(100)
  assert.ok(app.$('[role=dialog][aria-modal=true]') === null, 'Escape closes it')
  assert.ok(document.activeElement === trigger, 'focus returns to the button')
  assert.ok(!document.getElementById('root').inert)
})

test('craft: every enabled control shows the hand cursor, a disabled one says it can\'t act', () => {
  const css = readFileSync(testUrl('../test-dist/app.css'), 'utf8')
  const pointer = /:is\(button,\[role=(")?button(")?\][^{]*\)\{cursor:pointer\}/.exec(css)
  assert.ok(pointer, 'one base rule for buttons and button-like roles')
  for (const part of ['[role=tab]', '[role=menuitem]', '[role=option]', 'summary', 'select']) assert.ok(pointer[0].replace(/"/g, '').includes(part), part)
  assert.match(css, /:is\(button,select,input\):disabled[^{]*\{cursor:not-allowed\}/)
  // The button variants no longer swallow the pointer when disabled (a title can say why).
  assert.doesNotMatch(css, /disabled\\:pointer-events-none/)
})

test('craft: the font stack names multi-weight faces before any generic one', () => {
  const css = readFileSync(testUrl('../test-dist/app.css'), 'utf8')
  const stack = /--font-sans:([^;}]*)/.exec(css)[1]
  assert.doesNotMatch(stack, /system-ui/, 'never a host-picked single-weight face')
  assert.ok(stack.indexOf('Liberation Sans') < stack.indexOf('sans-serif'), 'a Linux face with a bold before the generic family')
})

test('craft: a donut\'s slices wear the tones the server gave its categories', async () => {
  const data = chartData({ chart: 'donut', x: { type: 'category' }, categories: ['Paid', 'Refunded', 'Other'], series: [series('n', 'Orders', [3, 1, 2])], tones: ['positive', 'critical', null] })
  const schema = withDashboard(m10Manifest(), [widgetSlot('mix', 'chart')])
  const app = await mount('/', schema, shellFirst(() => ({ body: { data: widgetItem('mix', data) } })))
  const svg = app.$('[data-slot="mix"] svg.ts-chart')
  const fills = [...svg.querySelectorAll('path')].map((path) => path.getAttribute('fill') ?? path.style.fill)
  assert.ok(fills.includes('var(--positive)'), fills.join(' '))
  assert.ok(fills.includes('var(--critical)'))
  assert.ok(fills.some((fill) => /var\(--chart-\d\)/.test(fill ?? '')), 'a category without a tone keeps its palette slot')
})

test('craft: a goal past its target says by how much; only the bar and its value are clamped', async () => {
  const schema = withDashboard(m10Manifest(), [widgetSlot('goal', 'value')])
  const app = await mount('/', schema, shellFirst(() => ({ body: { data: widgetItem('goal', { kind: 'progress', value: 377, target: 150, format: fmt.number(0), label: null, polarity: 'higher_is_better' }) } })))
  const bar = app.$('[data-slot="goal"] [role=progressbar]')
  assert.equal(bar.getAttribute('aria-valuenow'), '150')
  assert.equal(bar.getAttribute('data-over'), 'true')
  assert.equal(app.$('[data-slot="goal"] [data-attainment]').textContent, '251 %')
})

test('craft: host.headerSlot() is a place in the header beside its controls; React leaves what an element puts there', async () => {
  const app = await m33ShellApp('/')
  const el = app.$('ext-tour')
  assert.equal(typeof el.values.host.headerSlot, 'function')
  const slot = el.values.host.headerSlot()
  assert.ok(slot && app.$('header').contains(slot), 'in the header')
  assert.ok(slot.nextElementSibling === app.$('[data-search]'), 'before Search')
  const mine = app.dom.window.document.createElement('button')
  slot.append(mine)
  await app.click(m31Trigger(app, 'Shop'))
  await app.click(m33One(app, 'nav:resource:orders', app.$('[role=menu]')))
  await m32Until(() => el.values.route.view === 'list')
  assert.ok(mine.isConnected && slot.contains(mine), 'a navigation keeps it')
})

test('craft: hovering a bar dims the other bars, mutes a zero in the tip, and leaves no dot behind', async () => {
  const data = chartData({
    chart: 'bar', stacked: true,
    series: [{ key: 'paid', label: 'Paid', values: [3, 5, 4], tone: 'positive' }, { key: 'refunded', label: 'Refunded', values: [0, 0, 0], tone: 'critical' }],
  })
  const schema = withDashboard(m10Manifest(), [widgetSlot('mix', 'chart')])
  const app = await mount('/', schema, () => ({ body: { data: widgetItem('mix', data) } }))
  const view = app.$('[data-slot="mix"] .chart-view')
  const svg = view.querySelector('svg.ts-chart')
  svg.focus()
  svg.dispatchEvent(new app.dom.window.FocusEvent('focus'))
  svg.dispatchEvent(new app.dom.window.FocusEvent('focusin', { bubbles: true }))
  await sleep(30)
  svg.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }))
  await sleep(30)
  const tip = app.$('.chart-tip')
  assert.ok(tip, 'a tooltip')
  const hot = [...view.querySelectorAll('[data-hot]')]
  assert.ok(hot.length > 0, 'the focused column\'s bars are marked')
  assert.equal(view.getAttribute('data-focused'), 'true', 'so the others dim')
  const column = (bar) => /:(\d+)$/.exec(bar.getAttribute('data-ts-key'))?.[1]
  assert.ok(hot.every((bar) => column(bar) === column(hot[0])), 'one column only')
  const zero = [...tip.querySelectorAll('[data-tip-row]')].filter((row) => row.hasAttribute('data-zero'))
  assert.equal(zero.length, 1, 'the zero row is quieter')
  assert.match(zero[0].querySelector('[data-numeric]').className, /text-muted-foreground/)
  assert.doesNotMatch(zero[0].className, /opacity-/)
  assert.equal(view.querySelectorAll('.ts-chart__focus-layer--default circle').length, 0, 'no focus dot on a bar')
  svg.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
  await sleep(30)
  assert.equal(view.querySelectorAll('[data-hot]').length, 0, 'leaving clears the marks')
  assert.equal(view.hasAttribute('data-focused'), false)
  const css = readFileSync(testUrl('../test-dist/app.css'), 'utf8')
  assert.match(css, /\.chart-view\[data-focused\][^{]*:not\(\[data-hot\]\)\{opacity:\.45\}/)
})

test('the minute timers read the inbox and the badges only while the tab is visible and online', async () => {
  // The bundle's timers are this process's: keep the ones that fire each minute, to fire them by hand.
  const minutely = new Map()
  const { setInterval: start, clearInterval: stop } = globalThis
  globalThis.setInterval = (run, ms, ...rest) => {
    const timer = start(run, ms, ...rest)
    if (ms === 60_000) minutely.set(timer, run)
    return timer
  }
  globalThis.clearInterval = (timer) => {
    minutely.delete(timer)
    stop(timer)
  }
  try {
    const app = await mount('/', m31Manifest(), m31Api())
    const reads = () => ['/inbox', '/badges'].map((path) => app.calls.filter((call) => call.path === path).length)
    const minute = async () => {
      for (const run of [...minutely.values()]) run()
      await sleep(100)
    }
    const set = (target, name, value) => Object.defineProperty(target, name, { value, configurable: true })
    const { document, navigator, Event } = app.dom.window
    const show = async (visible) => {
      set(document, 'hidden', !visible)
      set(document, 'visibilityState', visible ? 'visible' : 'hidden')
      document.dispatchEvent(new Event('visibilitychange'))
      await sleep(100)
    }
    const [inboxes, badges] = reads()
    const after = (times) => [inboxes + times, badges + times]
    assert.ok(inboxes > 0 && badges > 0, 'both load with the page')

    await minute()
    assert.deepEqual(reads(), after(1), 'a visible tab reads both each minute')
    await show(false)
    await minute()
    await minute()
    assert.deepEqual(reads(), after(1), 'a hidden tab reads nothing')
    await show(true)
    assert.deepEqual(reads(), after(2), 'coming back reads both at once')
    set(navigator, 'onLine', false)
    await minute()
    assert.deepEqual(reads(), after(2), 'an offline tab reads nothing')
    set(navigator, 'onLine', true)
    await minute()
    assert.deepEqual(reads(), after(3), 'and the timers go on')
  } finally {
    globalThis.setInterval = start
    globalThis.clearInterval = stop
  }
})
