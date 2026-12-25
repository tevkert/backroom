// The layout geometry check: where every field and card of the demo's forms and record pages sits,
// at several window widths, in a real browser. Not part of `npm test`.
//
//   npm i --no-save playwright-core
//   # The demo with DEMO_LATENCY=false, migrated and seeded, served on a port:
//   BASE_URL=http://127.0.0.1:8000 node test/layout.browser.mjs capture $SCRATCH/geometry/main.json
//   node test/layout.browser.mjs compare $SCRATCH/geometry/main.json $SCRATCH/geometry/branch.json
//   LAYOUT_SHOTS=$SCRATCH/geometry node test/layout.browser.mjs rows $SCRATCH/geometry/rows.json
//
// `capture` signs in as the demo admin and records, per page and width, each field's box (forms by
// `[data-field]`, the record page by its `field:` landmark) and the box of the card holding it.
// It fails when a page shows no field. `compare` first checks that both captures list the same
// pages and, per page, the same field identities in the same order, so an empty or partial
// selection can't pass; then every box must match within 0.5 px. `LAYOUT_ALLOW=name,name` lists
// fields allowed to move (a deliberate fix), each reported.
//
// `rows <out>` measures the demo's Products row (edit form and record page, en and ru, at
// LAYOUT_ROW_WIDTHS): the row's width in rem, whether its stacks sit side by side against the
// threshold its class names, every grid's computed track count against what its container query
// asks for, and overflow. The row must sit side by side at LAYOUT_MUST_SPLIT px (default 1366). It
// also checks the compact forms: the Orders customer quick-create dialog keeps one column, the
// Shop settings section two from the `sm` width, each with a full-width footer. LAYOUT_SHOTS=<dir>
// saves a screenshot of each row.
//
// `CHROME_PATH` picks the browser binary (default: playwright's cached Chromium, else Chrome).
import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs'
import { homedir } from 'node:os'
import { dirname, join } from 'node:path'

const BASE = (process.env.BASE_URL ?? 'http://127.0.0.1:8000').replace(/\/$/, '')
const EMAIL = process.env.DEMO_EMAIL ?? 'admin@example.com'
const PASSWORD = process.env.DEMO_PASSWORD ?? 'password'
const WIDTHS = (process.env.LAYOUT_WIDTHS ?? '375,768,1024,1280,1366,1440').split(',').map(Number)
const RESOURCES = (process.env.LAYOUT_RESOURCES ?? 'orders,articles,suppliers,shop-settings,products').split(',')
const TOLERANCE = 0.5

/**
 * The pages of one resource: create, edit and the record page of the first record its list
 * shows. Ids differ between seeds (orders use UUIDs), so the id comes from the list itself;
 * comparing two captures assumes both servers share one database.
 */
const pagesOf = (slug, id) => [
  { name: `${slug}/new`, path: `/admin/resources/${slug}/new`, detail: false },
  { name: `${slug}/edit`, path: `/admin/resources/${slug}/records/${encodeURIComponent(id)}/edit`, detail: false },
  { name: `${slug}/detail`, path: `/admin/resources/${slug}/records/${encodeURIComponent(id)}`, detail: true },
]

/**
 * Backroom's own record body. A record page whose resource declares a detail screen (the demo's
 * Products sheet, the Suppliers review) opens on the screen; its toggle's last option is the
 * standard body in every locale, and the page remembers the choice.
 */
async function standardBody(page) {
  const options = page.locator('main [data-screen-toggle] [role=tab]')
  await options.first().waitFor({ timeout: 1000 }).catch(() => {})
  if ((await options.count()) === 0) return
  await options.last().click()
  await page.waitForLoadState('networkidle')
}

/** The id of the first row the signed-in user's list of `slug` shows. */
async function firstId(page, slug) {
  await page.goto(`${BASE}/admin/resources/${slug}`, { waitUntil: 'networkidle' })
  await page.waitForSelector('main tr[data-backroom-scope^="row:"]', { timeout: 15000 }).catch(() => {})
  const scope = await page.evaluate(() => document.querySelector('main tr[data-backroom-scope^="row:"]')?.getAttribute('data-backroom-scope') ?? null)
  if (scope === null) throw new Error(`${slug}: the list shows no row`)
  return scope.slice('row:'.length)
}

function chromePath() {
  if (process.env.CHROME_PATH) return process.env.CHROME_PATH
  const cache = join(homedir(), '.cache/ms-playwright')
  if (existsSync(cache)) {
    const builds = readdirSync(cache).filter((name) => /^chromium-\d+$/.test(name)).sort()
    for (const build of builds.reverse()) {
      const binary = join(cache, build, 'chrome-linux64/chrome')
      if (existsSync(binary)) return binary
    }
  }
  return undefined
}

