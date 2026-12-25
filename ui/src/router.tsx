import { type ComponentProps, useEffect, useRef, useState } from 'react'
import { bootstrap, panelId } from './api/client'
import { canonicalPath } from './api/paths'
import { abortPolls, setNavigationProvider, speculatively } from './lib/data'
import { HOLD_MS, trackProgress } from './lib/pending'

const base = bootstrap.webPath === '/' ? '' : bootstrap.webPath
/** The committed location changed: pages render it. */
const CHANGED = 'backroom:location'
/** The URL (the pending location) changed: the sidebar and breadcrumbs follow it at once. */
const PENDING = 'backroom:pending-location'

function urlPath(): string {
  const path = window.location.pathname
  const relative = path.startsWith(base) ? path.slice(base.length) : path
  return relative === '' ? '/' : relative
}

/** `to` (a path with its query and hash) with an old record page's path moved to today's. */
function canonical(to: string): string {
  const at = to.search(/[?#]/)
  const moved = canonicalPath(at < 0 ? to : to.slice(0, at))
  return moved === null ? to : moved + (at < 0 ? '' : to.slice(at))
}

/** Moves the URL off an old record page's path in place: it replaces the entry, so Back never returns to it. */
function canonicalize() {
  const to = canonical(urlPath())
  if (to !== urlPath()) window.history.replaceState(window.history.state, '', base + to + window.location.search + window.location.hash)
}
canonicalize()

// The router keeps two locations. `pending` is what the URL already says; `committed`
// is what the page renders. A new pathname holds the old page up to `HOLD_MS` while the target
// route's gate loads; a query-only change commits at once.
let committed = { path: urlPath(), search: window.location.search }
let navigationCounter = 0
let committedNavigation = 0

/**
 * The route preload: given the target and its navigation id, starts the requests its first frame
 * needs and returns the gate (a promise), or `null` when nothing needs waiting for.
 */
export type Preload = (path: string, query: string, navigationId: number) => Promise<unknown> | null
let preloader: Preload | null = null

/** `main.tsx` registers the route preloads once it has the manifest. */
export function setPreloader(preload: Preload | null) {
  preloader = preload
}

/** The preloads a hover may start (GET-only routes: lists, records and pages). */
let intentPreloader: Preload | null = null

/** `main.tsx` registers the hover-intent preloads once it has the manifest. */
export function setIntentPreloader(preload: Preload | null) {
  intentPreloader = preload
}

/** How long a pointer or focus rests on a link before its route preloads. */
export const INTENT_MS = 65

/**
 * Starts `to`'s route reads speculatively (its preloader with `speculative: true`): not
 * a navigation, no progress bar, and nothing shared changes until a navigation or mount adopts
 * them. Nothing under `saveData`, or for the location already shown.
 */
export function preloadIntent(to: string) {
  if ((navigator as Navigator & { connection?: { saveData?: boolean } }).connection?.saveData) return
  const at = to.indexOf('?')
  const path = at < 0 ? to : to.slice(0, at)
  const search = at < 0 ? '' : to.slice(at)
  if (path === committed.path && search === committed.search) return
  const preload = intentPreloader
  if (preload) speculatively(() => preload(path, search, 0))
}

const finePointer = () => {
  try {
    return window.matchMedia?.('(pointer: fine)').matches ?? false
  } catch {
    return false
  }
}

/**
 * Starts the first screen's reads before its first render, under a navigation of their own that is
 * already committed (the URL is what the page renders): the page that mounts adopts each read
 * instead of asking again. Nothing waits for them.
 */
export function preloadFirstScreen(preload: Preload) {
  const id = ++navigationCounter
  committedNavigation = id
  try {
    void preload(committed.path, committed.search, id)?.catch(() => undefined)
  } catch {
    // A preload is a head start only: the page reads what it needs when it mounts.
  }
}

/** The navigation that committed the page on screen (its preloaded entries satisfy the mount). */
export function committedNavigationId(): number {
  return committedNavigation
}
setNavigationProvider(committedNavigationId)

const mark = (name: string) => {
  try {
    performance.mark(name)
  } catch {
    // User Timing is a measurement aid only.
  }
}

function commit(id: number) {
  if (id !== navigationCounter) return
  committed = { path: urlPath(), search: window.location.search }
  committedNavigation = id
  mark(`backroom:commit:${id}`)
  window.dispatchEvent(new Event(CHANGED))
}

/** Every accepted navigation: the URL has already changed. */
function arrive() {
  const id = ++navigationCounter
  window.dispatchEvent(new Event(PENDING))
  abortPolls()
  const target = urlPath()
  if (target === committed.path) return commit(id)
  mark(`backroom:gate:${id}:start`)
  let gate: Promise<unknown> | null = null
  try {
    gate = preloader?.(target, window.location.search, id) ?? null
  } catch {
    gate = null
  }
  if (!gate) {
    mark(`backroom:gate:${id}:end`)
    return commit(id)
  }
  trackProgress(gate.then(() => undefined))
  // The hold commits once: when the gate settles or after HOLD_MS, whichever is first.
  let committedOnce = false
  const once = () => {
    if (committedOnce) return
    committedOnce = true
    commit(id)
  }
  const timer = setTimeout(once, HOLD_MS)
  const settled = () => {
    mark(`backroom:gate:${id}:end`)
    clearTimeout(timer)
    once()
  }
  gate.then(settled, settled)
}

/** Asks before leaving; `proceed` completes the move it held back. */
type Blocker = (proceed: () => void) => void

let blocker: Blocker | null = null
const KEY = 'backroomIndex'
/** The panel an entry belongs to; another panel's entries count as none of this one's. */
const PANEL = 'backroomPanel'
const indexOf = (state: unknown) => {
  if (!state || typeof state !== 'object') return 0
  const entry = state as Record<string, unknown>
  if ((entry[PANEL] ?? 'main') !== panelId()) return 0
  return typeof entry[KEY] === 'number' ? (entry[KEY] as number) : 0
}
let index = indexOf(window.history.state)
let undoing = false
window.history.replaceState({ ...(window.history.state ?? {}), [KEY]: index, [PANEL]: panelId() }, '')

/** Whether Back stays inside the app (this tab has an earlier app entry). */
export function canGoBack(): boolean {
  return index > 0
}

window.addEventListener('popstate', (event) => {
  canonicalize()
  const target = indexOf(event.state)
  const delta = target - index
  if (undoing) {
    undoing = false
    return
  }
  if (!blocker || delta === 0) {
    index = target
    return arrive()
  }
  const ask = blocker
  let held = false
  let proceeded = false
  ask(() => {
    blocker = null
    proceeded = true
    if (held) {
      window.history.go(delta)
    } else {
      index = target
      arrive()
    }
  })
  if (proceeded) return
  held = true
  undoing = true
  window.history.go(-delta)
})

/** Goes to `path` (which may carry a query string); `replace` rewrites the current history entry. */
export function navigate(to: string, { replace = false }: { replace?: boolean } = {}) {
  const path = canonical(to)
  const go = () => {
    if (replace) window.history.replaceState({ [KEY]: index, [PANEL]: panelId() }, '', base + path)
    else window.history.pushState({ [KEY]: ++index, [PANEL]: panelId() }, '', base + path)
    arrive()
  }
  if (!blocker) return go()
  const ask = blocker
  ask(() => {
    blocker = null
    go()
  })
}

/**
 * While `when` holds, leaving the page through the app (links, `navigate`, Back/Forward) calls
 * `ask` with a function that completes the move, and closing or reloading the tab asks the browser.
 */
export function useBlocker(when: boolean, ask: Blocker) {
  const latest = useRef(ask)
  latest.current = ask
  useEffect(() => {
    if (!when) return
    const own: Blocker = (proceed) => latest.current(proceed)
    blocker = own
    const onUnload = (event: BeforeUnloadEvent) => {
      event.preventDefault()
      event.returnValue = ''
    }
    window.addEventListener('beforeunload', onUnload)
    return () => {
      if (blocker === own) blocker = null
      window.removeEventListener('beforeunload', onUnload)
    }
  }, [when])
}

function useLocationPart<T>(event: string, read: () => T): T {
  const [value, setValue] = useState(read)
  useEffect(() => {
    const update = () => setValue(read())
    update()
    window.addEventListener(event, update)
    return () => window.removeEventListener(event, update)
  }, [event, read])
  return value
}

const committedPath = () => committed.path
const committedSearch = () => committed.search

/** The committed path: what the page renders. */
export function useLocation(): string {
  return useLocationPart(CHANGED, committedPath)
}

/** The committed query string, such as `?q=rust&page=2` (empty when there is none). */
export function useQuery(): string {
  return useLocationPart(CHANGED, committedSearch)
}

/** The pending path: what the URL already says (the sidebar's active link and breadcrumbs). */
export function usePendingLocation(): string {
  return useLocationPart(PENDING, urlPath)
}

const urlSearch = () => window.location.search

/** The pending query string: what the URL already says (which nav link of a path is active). */
export function usePendingQuery(): string {
  return useLocationPart(PENDING, urlSearch)
}

/** Matches `pattern` (`/resources/:slug/:id`) against `path`, returning its parameters. */
export function match(pattern: string, path: string): Record<string, string> | null {
  const parts = pattern.split('/').filter(Boolean)
  const segments = path.split('/').filter(Boolean)
  if (parts.length !== segments.length) return null
  const params: Record<string, string> = {}
  for (const [index, part] of parts.entries()) {
    if (part.startsWith(':')) {
      // A malformed escape (a stray `%`) matches nothing: the page is "not found", not a crash.
      try {
        params[part.slice(1)] = decodeURIComponent(segments[index])
      } catch {
        return null
      }
    } else if (part !== segments[index]) return null
  }
  return params
}

/**
 * An in-app link: plain clicks navigate without a page load; modified clicks open normally.
 * Resting on it (a fine pointer's `pointerenter`, or focus) for `INTENT_MS` preloads its
 * route; leaving, blurring or clicking first cancels that.
 */
export function Link({ to, onClick, onPointerEnter, onPointerLeave, onFocus, onBlur, ...props }: Omit<ComponentProps<'a'>, 'href'> & { to: string }) {
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  const cancel = () => {
    if (timer.current !== undefined) clearTimeout(timer.current)
    timer.current = undefined
  }
  const arm = () => {
    cancel()
    timer.current = setTimeout(() => {
      timer.current = undefined
      preloadIntent(to)
    }, INTENT_MS)
  }
  useEffect(() => cancel, [])
  return (
    <a
      {...props}
      href={base + to}
      onPointerEnter={(event) => {
        onPointerEnter?.(event)
        if (finePointer()) arm()
      }}
      onPointerLeave={(event) => {
        onPointerLeave?.(event)
        cancel()
      }}
      onFocus={(event) => {
        onFocus?.(event)
        arm()
      }}
      onBlur={(event) => {
        onBlur?.(event)
        cancel()
      }}
      onClick={(event) => {
        cancel()
        // A link in an inert region (rows standing in while the next ones load) never opens: a
        // browser keeps the user's clicks from it, and this keeps out a script's `click()` or a
        // browser without `inert`.
        if (event.currentTarget.closest('[inert]')) {
          event.preventDefault()
          return
        }
        onClick?.(event)
        if (event.defaultPrevented || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || event.button !== 0) return
        event.preventDefault()
        navigate(to)
      }}
    />
  )
}
