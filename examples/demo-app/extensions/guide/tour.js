// `guide-tour`, on backroom's extension kit: a "Take the tour" button in the header (its words in
// English or Russian, by the page's `lang`) and a few steps that point at the panel's own UI through
// its landmarks (`host.landmark`). The steps follow the layout (`context.navStyle`): `main` has the
// sidebar, `portal` the top bar. Landmarks are built from slugs and ids, so the tour works in Russian
// too. Progress is kept per panel and person in sessionStorage, so it survives navigation and a
// remount in this tab.
import { defineElement, h } from '/vendor/backroom/kit/v1/kit.js'

/** The steps per layout, by landmark. `go` navigates there on Next; `on` limits a step to a view. */
const STEPS = {
  sidebar: [
    { target: 'nav:dashboard', text: 'dashboard' },
    { target: 'widget:order-status-strip', text: 'strip', on: 'dashboard' },
    { target: 'nav:group:shop', text: 'shop' },
    { target: 'nav:resource:orders', text: 'orders', go: '/resources/orders' },
    { target: 'filters', text: 'filters', on: 'list' },
    { target: 'create', text: 'create', on: 'list' },
    { target: 'search', text: 'search' },
  ],
  top_bar: [
    { target: 'nav:dashboard', text: 'overview' },
    { target: 'nav:group:orders', text: 'portal_orders_menu' },
    // While the menu is closed, `host.landmark` finds the trigger that holds this entry.
    { target: 'nav:resource:orders', text: 'portal_orders', go: '/resources/orders' },
    { target: 'filters', text: 'filters', on: 'list' },
    { target: 'search', text: 'search' },
  ],
}

/** The tour's words in the panel's language (the page's `lang`), English otherwise. */
const WORDS = {
  en: {
    launcher: 'Take the tour',
    tour: 'Tour',
    close: 'Close',
    next: 'Next',
    done: 'Done',
    hidden: 'Open the menu to see it.',
    dashboard: 'The dashboard: the shop at a glance.',
    strip: 'Orders by status. Click a status to see its orders.',
    shop: 'Everything about the shop is in this group.',
    orders: 'Orders live here.',
    filters: 'Narrow the list down here.',
    create: 'Start a new order here.',
    search: 'Search everything, or press {shortcut}.',
    overview: 'Your overview.',
    portal_orders_menu: 'Your orders and refund requests are in this menu.',
    portal_orders: 'Your orders.',
  },
  ru: {
    launcher: 'Пройти обзор',
    tour: 'Обзор',
    close: 'Закрыть',
    next: 'Дальше',
    done: 'Готово',
    hidden: 'Откройте меню, чтобы увидеть.',
    dashboard: 'Сводка: весь магазин на одном экране.',
    strip: 'Заказы по статусам. Нажмите на статус, чтобы увидеть его заказы.',
    shop: 'Всё о магазине собрано в этой группе.',
    orders: 'Здесь находятся заказы.',
    filters: 'Здесь можно сузить список.',
    create: 'Здесь создаётся новый заказ.',
    search: 'Ищите по всему разделу или нажмите {shortcut}.',
    overview: 'Ваша сводка.',
    portal_orders_menu: 'Ваши заказы и запросы на возврат — в этом меню.',
    portal_orders: 'Ваши заказы.',
  },
}

/** The palette's shortcut as this platform writes it. */
const SHORTCUT = /mac|iphone|ipad|ipod/i.test(/** @type {{ userAgentData?: { platform: string } }} */ (navigator).userAgentData?.platform || navigator.platform || '') ? '⌘K' : 'Ctrl+K'

/** `key`'s text in the page's language. */
function say(key) {
  const lang = (document.documentElement.lang || 'en').slice(0, 2)
  return ((WORDS[lang] ?? WORDS.en)[key] ?? WORDS.en[key]).replace('{shortcut}', SHORTCUT)
}