async function browser() {
  let chromium
  try {
    ;({ chromium } = await import('playwright-core'))
  } catch {
    console.error('playwright-core is not installed. Run `npm i --no-save playwright-core` and try again.')
    process.exit(2)
  }
  const executablePath = chromePath()
  return chromium.launch(executablePath ? { executablePath } : { channel: 'chrome' })
}

async function signIn(context) {
  const page = await context.newPage()
  await page.goto(`${BASE}/login`)
  await page.fill('input[name=email]', EMAIL)
  await page.fill('input[name=password]', PASSWORD)
  await Promise.all([page.waitForURL(/\/admin/), page.click('button[type=submit]')])
  return page
}

/** Every field's box and its card's box on the page now, in document order. */
function measure(detail) {
  const fields = detail
    ? [...document.querySelectorAll('main [data-backroom-target^="field:"]')].map((element) => [element.getAttribute('data-backroom-target').slice(6), element])
    : [...document.querySelectorAll('main form [data-field]')].map((element) => [element.dataset.field, element])
  const box = (element) => {
    const rect = element.getBoundingClientRect()
    return { x: rect.x, y: rect.y + window.scrollY, w: rect.width, h: rect.height }
  }
  return {
    width: document.documentElement.scrollWidth,
    fields: fields
      .filter(([, element]) => element.getClientRects().length > 0)
      .map(([name, element]) => ({ name, box: box(element), card: element.closest('.rounded-lg.border') ? box(element.closest('.rounded-lg.border')) : null })),
  }
}

async function capture(out) {
  const run = await browser()
  const result = { base: BASE, pages: {} }
  try {
    for (const width of WIDTHS) {
      const context = await run.newContext({ viewport: { width, height: 900 } })
      const page = await signIn(context)
      for (const slug of RESOURCES) {
        for (const target of pagesOf(slug, await firstId(page, slug))) {
          const response = await page.goto(`${BASE}${target.path}`, { waitUntil: 'networkidle' })
          if (!response?.ok()) throw new Error(`${target.name}: ${response?.status()}`)
          if (target.detail) await standardBody(page)
          await page.waitForSelector(target.detail ? 'main [data-backroom-target^="field:"]' : 'main form [data-field]', { timeout: 15000 }).catch(() => {})
          await page.waitForTimeout(300)
          const measured = await page.evaluate(measure, target.detail)
          if (measured.fields.length === 0) throw new Error(`${target.name} at ${width} px shows no field`)
          result.pages[`${target.name}@${width}`] = measured
        }
      }
      await context.close()
    }
  } finally {
    await run.close()
  }
  mkdirSync(dirname(out), { recursive: true })
  writeFileSync(out, `${JSON.stringify(result, null, 1)}\n`)
  const counts = Object.values(result.pages).map((page) => page.fields.length)
  console.log(`layout geometry: ${counts.length} pages, ${counts.reduce((a, b) => a + b, 0)} field boxes -> ${out}`)
}

function compare(a, b) {
  const was = JSON.parse(readFileSync(a, 'utf8')).pages
  const now = JSON.parse(readFileSync(b, 'utf8')).pages
  const allowed = new Set((process.env.LAYOUT_ALLOW ?? '').split(',').filter(Boolean))
  const problems = []
  const pages = Object.keys(was)
  if (pages.length === 0) problems.push('the first capture has no pages')
  if (pages.join() !== Object.keys(now).join()) problems.push(`different pages:\n  ${pages.join(' ')}\n  ${Object.keys(now).join(' ')}`)
  let boxes = 0
  let moved = 0
  for (const name of pages) {
    const before = was[name]
    const after = now[name]
    if (!after) continue
    const ids = (page) => page.fields.map((field) => field.name).join(',')
    if (before.fields.length === 0 || ids(before) !== ids(after)) {
      problems.push(`${name}: fields differ\n  ${ids(before)}\n  ${ids(after)}`)
      continue
    }
    if (before.width !== after.width) problems.push(`${name}: page width ${before.width} -> ${after.width}`)
    before.fields.forEach((field, index) => {
      const other = after.fields[index]
      const off = (x, y) => x && y && ['x', 'y', 'w', 'h'].some((key) => Math.abs(x[key] - y[key]) > TOLERANCE)
      boxes += 1
      if (off(field.box, other.box) || off(field.card, other.card) || Boolean(field.card) !== Boolean(other.card)) {
        const line = `${name}: ${field.name} ${JSON.stringify(field.box)} -> ${JSON.stringify(other.box)}`
        if (allowed.has(field.name)) {
          moved += 1
          console.log(`allowed ${line}`)
        } else {
          problems.push(line)
        }
      }
    })
  }
  for (const problem of problems) console.log(`MOVED ${problem}`)
  console.log(`layout geometry: ${boxes} boxes compared over ${pages.length} pages, ${moved} allowed moves, ${problems.length} problems`)
  process.exit(problems.length > 0 ? 1 : 0)
}

