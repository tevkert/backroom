import { type ComponentType, type ReactNode, useEffect, useState } from 'react'
import { panelKey, reloadPage } from '../api/client'

/**
 * Parts of the bundle that load only when a screen needs them (the charts, Explore, Approvals,
 * Audit): files named by a hash of their content, which `app.js` imports on demand.
 *
 * A deploy replaces them. A page opened before the deploy then asks for a chunk the server no
 * longer has, and the import fails: the page reloads, once, to pick up the new `app.js`. A second
 * failure within a minute (or a tab without storage to remember the first) is shown as an error
 * instead, so a broken deploy never loops.
 */

const RELOADED = panelKey('chunk-reload')
const RELOAD_WINDOW_MS = 60_000
/** This page is already reloading for a newer build: every other part that fails waits for it too. */
let reloading = false

/** Reloads the page for a newer build unless it did within the last minute: whether it is reloading. */
function reloadOnce(): boolean {
  // Several parts failing together (a deploy removed them all) share the one reload, and none of
  // them flashes an error while the page goes away.
  if (reloading) return true
  try {
    const last = Number(sessionStorage.getItem(RELOADED) ?? 0)
    if (Number.isFinite(last) && Date.now() - last < RELOAD_WINDOW_MS) return false
    sessionStorage.setItem(RELOADED, String(Date.now()))
  } catch {
    return false
  }
  reloading = true
  reloadPage()
  return true
}

// Vite reports a chunk it couldn't preload this way; the same reload answers it.
if (typeof window !== 'undefined') {
  window.addEventListener('vite:preloadError', (event) => {
    if (reloadOnce()) event.preventDefault()
  })
}

/** Every split part, so the test build can load them all before its first render. */
const parts: (() => Promise<unknown>)[] = []

/** Loads every split part (the test build, before its first render). */
export function loadAllParts(): Promise<unknown> {
  return Promise.all(parts.map((load) => load()))
}

/**
 * `load` once: the same promise for every caller while it runs or after it resolved. A failed
 * import reloads the page once for the newer build (the promise then never settles: the page is
 * going away), else it rejects and the next call tries again.
 */
export function part<T>(load: () => Promise<T>): () => Promise<T> {
  let held: Promise<T> | null = null
  const run = () =>
    (held ??= load().catch((error: unknown) => {
      held = null
      if (reloadOnce()) return new Promise<T>(() => undefined)
      throw error
    }))
  parts.push(run)
  return run
}

/** A component from a split part, and how to load it ahead of its first render. */
export interface Split<P> {
  Component: ComponentType<P>
  /** Starts loading the part (or shares the load); resolves with the component. */
  preload: () => Promise<ComponentType<P>>
  /** Whether the part has loaded. */
  loaded: () => boolean
  /** Starts loading the part ahead of a screen that will show it; a failure is left to that screen. */
  warm: () => void
}

/** Where one instance's part stands. The component sits inside an object: a bare function handed to
 * `setState` would be called as an updater instead of stored. */
type Loading<P> = { kind: 'pending' } | { kind: 'ready'; component: ComponentType<P> } | { kind: 'error'; error: unknown }

/**
 * A component from a split part. Once the part has loaded, every new instance renders it at once;
 * one mounted before shows `fallback` (sized like the real thing) and swaps to the part the moment
 * it arrives. A failed load is thrown from render, so the nearest error boundary shows it; the
 * part forgets a failed load, so the screen mounted again tries anew.
 *
 * No `Suspense` here: a route gate already holds the old screen while its code loads, and inside a
 * screen React keeps a suspended fallback up for a few hundred milliseconds even when the part
 * arrives just after mounting, which would leave empty chart boxes beside data already drawn.
 */
export function splitComponent<P extends object>(load: () => Promise<ComponentType<P>>, fallback: (props: P) => ReactNode): Split<P> {
  let loaded: ComponentType<P> | null = null
  const preload = part(() =>
    load().then((component) => {
      loaded = component
      return component
    }),
  )
  function Split(props: P) {
    const [state, setState] = useState<Loading<P>>(() => (loaded ? { kind: 'ready', component: loaded } : { kind: 'pending' }))
    // A render after another instance loaded the part draws it without waiting for this one's effect.
    const ready = state.kind === 'ready' ? state.component : loaded
    useEffect(() => {
      if (state.kind !== 'pending') return
      // Set after unmount (or Strict Mode's trial unmount), so a late answer touches nothing.
      let alive = true
      preload().then(
        (component) => {
          if (alive) setState({ kind: 'ready', component })
        },
        (error: unknown) => {
          if (alive) setState({ kind: 'error', error })
        },
      )
      return () => {
        alive = false
      }
    }, [state.kind])
    if (ready) {
      const Ready = ready
      return <Ready {...props} />
    }
    if (state.kind === 'error') throw state.error
    return fallback(props)
  }
  const warm = () => void preload().catch(() => undefined)
  return { Component: Split, preload, loaded: () => loaded !== null, warm }
}

/**
 * A route gate that also waits for its screen's part: the old page stays while both load, so the
 * new one never shows a placeholder for code. `null` when neither needs waiting for.
 */
export function gateWith<P>(gate: Promise<unknown> | null, screen: Split<P>): Promise<unknown> | null {
  const loading = screen.loaded() ? null : screen.preload()
  if (!gate) return loading
  return loading ? Promise.all([gate, loading]) : gate
}
