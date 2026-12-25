import { useEffect, useState, useSyncExternalStore } from 'react'

// Every loading-related timing constant lives here. Timers count from the start of
// their request, not from the render.

/** Keep the old page up to 50 ms while the next route's gate loads. */
export const HOLD_MS = 50
/** Placeholders (and stale dimming) start 50 ms after the request… */
export const PLACEHOLDER_MS = 50
/**
 * …once the main thread is idle, and 100 ms after it at the latest: a reply that came back in time
 * may be queued behind a busy render, and it must not flash a placeholder.
 */
export const PLACEHOLDER_LATEST_MS = 100
/** …and fade in over 200 ms, ease-in (about 10 % opacity 60 ms after they start). */
export const FADE_MS = 200
/** The top progress bar's delay (Inertia's default). */
export const PROGRESS_MS = 250
/** And its minimum time on screen (spin-delay's), so it never blinks. */
export const PROGRESS_MIN_MS = 200
/**
 * A list's own hairline, for a change made inside its card (a page, sort, filter or view): it sits
 * where the user is looking, so it can answer sooner than the page-wide bar. It holds
 * `PROGRESS_MIN_MS` once shown, like the bar.
 */
export const LIST_PROGRESS_MS = 100

/**
 * An action's result is told together with the rows it changed. When reading them takes longer than
 * this, it is told anyway.
 */
export const REFRESH_WAIT_MS = 3000
/** `done`, or `REFRESH_WAIT_MS` from now if that comes first. */
export const orSoon = (done: Promise<void>) => Promise.race([done, new Promise<void>((resolve) => setTimeout(resolve, REFRESH_WAIT_MS))])

export const now = () => (typeof performance !== 'undefined' ? performance.now() : Date.now())

type IdleWindow = { requestIdleCallback?: (run: () => void, options?: { timeout: number }) => number; cancelIdleCallback?: (handle: number) => void }

/** Runs `run` once the main thread is idle, or at `latest` (a `now()` time) at the latest; returns its cancel. */
function whenIdle(run: () => void, latest: number): () => void {
  const left = latest - now()
  if (left <= 0) {
    run()
    return () => undefined
  }
  const host = (typeof window !== 'undefined' ? window : {}) as IdleWindow
  if (host.requestIdleCallback && host.cancelIdleCallback) {
    const handle = host.requestIdleCallback(run, { timeout: left })
    return () => host.cancelIdleCallback!(handle)
  }
  const timer = setTimeout(run, 0)
  return () => clearTimeout(timer)
}

/**
 * `'idle'` when nothing is pending; `'waiting'` for the first `PLACEHOLDER_MS` after `since` (the
 * request's start); `'shown'` after that. Drives `[data-pending]`.
 *
 * Only the timer turns it on, never a re-render that happens to come late. When the deadline
 * (`since + PLACEHOLDER_MS`) passes, the flag still waits for the main thread to go idle: a page
 * rendering many cards may have a reply that came back in time queued behind that work, and it
 * must never flash a placeholder or the stale look. By `since + PLACEHOLDER_LATEST_MS` it shows
 * whatever the thread is doing.
 */
export function usePendingFlag(pending: boolean, since?: number): 'idle' | 'waiting' | 'shown' {
  const [shownFor, setShownFor] = useState<number | null>(null)
  const shown = pending && since !== undefined && shownFor === since
  useEffect(() => {
    if (!pending || shown || since === undefined) return
    let cancelIdle: (() => void) | undefined
    const timer = setTimeout(() => {
      cancelIdle = whenIdle(() => setShownFor(since), since + PLACEHOLDER_LATEST_MS)
    }, Math.max(0, since + PLACEHOLDER_MS - now()) + 1)
    return () => {
      clearTimeout(timer)
      cancelIdle?.()
    }
  }, [pending, shown, since])
  if (!pending) return 'idle'
  return shown ? 'shown' : 'waiting'
}

// The one global progress bar: navigations and user-triggered reloads register here; polls and
// background revalidation never do.

let active = 0
let startedAt = 0
let visibleSince: number | null = null
let showTimer: ReturnType<typeof setTimeout> | undefined
let hideTimer: ReturnType<typeof setTimeout> | undefined
const listeners = new Set<() => void>()
const emit = () => listeners.forEach((listener) => listener())

function show() {
  showTimer = undefined
  if (active > 0 && visibleSince === null) {
    visibleSince = now()
    emit()
  }
}

function settle() {
  if (active > 0) return
  clearTimeout(showTimer)
  showTimer = undefined
  if (visibleSince === null) return
  const left = PROGRESS_MIN_MS - (now() - visibleSince)
  const hide = () => {
    hideTimer = undefined
    if (active > 0) return
    visibleSince = null
    emit()
  }
  clearTimeout(hideTimer)
  if (left > 0) hideTimer = setTimeout(hide, left)
  else hide()
}

/** Tracks a user-visible load from `since` (its request's start); returns the function that ends it. */
export function startProgress(since: number = now()): () => void {
  if (active === 0 && visibleSince === null) {
    startedAt = since
    clearTimeout(showTimer)
    showTimer = setTimeout(show, Math.max(0, PROGRESS_MS - (now() - startedAt)))
  }
  active++
  clearTimeout(hideTimer)
  let done = false
  return () => {
    if (done) return
    done = true
    active--
    settle()
  }
}

/** Tracks `promise` on the progress bar. */
export function trackProgress<T>(promise: Promise<T>, since?: number): Promise<T> {
  const end = startProgress(since)
  promise.then(end, end)
  return promise
}

/** Whether the progress bar is on screen. */
export function useProgressVisible(): boolean {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    () => visibleSince !== null,
  )
}