// --- rows: the branch's row and compact dialogs, measured ------------------------------------------

const ROW_WIDTHS = (process.env.LAYOUT_ROW_WIDTHS ?? '375,1024,1280,1366,1440,1920').split(',').map(Number)
const ROW_LOCALES = (process.env.LAYOUT_LOCALES ?? 'en,ru').split(',')
/** The width at which the demo's row must already sit side by side, on the form and the record page. */
const MUST_SPLIT = Number(process.env.LAYOUT_MUST_SPLIT ?? 1366)
const SHOTS = process.env.LAYOUT_SHOTS

/** Switches the signed-in person's language, as the Account menu does. */
async function useLocale(page, locale) {
  if (locale === 'en') return
  const status = await page.evaluate(async (locale) => {
    const xsrf = decodeURIComponent(document.cookie.split('; ').find((part) => part.startsWith('XSRF-TOKEN='))?.split('=')[1] ?? '')
    const identity = JSON.parse(document.getElementById('backroom-bootstrap').textContent).identity
    const reply = await fetch('/admin/api/v2/locale', { method: 'POST', credentials: 'same-origin', headers: { 'X-Backroom-Identity': identity, Accept: 'application/json', 'Content-Type': 'application/json', 'X-XSRF-TOKEN': xsrf }, body: JSON.stringify({ locale }) })
    return reply.status
  }, locale)
  if (status !== 204) throw new Error(`POST locale answered ${status}`)
}

/**
 * Every row on the page: its width in rem, the threshold its class names, whether its stacks sit
 * side by side, overflow, and each grid's computed track count against what its classes ask for at
 * its container's width.
 */
function measureRows() {
  const rem = parseFloat(getComputedStyle(document.documentElement).fontSize)
  const tracks = (grid) => getComputedStyle(grid).gridTemplateColumns.split(' ').filter(Boolean).length
  /** The columns a grid's container query asks for at `width` px: `@[Nrem]:grid-cols-M`. */
  const asked = (grid, width) => {
    const match = /@\[(\d+)rem\]:grid-cols-(\d+)/.exec(grid.className)
    return match && width >= Number(match[1]) * rem ? Number(match[2]) : 1
  }
  return [...document.querySelectorAll('main [data-row]')].filter((row) => row.getClientRects().length > 0).map((row) => {
    const grid = row.firstElementChild
    const stacks = [...grid.children]
    const width = row.getBoundingClientRect().width
    const threshold = Number(/@\[(\d+)rem\]:grid-cols-\[var/.exec(grid.className)?.[1] ?? 0)
    const boxes = stacks.map((stack) => stack.getBoundingClientRect())
    const split = boxes.length > 1 && boxes.every((box) => Math.abs(box.top - boxes[0].top) < 1)
    const grids = stacks.flatMap((stack) => [...stack.querySelectorAll('.grid')].map((inner) => ({
      stack: stack.dataset.stack,
      width: stack.getBoundingClientRect().width / rem,
      tracks: tracks(inner),
      expected: asked(inner, stack.getBoundingClientRect().width),
      classes: inner.className,
    })))
    const overflowing = [row, ...stacks, ...row.querySelectorAll('label, dd, dt, [data-field], [data-backroom-target]')]
      .filter((element) => element.scrollWidth > element.clientWidth + 1 && getComputedStyle(element).overflowX === 'visible')
      .map((element) => element.dataset.field ?? element.dataset.backroomTarget ?? element.tagName)
    return {
      row: row.dataset.row,
      widthRem: Math.round((width / rem) * 10) / 10,
      threshold,
      split,
      expectedSplit: stacks.length > 1 && width >= threshold * rem,
      rowTracks: tracks(grid),
      stacks: stacks.map((stack, index) => ({ stack: stack.dataset.stack, widthRem: Math.round((boxes[index].width / rem) * 10) / 10 })),
      grids,
      overflowing,
      pageOverflow: document.documentElement.scrollWidth > document.documentElement.clientWidth,
    }
  })
}

/** A compact form's computed track count, and whether its footer spans the form's content. */
function measureCompact(selector) {
  const form = document.querySelector(selector)
  if (!form) return null
  const style = getComputedStyle(form)
  const footer = form.lastElementChild.getBoundingClientRect()
  const content = form.getBoundingClientRect().width - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight)
  return { tracks: style.gridTemplateColumns.split(' ').filter(Boolean).length, footerFull: Math.abs(footer.width - content) < 1 }
}

