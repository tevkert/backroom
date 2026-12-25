import { useEffect, useRef, useSyncExternalStore } from 'react'
import { bootstrap } from '../api/client'
import { pageNonce } from '../lib/brand'

/**
 * The panel's declared tags (`bootstrap.extensions`), whether each is defined, and whether
 * one broke. A tag the bootstrap doesn't declare is never live for backroom: its seam keeps the
 * built-in UI.
 */
const declared = new Map<string, { stylesheets: readonly string[]; styles: Styles }>()

/** Every mounted seam's listener: each change re-reads its own snapshot (`useSyncExternalStore` skips the unchanged). */
const listeners = new Set<() => void>()
let version = 0

/** Each lazy tag's entry module URL (`bootstrap.extensions[].lazy`): the only URLs the loader inserts. */
const lazyUrl = new Map<string, string>()
/** Each lazy module's load, once per URL per document. */
const loads = new Map<string, Promise<void>>()
/** The stylesheets an extension without an eager entry starts on its first request, by tag. */
const deferred = new Map<string, () => void>()

/**
 * An extension's stylesheets, fetched once at boot (in parallel with its modules) and built as
 * constructable sheets an element adopts into its shadow root (`host.adoptedStyleSheets`): its
 * first paint is styled, with no `<link>` of its own to wait for, even with the HTTP cache off.
 * `settled` once every fetch has ended or the wait ran out; `sheets` holds all of them or none, so
 * an element never adopts a partial set and skips its links for the rest.
 */
interface Styles {
  settled: boolean
  sheets: readonly CSSStyleSheet[]
}

const NO_SHEETS: readonly CSSStyleSheet[] = Object.freeze([])

/** How long a tag's seam waits for its stylesheets before it shows the element anyway. */
const styleWait = (): number => (__BACKROOM_TEST__ ? ((window as unknown as { __backroomStylesheetWaitMs?: number }).__backroomStylesheetWaitMs ?? 4000) : 4000)

/**
 * Whether stylesheets are preloaded: a browser with constructable, adoptable sheets. The jsdom tests
 * opt in (`__backroomPreloadStylesheets`), so the others never see a stylesheet request.
 */
function preloading(): boolean {
  if (__BACKROOM_TEST__) return Boolean((window as unknown as { __backroomPreloadStylesheets?: boolean }).__backroomPreloadStylesheets)
  const Sheet = window.CSSStyleSheet
  return typeof Sheet === 'function' && 'replace' in Sheet.prototype && typeof window.ShadowRoot === 'function' && 'adoptedStyleSheets' in window.ShadowRoot.prototype
}

/**
 * Stylesheet `href` as a constructable sheet, or `null` when it can't stand in for a `<link>`: a
 * failed or non-CSS reply, or a sheet with `@import` (which `replace` drops). The element links
 * those itself.
 */
async function prepare(href: string): Promise<CSSStyleSheet | null> {
  try {
    const url = new URL(href, window.document.baseURI).href
    const response = await window.fetch(url, { credentials: 'same-origin' })
    if (!response.ok || !/^text\/css\b/i.test(response.headers.get('content-type') ?? '')) return null
    const text = await response.text()
    if (/@import/i.test(text)) return null
    // Its `url(...)`s resolve against the stylesheet, as a linked one's do.
    const sheet = new window.CSSStyleSheet({ baseURL: url })
    await sheet.replace(text)
    return sheet
  } catch {
    return null
  }
}

/**
 * Starts preparing `stylesheets` into `styles` (once per extension: at boot, or at its first request
 * when it has no eager entry); settles within `styleWait()`.
 */
function preload(stylesheets: readonly string[], into?: Styles): Styles {
  const styles = into ?? { settled: false, sheets: NO_SHEETS }
  if (!stylesheets.length || !preloading()) {
    styles.settled = true
    // At boot nothing renders yet; a deferred start tells the seams that wait on it.
    if (into) changed()
    return styles
  }
  const settle = () => {
    if (styles.settled) return
    styles.settled = true
    changed()
  }
  const timer = setTimeout(settle, styleWait())
  void Promise.all(stylesheets.map(prepare)).then((sheets) => {
    clearTimeout(timer)
    // A sheet that arrives after the wait still serves the mounts that come later.
    if (sheets.every(Boolean)) styles.sheets = Object.freeze(sheets as CSSStyleSheet[])
    settle()
  })
  return styles
}

for (const extension of bootstrap.extensions ?? []) {
  const stylesheets = Object.freeze([...(extension.stylesheets ?? [])])
  // An extension without an eager entry downloads nothing until a form needs one of its elements.
  const styles: Styles = extension.lazy_only ? { settled: false, sheets: NO_SHEETS } : preload(stylesheets)
  if (extension.lazy_only) {
    let started = false
    const start = () => {
      if (started) return
      started = true
      preload(stylesheets, styles)
    }
    for (const tag of extension.elements ?? []) deferred.set(tag, start)
  }
  for (const tag of extension.elements ?? []) declared.set(tag, { stylesheets, styles })
  for (const lazy of extension.lazy ?? []) for (const tag of lazy.elements) lazyUrl.set(tag, lazy.url)
}

/** The extension that declares `tag`, and its stylesheets. */
export const declaration = (tag: string) => declared.get(tag)

/** `tag`'s extension's prepared stylesheets, all of them, or none (`host.adoptedStyleSheets`). */
export const adoptedSheets = (tag: string): readonly CSSStyleSheet[] => declared.get(tag)?.styles.sheets ?? NO_SHEETS