/** A small compass glyph for the launcher (decorative: the button is named by its label). */
function glyph() {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg')
  svg.setAttribute('viewBox', '0 0 24 24')
  // Its size before the stylesheet arrives, so it never paints at the width of its box.
  svg.setAttribute('width', '16')
  svg.setAttribute('height', '16')
  svg.setAttribute('aria-hidden', 'true')
  svg.innerHTML = '<circle cx="12" cy="12" r="10" fill="none" stroke="currentColor" stroke-width="2"/><path d="m16.24 7.76-2.12 6.36-6.36 2.12 2.12-6.36z" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round"/>'
  return svg
}

/**
 * The docked launcher's own element: the kit styles its shadow root from the host (adopted, or
 * linked under the page's nonce), so the button looks the same in the header as floating.
 */
defineElement('guide-launcher', {
  styles: ':host { display: flex; }',
  render() {},
})

/** Each tour's parts and progress, by element. */
const tours = new WeakMap()

defineElement('guide-tour', {
  seam: 'shell',
  /**
   * The tour's shortcuts (Escape closes, → goes on), while connected. Not while one of backroom's
   * dialogs makes the element inert, not for a key something else handled, and not while typing in
   * a field.
   */
  connected(el, signal) {
    document.addEventListener(
      'keydown',
      (event) => {
        if (el.closest('[inert]') || step(el) === null || event.defaultPrevented || editable(event.composedPath()[0])) return
        // backroom's menus close on Escape without `preventDefault`: that Escape is the menu's.
        if (event.key === 'Escape' && !document.querySelector('[role=menu]')) stop(el)
        if (event.key === 'ArrowRight') next(el)
      },
      { signal },
    )
  },
  disconnected(el) {
    const tour = tours.get(el)
    tour?.docked?.remove()
    tour?.watch?.disconnect()
    clearTimeout(tour?.skip)
  },
  render(el, { first }) {
    if (first) {
      const button = h('button', { type: 'button', class: 'launcher', title: say('launcher'), onclick: () => start(el) }, glyph(), h('span', { class: 'label' }, say('launcher')))
      const ring = h('div', { class: 'ring', hidden: true })
      // Fixed at z-index 45: above the sticky header, under backroom's dialogs, and inert with the
      // page while one is open.
      const bubble = h('div', { class: 'bubble', role: 'dialog', 'aria-label': say('tour'), hidden: true })
      const root = h('div', null, ring, bubble)
      tours.set(el, { button, ring, bubble, root, docked: null, watch: null, skip: undefined, memory: null })
      el.shadowRoot.replaceChildren(root)
    }
    update(el)
  },
})

/** The steps for this layout. */
const stepsOf = (el) => STEPS[el.context.navStyle] ?? STEPS.sidebar

/** Per panel and person: someone else signing in to this tab starts with no tour open. */
const keyOf = (el) => `guide-tour:${el.context.panel}:${el.actor.id}`

/** The current step's index, or `null` when the tour isn't running. */
function step(el) {
  try {
    const saved = sessionStorage.getItem(keyOf(el))
    return saved === null ? null : Number(saved)
  } catch {
    return tours.get(el).memory
  }
}

function setStep(el, index) {
  tours.get(el).memory = index
  try {
    if (index === null) sessionStorage.removeItem(keyOf(el))
    else sessionStorage.setItem(keyOf(el), String(index))
  } catch {
    // Storage is blocked: the tour still runs on this page.
  }
}

/**
 * The launcher lives in the header, beside backroom's own controls (`host.headerSlot()`), so it
 * never covers a button or a row: in a `guide-launcher` there, with the guide's styles. A backroom
 * without the slot gets the floating pill instead.
 */