async function rows(out) {
  const run = await browser()
  const result = { base: BASE, pages: {}, dialogs: {} }
  const problems = []
  try {
    for (const locale of ROW_LOCALES) {
      for (const width of ROW_WIDTHS) {
        const context = await run.newContext({ viewport: { width, height: 900 } })
        const page = await signIn(context)
        await useLocale(page, locale)
        const id = await firstId(page, 'products')
        for (const [name, path] of [['form', `/admin/resources/products/records/${encodeURIComponent(id)}/edit`], ['detail', `/admin/resources/products/records/${encodeURIComponent(id)}`]]) {
          await page.goto(`${BASE}${path}`, { waitUntil: 'networkidle' })
          if (name === 'detail') await standardBody(page)
          await page.waitForSelector('main [data-row]', { timeout: 15000 }).catch(() => {})
          await page.waitForTimeout(300)
          const measured = await page.evaluate(measureRows)
          const key = `${locale}/${name}@${width}`
          result.pages[key] = measured
          if (measured.length === 0) problems.push(`${key}: no row`)
          for (const row of measured) {
            if (row.split !== row.expectedSplit) problems.push(`${key}: ${row.row} split ${row.split}, its class says ${row.expectedSplit} at ${row.widthRem} rem`)
            if (row.rowTracks !== (row.split ? row.stacks.length : 1)) problems.push(`${key}: ${row.row} has ${row.rowTracks} tracks`)
            for (const grid of row.grids) {
              if (grid.tracks !== grid.expected) problems.push(`${key}: a grid in stack ${grid.stack} (${grid.width.toFixed(1)} rem) has ${grid.tracks} tracks, expected ${grid.expected}`)
            }
            if (row.overflowing.length) problems.push(`${key}: overflow in ${row.overflowing.join(', ')}`)
            if (row.pageOverflow) problems.push(`${key}: the page scrolls sideways`)
            if (width === MUST_SPLIT && !row.split) problems.push(`${key}: ${row.row} doesn't sit side by side at ${MUST_SPLIT} px`)
            console.log(`${key}: ${row.row} ${row.widthRem} rem, threshold ${row.threshold} rem, ${row.split ? 'side by side' : 'stacked'} [${row.stacks.map((stack) => stack.widthRem).join(' | ')}]`)
          }
          if (SHOTS) {
            mkdirSync(SHOTS, { recursive: true })
            await page.locator('main [data-row]').first().screenshot({ path: join(SHOTS, `${locale}-${name}-${width}.png`) }).catch(() => {})
          }
        }
        await context.close()
      }
    }
    // Compact forms: a quick-create dialog (one column) and a page section (two columns).
    for (const width of [375, 1440]) {
      const context = await run.newContext({ viewport: { width, height: 900 } })
      const page = await signIn(context)
      await page.goto(`${BASE}/admin/resources/orders/new`, { waitUntil: 'networkidle' })
      const create = page.locator('[data-field="customer_id"] [data-inline-create]')
      await create.first().click({ timeout: 15000 })
      await page.waitForSelector('[role=dialog] [data-inline-form] form', { timeout: 15000 })
      const single = await page.evaluate(measureCompact, '[role=dialog] [data-inline-form] form')
      await page.goto(`${BASE}/admin/pages/shop-settings`, { waitUntil: 'networkidle' })
      await page.waitForSelector('main [data-section] form', { timeout: 15000 }).catch(() => {})
      const section = await page.evaluate(measureCompact, 'main [data-section] form')
      result.dialogs[width] = { single, section }
      console.log(`compact @${width}: quick create ${JSON.stringify(single)}, page section ${JSON.stringify(section)}`)
      if (single?.tracks !== 1 || !single?.footerFull) problems.push(`quick create @${width}: ${JSON.stringify(single)}`)
      if (section?.tracks !== (width >= 640 ? 2 : 1) || !section?.footerFull) problems.push(`page section @${width}: ${JSON.stringify(section)}`)
      await context.close()
    }
  } finally {
    await run.close()
  }
  mkdirSync(dirname(out), { recursive: true })
  writeFileSync(out, `${JSON.stringify(result, null, 1)}\n`)
  for (const problem of problems) console.log(`PROBLEM ${problem}`)
  console.log(`layout rows: ${Object.keys(result.pages).length} pages, ${problems.length} problems -> ${out}`)
  process.exit(problems.length > 0 ? 1 : 0)
}

const [mode, first, second] = process.argv.slice(2)
if (mode === 'capture') await capture(first)
else if (mode === 'compare') compare(first, second)
else if (mode === 'rows') await rows(first)
else {
  console.error('usage: node test/layout.browser.mjs capture <out> | compare <a> <b> | rows <out>')
  process.exit(2)
}