const defined = new Set<string>()
const broken = new Set<string>()
const watched = new Set<string>()
/** Each tag's mounted seams, its armed warning, and whether it warned. */
const seams = new Map<string, number>()
const timers = new Map<string, ReturnType<typeof setTimeout>>()
const warned = new Set<string>()

/** How long a seam waits before its undefined tag is reported. */
const warnAfter = (): number => (__BACKROOM_TEST__ ? ((window as unknown as { __backroomUndefinedWarnMs?: number }).__backroomUndefinedWarnMs ?? 10_000) : 10_000)

function changed() {
  version++
  for (const listener of [...listeners]) listener()
}

/** Watches `tag`'s definition, once per tag, from the first seam that renders it. */
function watch(tag: string) {
  if (watched.has(tag) || !declared.has(tag)) return
  watched.add(tag)
  const registry = window.customElements
  if (!registry) return
  if (registry.get(tag)) {
    defined.add(tag)
    return
  }
  void registry.whenDefined(tag).then(() => {
    defined.add(tag)
    changed()
  })
}

/**
 * A mounted seam of `tag` (a widget, a page, a form field, an action input).
 * The first one arms the warning, until the tag has warned; the last one to leave disarms it. It
 * warns once if the tag is still undefined, and not broken, after the wait.
 */
function hold(tag: string): () => void {
  const count = (seams.get(tag) ?? 0) + 1
  seams.set(tag, count)
  if (count === 1 && !warned.has(tag)) {
    timers.set(
      tag,
      setTimeout(() => {
        if (defined.has(tag) || broken.has(tag) || !declared.has(tag)) return
        warned.add(tag)
        console.warn(`backroom: element \`${tag}\` isn't defined; showing the built-in UI`)
      }, warnAfter()),
    )
  }
  return () => {
    const left = seams.get(tag)! - 1
    seams.set(tag, left)
    if (!left) clearTimeout(timers.get(tag))
  }
}

/** Holds a seam of each of `tags` while mounted (`hold`). */
export function useWatched(tags: readonly string[]) {
  const key = tags.join(' ')
  const held = useRef<() => void>(undefined)
  // Re-check nit 2: the new tags are held before the old ones are released, so a tag in both
  // keeps its count (and its wait) across a change.
  useEffect(() => {
    const releases = key.split(' ').filter(Boolean).map(hold)
    held.current?.()
    held.current = () => releases.forEach((release) => release())
  }, [key])
  useEffect(
    () => () => {
      held.current?.()
      held.current = undefined
    },
    [],
  )
}

/**
 * Whether `tag` is declared, defined and not broken, and its stylesheets have settled: its seam
 * shows the element, styled from its first paint.
 */
export function isLive(tag: string): boolean {
  const entry = declared.get(tag)
  if (!entry || broken.has(tag)) return false
  watch(tag)
  return defined.has(tag) && entry.styles.settled
}

/** Whether `tag` broke for this document (a failed mount or module): its seams show their fallback. */
export const isBroken = (tag: string): boolean => broken.has(tag)

/**
 * Marks `tag` broken for this document: every mount of it, now and later, shows its fallback. The
 * first error is logged once.
 */
export function markBroken(tag: string, error: unknown) {
  if (broken.has(tag)) return
  broken.add(tag)
  console.error(`backroom: element \`${tag}\` failed; showing the built-in UI`, error)
  changed()
}

/** Inserts `url`'s module script once per document, under the page's nonce. */
function load(url: string): Promise<void> {
  let loading = loads.get(url)
  if (!loading) {
    loading = new Promise<void>((resolve, reject) => {
      const script = document.createElement('script')
      script.type = 'module'
      const nonce = pageNonce()
      if (nonce) script.nonce = nonce
      script.src = url
      script.addEventListener('load', () => resolve(), { once: true })
      script.addEventListener('error', () => reject(new Error(`the module ${url} didn't load`)), { once: true })
      document.head.append(script)
    })
    loads.set(url, loading)
  }
  return loading
}

/**
 * Loads the lazy entry modules that define `tags`, each once per document, and starts a lazy-only
 * extension's stylesheets. A module that fails to load breaks its tags, so their seams fall back.
 * An eager or undeclared tag is left alone.
 */
export function requestTags(tags: Iterable<string>) {
  for (const tag of tags) {
    deferred.get(tag)?.()
    const url = lazyUrl.get(tag)
    if (!url || loads.has(url)) continue
    load(url).catch((error) => {
      for (const [other, from] of lazyUrl) if (from === url) markBroken(other, error)
    })
  }
}

/** How many registry subscriptions are live, for the tests' allocation counts. */
export const subscriptions = (): number => listeners.size

/** One stable subscription for every seam. */
export function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

const unsubscribed = () => () => {}

/**
 * Whether `tag` broke (`isBroken`), re-rendering when it does; `false` for no tag, with no
 * subscription, so a page without a screen costs the registry nothing.
 */
export function useBroken(tag: string | null | undefined): boolean {
  return useSyncExternalStore(tag ? subscribe : unsubscribed, () => Boolean(tag && broken.has(tag)))
}

/** Whether `tag` is live (`isLive`), re-rendering when it is defined or breaks. */
export function useDefined(tag: string): boolean {
  useWatched([tag])
  return useSyncExternalStore(subscribe, () => isLive(tag))
}

/**
 * A counter that moves whenever a declared tag is defined or breaks, for a
 * component that reads `isLive` for many tags (`SchemaForm`).
 */
export function useDefinedVersion(): number {
  return useSyncExternalStore(subscribe, () => version)
}