function dock(el) {
  const tour = tours.get(el)
  const slot = el.host.headerSlot?.() ?? null
  if (!slot) {
    tour.button.classList.remove('docked')
    if (tour.button.parentNode !== tour.root) tour.root.prepend(tour.button)
    return
  }
  if (!tour.docked) {
    tour.docked = document.createElement('guide-launcher')
    tour.docked.host = el.host
  }
  tour.button.classList.add('docked')
  if (tour.button.parentNode !== tour.docked.shadowRoot) tour.docked.shadowRoot.append(tour.button)
  if (tour.docked.parentNode !== slot) slot.append(tour.docked)
}

function update(el) {
  // Each update checks the header still holds the launcher (a new layout renders a new header).
  dock(el)
  const index = step(el)
  if (index === null) return hide(el)
  show(el, index)
}

function start(el) {
  setStep(el, 0)
  update(el)
}

function stop(el) {
  setStep(el, null)
  hide(el)
}

function next(el) {
  const index = step(el)
  if (index === null) return
  const steps = stepsOf(el)
  const current = steps[index]
  setStep(el, index + 1 < steps.length ? index + 1 : null)
  if (current?.go && el.route.path !== current.go) el.host.navigate(current.go)
  else update(el)
}

/** Points at step `index`'s landmark, waiting while the page renders it. */
function show(el, index) {
  const tour = tours.get(el)
  const steps = stepsOf(el)
  const current = steps[index]
  if (!current) return stop(el)
  // A step for another view is skipped.
  if (current.on && el.route.view !== current.on) {
    setStep(el, index + 1 < steps.length ? index + 1 : null)
    return update(el)
  }
  const find = () => el.host.landmark?.(current.target) ?? null
  tour.watch?.disconnect()
  clearTimeout(tour.skip)
  const found = find()
  if (found) return point(el, found, current, index)
  const watch = new MutationObserver(() => {
    const late = find()
    if (late) {
      watch.disconnect()
      clearTimeout(tour.skip)
      point(el, late, current, index)
    }
  })
  tour.watch = watch
  watch.observe(document.body, { childList: true, subtree: true })
  // Still not visible (a phone with the drawer closed, or something this person can't see): say
  // where it is instead. The drawer's button sits at the top left.
  tour.skip = setTimeout(() => {
    watch.disconnect()
    point(el, null, { text: `${say(current.text)} ${say('hidden')}`, said: true }, index)
  }, 1200)
}

function point(el, element, current, index) {
  const { ring, bubble, button } = tours.get(el)
  const steps = stepsOf(el)
  const box = element?.getBoundingClientRect() ?? { top: 8, left: 8, width: 40, height: 36, bottom: 44 }
  Object.assign(ring.style, { top: `${box.top - 4}px`, left: `${box.left - 4}px`, width: `${box.width + 8}px`, height: `${box.height + 8}px` })
  Object.assign(bubble.style, { top: `${Math.min(box.bottom + 12, innerHeight - 160)}px`, left: `${Math.max(12, Math.min(box.left, innerWidth - 300))}px` })
  const last = index === steps.length - 1
  bubble.replaceChildren(
    h('p', null, current.said ? current.text : say(current.text)),
    h('p', { class: 'muted' }, `${index + 1} / ${steps.length}`),
    h(
      'div',
      { class: 'row' },
      h('button', { type: 'button', onclick: () => stop(el) }, say('close')),
      h('button', { type: 'button', class: 'primary', onclick: () => next(el) }, last ? say('done') : say('next')),
    ),
  )
  ring.hidden = false
  bubble.hidden = false
  // The floating pill steps aside while the tour runs; a docked one keeps its place in the header.
  button.hidden = !button.classList.contains('docked')
}

function hide(el) {
  const tour = tours.get(el)
  tour.watch?.disconnect()
  clearTimeout(tour.skip)
  tour.ring.hidden = true
  tour.bubble.hidden = true
  tour.button.hidden = false
}

/** Whether `node` takes typing: a field, a select or editable content. */
function editable(node) {
  return node instanceof HTMLElement && (node.matches('input, textarea, select, [contenteditable]:not([contenteditable="false"])') || node.isContentEditable)
}

