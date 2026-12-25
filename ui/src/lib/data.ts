import { useCallback, useEffect, useRef, useSyncExternalStore } from 'react'
import { adoptDenial, ApiError, request } from '../api/client'
import type { Key } from './keys'
import { clearContinuations, offsetOf, refused } from './cursors'
import { now, startProgress, usePendingFlag } from './pending'
import { t } from '../i18n'

// The SPA's one data cache: keyed entries in a bounded LRU, in-flight sharing by
// (key, generation, epoch), revalidation on every mount, generations for sign-outs and denials,
// epochs for writes, and revocation by identity. It never outlives the tab.

const SEP = '\u001f'
const MAX_ENTRIES = 200

export const serialize = (key: Key) => key.join(SEP)
const parse = (text: string): string[] => text.split(SEP)

interface Entry {
  data: unknown
  computedAt: string | null
  fetchedAt: number
  url: string
  epoch: number
  identities: string[]
  navigationId: number | null
  /** When it was stored, in store order: a form starts only from an entry stored after it mounted. */
  stamp: number
  /** When the request it came from began, on the same counter as `stamp`. */
  begun: number
  /** A metric strip's: where a card's own poll replaced a metric's item, when that request began and when it was stored. */
  itemSource?: Record<string, Source>
  /** Stored by `setData` (a write's reply): a read that began before it never replaces it. */
  written?: boolean
}

interface Flight {
  promise: Promise<void>
  generation: number
  epoch: number
  started: number
  navigationId: number | null
  poll: boolean
  progress: boolean
  url: string
  /** Aborts a poll's fetch (navigation aborts in-flight polls). */
  controller?: AbortController
}

const cache = new Map<string, Entry>()
const errors = new Map<string, Error>()
/** Key → the store stamp its error was set at (a form shows only its own mount's failure). */
const errorStamps = new Map<string, number>()
/** The navigation whose preload failed with a key's error: the page it commits shows the error, not another request. */
const errorNavigations = new Map<string, number>()
const inflight = new Map<string, Flight>()
const epochs = new Map<string, number>()
const listeners = new Map<string, Set<() => void>>()
/**
 * Mounted keys: `active` counts the consumers that fetch (a strip card's own key is only read,
 * `passive`, until its range changes), `abortable` whether a refetch may be cancelled on leave.
 */
const mounted = new Map<string, { url: string; count: number; active: number; abortable: boolean }>()

/** Drops `k`'s request in flight, cancelling its fetch when it can be (a newer request replaces it). */
function dropFlight(k: string) {
  inflight.get(k)?.controller?.abort()
  inflight.delete(k)
  wake()
}

/** Refetches the mounted keys that fetch (never one that is only read passively). */
function refetchMounted(filter: (k: string) => boolean, { progress = false, recovery = false }: { progress?: boolean; recovery?: boolean } = {}): Promise<void>[] {
  const refetches: Promise<void>[] = []
  for (const [k, consumer] of mounted) {
    if (consumer.active > 0 && filter(k)) refetches.push(load(parse(k), consumer.url, { progress, recovery, abortable: consumer.abortable }))
  }
  return refetches
}
const rowCounts = new Map<string, number>()
/** Key → the navigation whose preload already satisfied a mount of it. */
const consumed = new Map<string, number>()
/** Identity → the revocation sequence number it was last revoked at. */
const revocations = new Map<string, number>()
/**
 * Identity → the sequence number of its last revocation, kept even after the identity is visible
 * again: a reply that started before it is still dropped. `revocations` holds what
 * is revoked now.
 */
const lastRevoked = new Map<string, number>()
/**
 * A stored reply → the revocation sequence number when its request began. A list names its rows
 * without holding their identities, so a list reply never makes a row visible again for everyone;
 * this says, row by row, whether the reply began after the row's record was revoked.
 */
const readSeqs = new WeakMap<object, number>()
const revokedListeners = new Set<() => void>()
let revocationSeq = 0
let generation = 0
/** Store order (`Entry.stamp`). */
let stamps = 0
/** The store stamp when the current generation began: everything stored or failed in it is later. */
let generationStamp = 0
/** How many identity changes there were: they bump the generation without stopping polls. */
let identityResets = 0
const generationListeners = new Set<() => void>()
let manifestReloader: (() => void) | null = null
/** A revocation came before the app registered its reloader (the first screen's preload): it revalidates on registration. */
let revalidationPending = false
let navigationProvider: () => number = () => 0

/** The router tells the cache which navigation committed the current page. */
export function setNavigationProvider(provider: () => number) {
  navigationProvider = provider
}

/** The app revalidates the manifest through its ETag after a revocation. */
export function setManifestReloader(reload: (() => void) | null) {
  manifestReloader = reload
  if (reload && revalidationPending) {
    revalidationPending = false
    reload()
  }
}

/** What waits for reads to settle (`refreshed`): told whenever any key's state or readers change. */
const watchers = new Set<() => void>()
const wake = () => watchers.forEach((watcher) => watcher())

function notify(k: string) {
  listeners.get(k)?.forEach((listener) => listener())
  wake()
}

function notifyAll() {
  for (const set of listeners.values()) set.forEach((listener) => listener())
  generationListeners.forEach((listener) => listener())
  wake()
}

const epochOf = (k: string) => epochs.get(k) ?? 0

/** The identities a key always holds: items, per-card metrics, records, and runs. */
export function keyIdentities(key: readonly string[]): string[] {
  switch (key[0]) {
    case 'item':
      return [key[2].startsWith('metric:') ? key[2] : `item:${key[2]}`]
    case 'metric':
      return [`metric:${key[1]}:${key[2]}`]
    case 'record':
      return [`record:${key[1]}:${key[2]}`]
    case 'run':
      return [`run:${key[2]}`]
    // A record widget, whatever its range; each part encoded, so `a:b` / `c` and `a` / `b:c` differ.
    case 'rwidget':
      return [`rwidget:${key.slice(1, 4).map(encodeURIComponent).join(':')}`]
    // A list widget, whatever its range and list query.
    case 'lwidget':
      return [`lwidget:${key.slice(1, 3).map(encodeURIComponent).join(':')}`]
    // A page's record section.
    case 'section':
      return [`section:${encodeURIComponent(key[2])}:${encodeURIComponent(key[3])}`]
    default:
      return []
  }
}

const rowsOf = (body: unknown): unknown[] | null => {
  const rows = (body as { data?: unknown } | null)?.data
  return Array.isArray(rows) ? rows : null
}

/** The identity one row of an aggregate reply holds: a strip's metric, a runs list's run, an approval's `run` sidecar. */
function rowIdentity(key: readonly string[], row: unknown): string | null {
  if (key[0] === 'metrics') return `metric:${key[1]}:${(row as { metric?: string })?.metric ?? ''}`
  if (key[0] === 'runs') return `run:${(row as { id?: string })?.id ?? ''}`
  const run = (row as { run?: { id?: string } | null })?.run
  return run?.id ? `run:${run.id}` : null
}

// ── The parent identity is a dependency of a relation view, not a held identity.

/**
 * The identities a key depends on without holding them: a relation view's parent record
 * (`['relation', S, id, view, query]` → `record:S:id`). A reply of the key is dropped while one is
 * revoked, and never restores it: only a record reply does.
 */
export function keyDependencies(key: readonly string[]): string[] {
  // A record widget depends on its record as a relation view does.
  return key[0] === 'relation' || key[0] === 'rwidget' ? [`record:${key[1]}:${key[2]}`] : []
}

/** Whether a reply of `key` from a request started at `startSeq` is dropped: a dependency revoked now, or since it started. */
function dependencyRevoked(key: readonly string[], startSeq: number): boolean {
  return keyDependencies(key).some((identity) => revocations.has(identity) || (lastRevoked.get(identity) ?? -1) > startSeq)
}

/** Drops every stored entry and request in flight of the views that depend on `identity` (a revoked parent). */
function dropDependents(identity: string) {
  for (const k of [...cache.keys()]) {
    if (!keyDependencies(parse(k)).includes(identity)) continue
    cache.delete(k)
    notify(k)
  }
  for (const k of [...inflight.keys()]) if (keyDependencies(parse(k)).includes(identity)) dropFlight(k)
}

/** Replies that lose a revoked identity's rows instead of being dropped whole: metric strips, runs lists, approvals. */
const stripOnRevoke = (key: readonly string[]) => key[0] === 'metrics' || key[0] === 'runs' || key[0] === 'approvals'
/** Replies whose omission of an identity revokes it: metric strips only (a run leaving `status=active` stays visible). */
const revokeOnOmission = (key: readonly string[]) => key[0] === 'metrics'

/** The identities a reply holds: a key's own, or each row's of an aggregate reply. */
function replyIdentities(key: readonly string[], body: unknown): string[] {
  if (!stripOnRevoke(key)) return keyIdentities(key)
  return (rowsOf(body) ?? []).map((row) => rowIdentity(key, row)).filter((identity): identity is string => identity !== null)
}

/** `body` without `identity`: a strip's metric or a list's run is removed; an approval's `run` sidecar becomes `null`. */
function stripIdentity(key: readonly string[], body: unknown, identity: string): unknown {
  const rows = rowsOf(body)
  if (!rows) return body
  const data = key[0] === 'approvals'
    ? rows.map((row) => (rowIdentity(key, row) === identity ? { ...(row as object), run: null } : row))
    : rows.filter((row) => rowIdentity(key, row) !== identity)
  return { ...(body as object), data }
}

/**
 * The reply without its freshness, for comparing what a card shows. Only the
 * envelope's own `computed_at` (and its `data`'s, an item's) is left out: anything deeper, a record
 * or a field that happens to be named `computed_at`, is content and compares.
 */
function semantic(body: unknown): string {
  const data = (body as { data?: unknown } | null)?.data
  return JSON.stringify(body, function (this: unknown, name: string, value: unknown) {
    return name === 'computed_at' && (this === body || (data !== undefined && this === data)) ? undefined : value
  })
}

function computedAtOf(body: unknown): string | null {
  const data = (body as { data?: unknown })?.data
  if (data && typeof data === 'object' && !Array.isArray(data)) return ((data as { computed_at?: string }).computed_at) ?? null
  if (Array.isArray(data)) {
    const times = data.map((item) => (item as { computed_at?: string })?.computed_at).filter((time): time is string => typeof time === 'string')
    return times.sort().at(-1) ?? null
  }
  return null
}

function touch(k: string, entry: Entry) {
  cache.delete(k)
  cache.set(k, entry)
  while (cache.size > MAX_ENTRIES) {
    const oldest = cache.keys().next().value as string
    cache.delete(oldest)
    consumed.delete(oldest)
  }
}

type ItemLike = { id?: string; metric?: string; computed_at?: string; data?: unknown }
const isItem = (value: unknown): value is ItemLike => Boolean(value) && typeof value === 'object' && typeof (value as ItemLike).computed_at === 'string'

/**
 * `next` with every unchanged part of `previous` kept as the same object, so a card body memoized
 * on its data doesn't re-render. Item envelopes keep their own fresh `computed_at` (each metric of a
 * strip has its own freshness); only their unchanged `data` is reused. A `late` reply (its request
 * started before `previous` was stored) never rolls back an item computed after it; any other reply
 * is the server's current projection and wins whatever its `computed_at` (an older
 * computation with keys masked since must not leave the earlier, unmasked body on screen).
 */
function preserve(previous: unknown, next: unknown, late = true): unknown {
  if (previous === undefined) return next
  const before = (previous as { data?: unknown })?.data
  const after = (next as { data?: unknown })?.data
  if (isItem(before) && isItem(after)) return { ...(next as object), data: keepItem(before, after, late) }
  if (Array.isArray(before) && Array.isArray(after) && after.every(isItem)) {
    const old = new Map(before.filter(isItem).map((item) => [item.id, item]))
    return { ...(next as object), data: after.map((item) => (old.has(item.id) ? keepItem(old.get(item.id)!, item, late) : item)) }
  }
  return semantic(previous) === semantic(next) ? previous : next
}

/** Whether `a` was computed after `b` (a late reply never rolls back a newer value). */
function computedLater(a: string | undefined, b: string | undefined): boolean {
  const first = instant(a)
  const second = instant(b)
  if (!first || !second) return false
  return first[0] !== second[0] ? first[0] > second[0] : first[1] > second[1]
}

/**
 * An RFC 3339 time as [whole seconds in ms, the fraction as nine digits], so two times in the same
 * millisecond still order (`Date.parse` stops at milliseconds).
 */
function instant(text: string | undefined): [number, string] | null {
  const parts = /^(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2})(?:\.(\d+))?(Z|[+-]\d{2}:\d{2})$/i.exec(text ?? '')
  if (!parts) return null
  const seconds = Date.parse(`${parts[1]}${parts[3].toUpperCase()}`)
  return Number.isFinite(seconds) ? [seconds, (parts[2] ?? '').padEnd(9, '0').slice(0, 9)] : null
}

/** Where an item came from: when its request began and when it was stored, on one counter. */
interface Source {
  begun: number
  stamp: number
}

/**
 * Which of two replies for the same metric, from a strip and from its card's own poll, stands:
 * whether `next` (from a request that began at `begun`) replaces `held` (from `source`). When the
 * two requests overlapped (`held` was stored after `next`'s request began), the one that began
 * later wins, whatever either computed: a slower reply computed later may still hold a scope from
 * before the other's. Otherwise the one computed later wins: a later
 * request may be answered from an older cached computation, and a computation finished after the
 * other reply landed reflects the scope of its time.
 */
function supersedes(held: ItemLike, source: Source, next: ItemLike, begun: number): boolean {
  if (source.stamp > begun) return begun > source.begun
  return !computedLater(held.computed_at, next.computed_at)
}

/**
 * A strip reply (its request began at `begun`) with each item checked against its card's own
 * default-range entry, by `supersedes`. Returns the body and the source of each item kept from a card.
 * The strip `['metrics', slug, list?]` reads a synced card's entry of the same list
 * query, or an unsynced card's (which no list query changes); never a synced card of another list.
 */
function withNewerCards(strip: readonly string[], body: unknown, begun: number): { body: unknown; itemSource: Record<string, Source> } {
  const [, slug, list = ''] = strip
  const itemSource: Record<string, Source> = {}
  const items = (body as { data?: unknown })?.data
  if (!Array.isArray(items)) return { body, itemSource }
  let changed = false
  const merged = items.map((item) => {
    if (!isItem(item)) return item
    const metric = item.metric ?? ''
    const ownEntry = cache.get(serialize(['metric', slug, metric, '', list])) ?? cache.get(serialize(['metric', slug, metric, '']))
    const own = (ownEntry?.data as { data?: unknown } | undefined)?.data
    if (ownEntry && isItem(own) && own.id === item.id && !supersedes(own, ownEntry, item, begun)) {
      changed = true
      itemSource[metric] = { begun: ownEntry.begun, stamp: ownEntry.stamp }
      return own
    }
    return item
  })
  return { body: changed ? { ...(body as object), data: merged } : body, itemSource }
}

/**
 * One item of two successful replies: the one computed last wins, so a strip reply that lands
 * after a newer poll of its card (or the reverse) never replaces the newer value.
 */
function keepItem(before: ItemLike, after: ItemLike, late = true): ItemLike {
  if (late && computedLater(before.computed_at, after.computed_at)) return before
  if (semantic(before) !== semantic(after)) return after
  return before.computed_at === after.computed_at ? before : { ...after, data: before.data }
}

function store(key: readonly string[], k: string, body: unknown, url: string, epoch: number, navigationId: number | null, begun?: number, startSeq?: number) {
  const previous = cache.get(k)
  const identities = replyIdentities(key, body)
  // Late: its request started before the entry it replaces was stored.
  const late = previous !== undefined && begun !== undefined && previous.stamp > begun
  // A read that began before a write's reply was stored is older than it.
  if (late && previous.written) return
  const started = begun ?? stamps
  const strip = key[0] === 'metrics' ? withNewerCards(key, body, started) : undefined
  const data = preserve(previous?.data, strip ? strip.body : body, late)
  // Only the preload's own store carries its navigation's tag (consumed by the first mount).
  touch(k, { data, computedAt: computedAtOf(data), fetchedAt: Date.now(), url, epoch, identities, navigationId, stamp: ++stamps, begun: started, itemSource: strip?.itemSource })
  // Unchanged content keeps its object: the newest request that confirmed it counts.
  if (startSeq !== undefined && data !== null && typeof data === 'object') readSeqs.set(data, Math.max(readSeqs.get(data) ?? -1, startSeq))
  // A metric strip that omits an identity it used to contain revokes it.
  if (previous && revokeOnOmission(key)) {
    for (const identity of previous.identities) if (!identities.includes(identity)) revoke(identity)
  }
  // A card's own default-range reply (its poll) is the same item as the strip's: the strip entry
  // takes it, so the card reads one source and that metric keeps its own freshness.
  if (key[0] === 'metric' && key[3] === '') {
    // A synced card (five parts) belongs to the strip of its own list query; an
    // unsynced one's value is the same in every strip of its resource.
    const item = (data as { data?: unknown })?.data
    const strips =
      key.length > 4
        ? [serialize(key[4] ? ['metrics', key[1], key[4]] : ['metrics', key[1]])]
        : [...cache.keys()].filter((candidate) => {
            const parts = parse(candidate)
            return parts[0] === 'metrics' && parts[1] === key[1]
          })
    for (const sk of strips) mergeIntoStrip(sk, item, started)
  }
}

/** A card's own poll (its request began at `begun`) into the strip `sk`, when it `supersedes` the strip's item. */
function mergeIntoStrip(sk: string, item: unknown, begun: number) {
  const strip = cache.get(sk)
  const items = (strip?.data as { data?: unknown })?.data
  if (!strip || !Array.isArray(items) || !isItem(item)) return
  const metric = item.metric ?? ''
  const at = items.findIndex((candidate) => (candidate as ItemLike)?.metric === metric)
  if (at < 0) return
  const source = strip.itemSource?.[metric] ?? { begun: strip.begun, stamp: strip.stamp }
  if (!supersedes(items[at] as ItemLike, source, item, begun)) return
  const merged = items.map((candidate, index) => (index === at ? keepItem(candidate as ItemLike, item, false) : candidate))
  const data = { ...(strip.data as object), data: merged }
  touch(sk, { ...strip, data, computedAt: computedAtOf(data), itemSource: { ...strip.itemSource, [metric]: { begun, stamp: stamps } } })
  notify(sk)
}

export interface LoadOptions {
  /** The navigation whose preload this is: the page it commits doesn't fetch again. */
  navigationId?: number | null
  /** A poll: never placeholders, stale dimming, or progress; skipped while the key is in flight. */
  poll?: boolean
  /** Show the global progress bar (navigations and user-triggered reloads). */
  progress?: boolean
  /** The request is aborted when its last consumer leaves (counts for a filter set that's gone). */
  abortable?: boolean
  /** A denial's recovery pass (`deny`): a 403 to it is recorded and never clears or restarts again. */
  recovery?: boolean
  /** A re-read after a sibling key's 404: its own 404 removes its own entry only. */
  sibling?: boolean
}

/** Fetches `url` into `key`, sharing an in-flight request of the same generation and epoch. */
export function load(key: Key, url: string, options: LoadOptions = {}): Promise<void> {
  const k = serialize(key)
  const existing = inflight.get(k)
  const epoch = epochOf(k)
  if (existing && existing.generation === generation && existing.epoch === epoch) {
    if (options.progress && !existing.progress) {
      existing.progress = true
      existing.promise.then(startProgress(existing.started), () => undefined)
    }
    return existing.promise
  }
  // A hover's speculative read of the same url, generation and epoch is adopted (its
  // reply, under ten seconds old, or the request still in flight): hover-then-click is one request.
  const adopted = options.poll ? undefined : adopt(k, url, epoch)
  const started = adopted?.started ?? now()
  // On the store counter, so every store after this point is later and every one before earlier.
  const begun = adopted?.begun ?? ++stamps
  const startGeneration = generation
  const startSeq = adopted?.startSeq ?? revocationSeq
  const navigationId = options.navigationId ?? null
  const end = options.progress ? startProgress(started) : null
  // The flight ends before its reply is stored, so a landing reply never reads as revalidating.
  const settle = () => {
    if (inflight.get(k)?.promise === promise) inflight.delete(k)
  }
  // An adopted speculation's request keeps its own controller: an abortable load may still cancel it.
  const abortable = options.poll || options.abortable
  const controller = !abortable ? undefined : adopted ? adopted.controller : typeof AbortController !== 'undefined' ? new AbortController() : undefined
  // Only this request's own denial, while it is still current, clears the cache (a late 403 from
  // before an identity change or a newer request touches nothing).
  const current = () => startGeneration === generation && epochOf(k) === epoch
  // The offset read that replaces a denied page's cursor read is part of the same recovery pass.
  const recovery = Boolean(options.recovery) || recovering.get(k) === generation
  recovering.delete(k)
  const source = adopted ? adopted.promise : request<unknown>('GET', url, undefined, {}, controller?.signal, { current, key: k, recovery })
  const promise: Promise<void> = source.then(
    (body) => {
      settle()
      // A request cancelled because nobody reads it any more stores nothing, even when its reply
      // arrives anyway (a server or a fetch that ignored the abort).
      if (controller?.signal.aborted || startGeneration !== generation || epochOf(k) !== epoch) return
      // A relation view of a revoked parent is dropped, and never unrevokes it.
      if (dependencyRevoked(key, startSeq)) return
      let reply = body
      for (const identity of replyIdentities(key, body)) {
        if ((lastRevoked.get(identity) ?? -1) > startSeq) {
          if (!stripOnRevoke(key)) return
          reply = stripIdentity(key, reply, identity)
        }
      }
      store(key, k, reply, url, epoch, navigationId, begun, startSeq)
      for (const identity of replyIdentities(key, reply)) unrevoke(identity, startSeq)
      errors.delete(k)
      errorNavigations.delete(k)
      notify(k)
    },
    (reason: unknown) => {
      settle()
      // An adopted speculative read's denial is this load's own (`deny`, `SIGNED_OUT`).
      if (adopted) adoptDenial(reason, current)
      const error = reason instanceof Error ? reason : new Error(String(reason))
      // An aborted poll (a navigation) leaves no trace.
      if (controller?.signal.aborted) return
      // This request's own denial is shown (its handling bumped the generation); any other reply
      // to a request from before a clear is dropped.
      const ownDenial = error instanceof ApiError && error.deniedLive
      if (!ownDenial && (startGeneration !== generation || epochOf(k) !== epoch)) return
      // A list page refused on its cursor reads the same page by offset instead, showing no error.
      if (error instanceof ApiError && error.status === 422 && error.body.fields?.cursor && key[0] === 'list' && refused(url, identityResets)) return
      if (error instanceof ApiError && error.status === 404 && options.sibling) {
        // A recovery read's 404 (below) answers for its own key only: it never revokes the
        // identity again, so a sibling's recovery in flight or already stored stands.
        cache.delete(k)
      } else if (error instanceof ApiError && error.status === 404) {
        // A masking 404: this key's data goes, and so does its identity everywhere.
        const held = cache.get(k)?.identities ?? []
        cache.delete(k)
        const revoked = new Set([...keyIdentities(key), ...held])
        // A run's 404 says nothing about the manifest: it asks for nothing more.
        for (const identity of revoked) revoke(identity, { revalidate: !identity.startsWith('run:') })
        // The revocation dropped the other mounted reads of the same record (the live and trash
        // views share its identity): each reads again once, with a fresh request, so a valid
        // view is never stranded by its sibling's 404. A recovery read's own 404 stays its own.
        for (const [mk, consumer] of mounted) {
          if (mk === k || consumer.active <= 0 || !keyIdentities(parse(mk)).some((identity) => revoked.has(identity))) continue
          void load(parse(mk), consumer.url, { abortable: consumer.abortable, sibling: true })
        }
        // A record widget's 404 checks its record again (and no other record).
        if (key[0] === 'rwidget') void invalidateWhere((other) => other[0] === 'record' && other[1] === key[1] && other[2] === key[2])
      }
      // An item that failed on the server answers with its envelope (its error and trace): with
      // nothing shown yet, the envelope is what the card shows; over shown data it is a refresh error.
      // Never after a denial or a 404 (nothing may be shown), nor for a key revoked since the
      // request started (a late failure never restores a revoked item).
      const envelope = error instanceof ApiError ? (error.payload as { data?: unknown } | undefined) : undefined
      const revokedSince = keyIdentities(key).some((identity) => (lastRevoked.get(identity) ?? -1) > startSeq)
      const keepable = !(error instanceof ApiError && [401, 403, 404].includes(error.status)) && !revokedSince
      if (keepable && envelope && isItem(envelope.data) && (envelope.data as { error?: unknown }).error && !cache.has(k)) {
        store(key, k, envelope, url, epoch, navigationId)
      }
      errors.set(k, error)
      errorStamps.set(k, ++stamps)
      if (navigationId !== null) errorNavigations.set(k, navigationId)
      else errorNavigations.delete(k)
      notify(k)
    },
  ).finally(() => {
    end?.()
    if (inflight.get(k)?.promise === promise) inflight.delete(k)
    notify(k)
  })
  inflight.set(k, { promise, generation, epoch, started, navigationId, poll: Boolean(options.poll), progress: Boolean(options.progress), url, controller })
  notify(k)
  return promise
}

/** Route preloads: starts (or shares) the request; resolves when it settles. */
export function prefetch(key: Key, url: string, navigationId: number | null = null, { abortable = false }: { abortable?: boolean } = {}): Promise<void> {
  if (speculating) {
    speculate(key, url)
    return Promise.resolve()
  }
  return load(key, url, { navigationId, abortable })
}

/**
 * A route preload for a read its page keeps for `freshFor` ms (a count): it starts (or shares) the
 * request only when the stored value is older than that, or was stored before a write, so the page
 * that mounts next reads exactly what it would have read without the preload. Its request may be
 * aborted when nobody reads it any more, as the page's own would be.
 */
export function prefetchUnlessFresh(key: Key, url: string, navigationId: number, freshFor: number): Promise<void> {
  if (speculating) return Promise.resolve()
  const k = serialize(key)
  const entry = cache.get(k)
  if (freshFor > 0 && entry && entry.epoch === epochOf(k) && Date.now() - entry.fetchedAt < freshFor) return Promise.resolve()
  return load(key, url, { navigationId, abortable: true })
}

/**
 * A route gate: starts the request tagged with the navigation, and returns it to wait for,
 * or `null` when the key is cached, so the navigation commits in the same tick. `abortable`: the
 * page that adopts it may cancel it when nobody reads it any more (a search typed past).
 */
export function gate(key: Key, url: string, navigationId: number, { abortable = false }: { abortable?: boolean } = {}): Promise<void> | null {
  if (speculating) {
    speculate(key, url)
    return null
  }
  const hit = cache.has(serialize(key))
  const request = prefetch(key, url, navigationId, { abortable })
  return hit ? null : request
}

// ── Hover-intent preloads.

/**
 * A speculative read: never in the shared cache, `inflight` or the progress bar until a load adopts
 * it. Its own failure is dropped; an adopted one is handled as the adopter's.
 */
interface Speculation {
  url: string
  generation: number
  epoch: number
  started: number
  begun: number
  startSeq: number
  promise: Promise<unknown>
  /** Cancels its fetch: the load that adopts it may, when nobody reads it any more. */
  controller?: AbortController
  /** When its reply landed (`null` while in flight). */
  settledAt: number | null
}

const speculations = new Map<string, Speculation>()
/** How long a speculative reply may wait for its navigation. */
const SPECULATION_MS = 10_000
const MAX_SPECULATIONS = 32
let speculating = false

/** Runs a route's preloader speculatively: its `gate` and `prefetch` calls start speculative reads. */
export function speculatively(run: () => unknown) {
  speculating = true
  try {
    run()
  } catch {
    // A preload is a hint only.
  } finally {
    speculating = false
  }
}

const usable = (held: Speculation, url: string, epoch: number) =>
  held.url === url && held.generation === generation && held.epoch === epoch && (held.settledAt === null || Date.now() - held.settledAt < SPECULATION_MS)

function speculate(key: Key, url: string) {
  const k = serialize(key)
  const epoch = epochOf(k)
  // A cached or loading key needs none: its navigation commits at once, or joins the request.
  if (cache.has(k) || inflight.has(k)) return
  const held = speculations.get(k)
  if (held && usable(held, url, epoch)) return
  const startGeneration = generation
  const current = () => startGeneration === generation && epochOf(k) === epoch
  const controller = typeof AbortController !== 'undefined' ? new AbortController() : undefined
  const promise = request<unknown>('GET', url, undefined, {}, controller?.signal, { current, key: k, speculative: true })
  const entry: Speculation = { url, generation, epoch, started: now(), begun: ++stamps, startSeq: revocationSeq, promise, controller, settledAt: null }
  promise.then(
    () => {
      entry.settledAt = Date.now()
    },
    () => {
      // A failed speculation changes nothing shared: it is simply gone.
      if (speculations.get(k) === entry) speculations.delete(k)
    },
  )
  speculations.delete(k)
  speculations.set(k, entry)
  while (speculations.size > MAX_SPECULATIONS) speculations.delete(speculations.keys().next().value as string)
}

/** The speculation `load` takes over for `k`, when it was for the same url, generation and epoch and is fresh. */
function adopt(k: string, url: string, epoch: number): Speculation | undefined {
  const held = speculations.get(k)
  if (!held) return undefined
  speculations.delete(k)
  if (!usable(held, url, epoch)) return undefined
  // Started before a revocation of what it reads: its reply would be dropped on landing, so the
  // navigation reads anew instead.
  const key = parse(k)
  const revoked = [...keyIdentities(key), ...keyDependencies(key)].some((identity) => (lastRevoked.get(identity) ?? -1) > held.startSeq)
  return revoked ? undefined : held
}

/** The cached data of `key`, if any. */
export function peek<T>(key: Key): T | null {
  return (cache.get(serialize(key))?.data as T | undefined) ?? null
}

// A read-only window into the cache for the jsdom tests: `__backroomPeek(key)`. Only the test build
// (`vite build --mode test`, see vite.config.ts) defines `__BACKROOM_TEST__`; production bundles drop it.
if (__BACKROOM_TEST__ && typeof window !== 'undefined') {
  ;(window as unknown as { __backroomPeek?: typeof peek }).__backroomPeek = peek
  // The cache contract's unit tests drive the cache directly (the test build only).
  queueMicrotask(() => {
    // `mount(key, url)` registers a mounted reader of `key` (as `useData` does) and answers its release.
    const mount = (key: Key, url: string) => {
      const k = serialize(key)
      mounted.set(k, { url, count: 1, active: 1, abortable: false })
      return () => mounted.delete(k)
    }
    ;(window as unknown as { __backroomCache?: object }).__backroomCache = { peek, load, refreshed, setSession, setRevision, afterWrite, forgetAll, cacheIdentity, startWrite, writeCurrent, revoke, rowCount, rememberRowCount, knownRowCount, isRevoked, invalidate, currentGeneration, mount, request, transient, setDependencies, setManifestReloader, errorNavigationKeys: () => [...errorNavigations.keys()].map(parse), dump: () => JSON.stringify([...cache.values()].map((entry) => entry.data)), readers: () => Object.fromEntries([...mounted].map(([k, consumer]) => [k, consumer.count])), errorStatuses: () => [...errors].map(([k, error]) => [parse(k), (error as ApiError).status ?? null]), snapshots: () => [...snapshots.keys()].map(parse), listeners: () => [...listeners.keys()].map(parse) }
  })
}

/** A save's guard, taken when it starts: its reply is kept only if it is still current when it lands. */
export interface WriteTicket {
  generation: number
  seq: number
  id: number
  scope: string
}

let writeIds = 0
/** Scope (a record, or a resource's create form) → the newest save started on it. */
const latestWrites = new Map<string, number>()

/** Starts a save on `scope`: a newer save on the same scope supersedes this one. */
export function startWrite(scope: string): WriteTicket {
  const ticket = { generation, seq: revocationSeq, id: ++writeIds, scope }
  latestWrites.set(scope, ticket.id)
  return ticket
}

/**
 * Whether a save's reply may still be shown and stored under `keys`: no sign-out, denial or
 * identity change since it started, no newer save on its scope, and none of the keys' identities
 * revoked meanwhile (a late save never restores a revoked record).
 */
export function writeCurrent(ticket: WriteTicket, keys: Key[]): boolean {
  return ticket.generation === generation && writeLanded(ticket, keys)
}

/**
 * Like `writeCurrent`, but also true when only the panel moved on since the save started: the same
 * person in the same session got a new manifest (another role, a new version of the app), or one of
 * the page's reads was denied. Such a reply shows no data, which was read under the old rights, but
 * the write happened. The person must hear it: a form that looks unsent is sent twice.
 */
export function writeLanded(ticket: WriteTicket, keys: Key[]): boolean {
  if (ticket.generation < sessionBegan || latestWrites.get(ticket.scope) !== ticket.id) return false
  return keys.every((key) => [...keyIdentities(key), ...keyDependencies(key)].every((identity) => (lastRevoked.get(identity) ?? -1) <= ticket.seq))
}

/** Writes a write's response into `key` (the edit form, after save; guard it with `writeCurrent`). */
export function setData(key: Key, value: unknown, url = '') {
  const k = serialize(key)
  store(key, k, value, url || cache.get(k)?.url || '', epochOf(k), null)
  cache.get(k)!.written = true
  errors.delete(k)
  errorNavigations.delete(k)
  notify(k)
}

/** After a write: bumps the epoch of every key matching `kind` and `resource` exactly and refetches the mounted ones. */
export function invalidate(
  { kind, resource }: { kind: string; resource?: string },
  options: { progress?: boolean; skip?: ReadonlySet<string> } = {},
): Promise<void> {
  return invalidateWhere((key) => key[0] === kind && (resource === undefined || key[1] === resource), options)
}

/**
 * Bumps the epoch of every key `match` selects and refetches the mounted ones: the writes that touch
 * only their own keys (a cancel, marking notices read, a queued run's receipt).
 */
export function invalidateWhere(
  match: (key: readonly string[]) => boolean,
  { progress = false, skip }: { progress?: boolean; skip?: ReadonlySet<string> } = {},
): Promise<void> {
  // A hover's speculative read is stale after the write too (never adopted).
  // A preload that failed counts too: its error no longer stands in for a read after the write.
  const keys = new Set([...cache.keys(), ...inflight.keys(), ...mounted.keys(), ...speculations.keys(), ...errorNavigations.keys()])
  const refetches: Promise<void>[] = []
  for (const k of keys) {
    const key = parse(k)
    if (!match(key)) continue
    // A key the same write removed (`afterWrite`'s drops) holds its terminal state.
    if (skip?.has(k)) continue
    speculations.delete(k)
    errorNavigations.delete(k)
    epochs.set(k, epochOf(k) + 1)
    dropFlight(k)
    const consumer = mounted.get(k)
    if (consumer && consumer.active > 0) refetches.push(load(key, consumer.url, { progress, abortable: consumer.abortable }))
    else notify(k)
  }
  return Promise.all(refetches).then(() => undefined)
}

/**
 * Resolves once the mounted lists of `slug`, and its records `ids`, show what a write that just landed
 * left: no read of them is in flight that hasn't answered since this call. At once when there is none.
 *
 * It asks about whatever is mounted at the time, not about the reads that were in flight at first:
 * one replaced by a newer read, moved to another key (a refused cursor, another page) or left by its
 * page no longer counts, and a list another write reads again after it answered doesn't either.
 */
export function refreshed(slug: string, ids: readonly string[]): Promise<void> {
  const since = stamps
  const reading = () =>
    [...mounted.keys()].some((k) => {
      const key = parse(k)
      const flight = inflight.get(k)
      return key[1] === slug && (key[0] === 'list' || (key[0] === 'record' && ids.includes(key[2]))) && flight && !flight.poll && (cache.get(k)?.stamp ?? 0) <= since
    })
  if (!reading()) return Promise.resolve()
  return new Promise((resolve) => {
    let timer: ReturnType<typeof setTimeout> | undefined
    // Asked again a tick later: a page moving to another key lets go of the old one first.
    const check = () => {
      timer ??= setTimeout(() => {
        timer = undefined
        if (reading()) return
        watchers.delete(check)
        resolve()
      }, 0)
    }
    watchers.add(check)
  })
}

/** When the newest entry was stored (`Entry.stamp`), for "stored after this point" checks. */
export function storeStamp(): number {
  return stamps
}

/**
 * The store stamp when the current generation began (a sign-out, denial or identity change): a
 * reply or error of the new generation, even one that landed before a render noticed the change,
 * is later.
 */
export function generationStartStamp(): number {
  return generationStamp
}

/** The store stamp of `key`'s entry, or `null`. */
export function stampOf(key: Key): number | null {
  return cache.get(serialize(key))?.stamp ?? null
}

/** The store stamp at which `key`'s current error was set, or `null`. */
export function errorStampOf(key: Key): number | null {
  const k = serialize(key)
  return errors.has(k) ? errorStamps.get(k) ?? null : null
}

/** Refetches `key` now, dropping any older reply still in flight (the newest request wins). */
export function refresh(key: Key, url: string): Promise<void> {
  const k = serialize(key)
  epochs.set(k, epochOf(k) + 1)
  dropFlight(k)
  return load(key, url, { abortable: mounted.get(k)?.abortable })
}

/** Records a write removed: of `slug` (the write's own resource when absent), and whether from trash too. */
export interface Gone {
  slug?: string
  ids: string[]
  trash: boolean
}

/**
 * After a successful write on resource `slug`: its lists, counts, records, metric strip and cards,
 * and dashboard metrics refetch. `gone`: records the write removed — their own
 * record keys (the live ones; with `trash`, the trashed ones too) are dropped and end as removed,
 * never refetched, and their identity is revoked so every consumer of it lets go.
 */
export function afterWrite(slug: string | null, gone?: Gone) {
  const removedFrom = gone?.slug ?? slug
  const skip = removedFrom !== null && gone ? dropRecords(removedFrom, gone) : undefined
  // `null`: a write outside a resource (an approval decision) may change any of them. This is a
  // write's one refresh path: nothing else refetches on `WRITTEN`, so a write starts one request
  // per mounted key.
  for (const kind of RESOURCE_KINDS) void invalidate({ kind, resource: slug ?? undefined }, { skip })
  // Every resource whose views display `slug`'s rows refreshes too.
  for (const dependent of slug === null ? [] : dependents.get(slug) ?? []) {
    for (const kind of RESOURCE_KINDS) void invalidate({ kind, resource: dependent }, { skip })
  }
  // A page's own action (`page.{id}`) matches no item key: that page's items and
  // record sections refetch.
  const page = slug?.startsWith('page.') ? slug.slice('page.'.length) : null
  if (page !== null) afterPageWrite(page, skip)
  // The sidebar's badges span every resource, and so may a provider's options (an
  // `options_with` closure reads whatever it likes).
  void invalidate({ kind: 'badges' })
  void invalidate({ kind: 'provided' })
}

/**
 * After an action run from page `page` (its own, or a resource's from a header or a
 * group), that page's items and record sections refetch: its widgets key by no resource.
 */
export function afterPageWrite(page: string, skip?: ReadonlySet<string>) {
  void invalidateWhere((key) => (key[0] === 'item' && key[2].startsWith(`${page}/`)) || (key[0] === 'section' && key[2] === page), { skip })
}

// ── Central dependencies, from the manifest's `resources[].depends_on`.

/** Resource → the resources whose views display its rows (the reverse of `depends_on`). */
let dependents = new Map<string, string[]>()

/** Sets the dependencies from the manifest: `map` is each resource's `depends_on`. */
export function setDependencies(map: Record<string, readonly string[] | undefined>) {
  const next = new Map<string, string[]>()
  for (const [slug, targets] of Object.entries(map)) {
    for (const target of targets ?? []) if (target !== slug) next.set(target, [...(next.get(target) ?? []), slug])
  }
  dependents = next
}

/**
 * After a write to resource `slug` was refused (`403`): its mounted reads refetch once in place,
 * with no new generation, so nothing on screen resets (a form keeps its input, a dialog its error).
 */
export function revalidate(slug: string) {
  for (const kind of RESOURCE_KINDS) void invalidate({ kind, resource: slug })
}

/**
 * Drops the record keys of records a write removed: each record's identity is revoked (a mounted
 * duplicate form lets its draft go; the trash view of a record moved to trash is refetched by the
 * same write), and its own keys get a new epoch, no entry, no reply in flight, and a terminal
 * "removed" error (an open page leaves its placeholder) without any request. Returns those keys,
 * for the write's invalidation to leave alone.
 */
function dropRecords(slug: string, { ids, trash }: Gone): Set<string> {
  for (const id of ids) revoke(`record:${slug}:${id}`, { revalidate: false })
  const skip = new Set<string>()
  const keys = new Set([...cache.keys(), ...inflight.keys(), ...mounted.keys()])
  for (const k of keys) {
    const key = parse(k)
    if (key[0] !== 'record' || key[1] !== slug || !ids.includes(key[2])) continue
    if (!trash && /[?&]trashed=with/.test(key[3] ?? '')) continue
    epochs.set(k, epochOf(k) + 1)
    dropFlight(k)
    cache.delete(k)
    errors.set(k, new ApiError(404, { code: 'not_found', message: trash ? t('record.deleted_permanently') : t('record.was_deleted') }))
    errorStamps.set(k, ++stamps)
    errorNavigations.delete(k)
    skip.add(k)
    notify(k)
  }
  return skip
}

/** The kinds of data that read one resource's rows: a write to it refetches them all. */
const RESOURCE_KINDS = ['list', 'record', 'count', 'views', 'metrics', 'metric', 'item', 'relation', 'section', 'rwidget', 'lwidget', 'aggregate']

// The cache identity: the session (`bootstrap.session_key`) and the authorization
// revision (the manifest ETag). A change of either drops every entry and every reply in flight,
// then refetches what is mounted, so nothing read under another identity is ever shown.
let session = ''
let revision = ''
/** The first generation of this session: a sign-out or another session starts a new one, a denied read doesn't. */
let sessionBegan = 0

function resetIdentity() {
  generation++
  // Before anything re-renders or refetches: no cursor crosses an identity change.
  clearContinuations()
  generationStamp = stamps
  cache.clear()
  for (const k of [...inflight.keys()]) dropFlight(k)
  errors.clear()
  errorNavigations.clear()
  consumed.clear()
  // Placeholder row counts and revocations belong to the old identity too.
  rowCounts.clear()
  revocations.clear()
  // A revocation the old identity saw asks nothing of the new one's manifest.
  revalidationPending = false
  lastRevoked.clear()
  speculations.clear()
  identityResets++
  notifyAll()
  revokedListeners.forEach((listener) => listener())
  // A page read by cursor re-renders into its offset read instead.
  void refetchMounted((k) => !cursorIn(k))
  // Last, so a listener already reads the new identity.
  for (const entry of [...identityResetListeners]) {
    try {
      entry.listener()
    } catch (error) {
      console.error(error)
    }
  }
}

const identityResetListeners = new Set<{ listener: () => void }>()

/**
 * Calls `listener` after each cache identity reset (a session or authorization revision
 * change), once the cache is cleared, the generation bumped and the mounted reads refetching. A
 * routine `deny` isn't one. Listeners run in subscription order; one that throws is logged and the
 * others still run. Returns the unsubscribe.
 */
export function onIdentityReset(listener: () => void): () => void {
  const entry = { listener }
  identityResetListeners.add(entry)
  return () => {
    identityResetListeners.delete(entry)
  }
}

/** Sets the session key (from the bootstrap); a change clears the cache. */
export function setSession(key: string | null | undefined) {
  if ((key ?? '') === session) return
  session = key ?? ''
  sessionBegan = generation + 1
  resetIdentity()
}

/** Sets the authorization revision (the manifest ETag); a change clears the cache. */
export function setRevision(etag: string | null | undefined) {
  if ((etag ?? '') === revision) return
  revision = etag ?? ''
  resetIdentity()
}

/** The cache identity (session and authorization revision). */
export function cacheIdentity(): string {
  return `${session}|${revision}`
}

/** How long a stored count or view count stays current before a mount refetches it. */
export const COUNT_FRESH_MS = 30_000

/** After a masking 404 or an omission: the identity's data goes everywhere, and in-flight replies carrying it are dropped. */
export function revoke(identity: string, { revalidate = true }: { revalidate?: boolean } = {}) {
  revocations.set(identity, ++revocationSeq)
  lastRevoked.set(identity, revocationSeq)
  for (const [k, entry] of [...cache]) {
    if (!entry.identities.includes(identity)) continue
    const key = parse(k)
    if (stripOnRevoke(key)) {
      touch(k, { ...entry, data: stripIdentity(key, entry.data, identity), identities: entry.identities.filter((held) => held !== identity) })
    } else {
      cache.delete(k)
    }
    notify(k)
  }
  for (const [k] of [...inflight]) {
    if (keyIdentities(parse(k)).includes(identity)) dropFlight(k)
  }
  dropDependents(identity)
  // Every data consumer re-renders (one still showing a previous key's data that held the identity
  // drops it). Only the per-key listeners: a revocation isn't a sign-out, so polls keep running.
  for (const set of listeners.values()) set.forEach((listener) => listener())
  revokedListeners.forEach((listener) => listener())
  // The shell elements' `backroom-revoked`, by identity. Listeners must not throw.
  identityRevokedListeners.forEach((listener) => listener(identity))
  // A revocation that the manifest's own revalidation found doesn't revalidate it again.
  if (revalidate) {
    if (manifestReloader) manifestReloader()
    else revalidationPending = true
  }
}

const identityRevokedListeners = new Set<(identity: string) => void>()

/** Calls `listener` with each identity `revoke` drops, after its cache work. Returns the unsubscribe. */
export function onRevoked(listener: (identity: string) => void) {
  identityRevokedListeners.add(listener)
  return () => void identityRevokedListeners.delete(listener)
}

/** A request that started after a revocation succeeded with the identity: it is visible again. */
function unrevoke(identity: string, startSeq: number) {
  const at = revocations.get(identity)
  if (at === undefined || at > startSeq) return
  revocations.delete(identity)
  revokedListeners.forEach((listener) => listener())
  // The parent is back (a record reply): its mounted relation views read again.
  void refetchMounted((k) => keyDependencies(parse(k)).includes(identity))
}

/** When `identity` was last revoked in this tab (`-1`: never), kept after it is visible again. */
export function revokedAt(identity: string): number {
  return lastRevoked.get(identity) ?? -1
}

/**
 * Whether the stored reply `data` was read after `identity`'s last revocation: a row it holds is
 * shown again. A reply the cache didn't read counts as older than every revocation.
 */
export function readSince(data: unknown, identity: string): boolean {
  const seq = data !== null && typeof data === 'object' ? readSeqs.get(data) : undefined
  return (seq ?? -1) >= revokedAt(identity)
}

/** Whether `identity` was revoked in this tab (its slot says "Not available" until the manifest drops it). */
export function isRevoked(identity: string): boolean {
  return revocations.has(identity)
}

export function useRevoked(identity: string): boolean {
  return useSyncExternalStore(
    (listener) => {
      revokedListeners.add(listener)
      return () => revokedListeners.delete(listener)
    },
    () => revocations.has(identity),
  )
}

/**
 * A current request's 401 or 403: nothing cached may be shown again. After a 403 the other
 * mounted reads start again under the new authorization, once: that recovery pass's own 403s are
 * only recorded (each read shows its denial), so two denied reads never restart each other. The
 * denied key, `except`, keeps its request until its error is recorded. A 401 is a sign-out, and
 * terminal.
 */
export function deny(status: number, except?: string, recovery = false) {
  if (status === 403 && recovery) return
  if (status === 401) return forgetAll(except)
  forget(except)
  // A page read by cursor re-renders into its offset read, which reads in this recovery pass.
  for (const k of mounted.keys()) {
    const offset = offsetOf(cursorIn(k))
    if (offset) recovering.set(serialize(offset), generation)
  }
  void refetchMounted((k) => k !== except && !cursorIn(k), { recovery: true })
}

/** The offset reads that belong to the recovery pass of the generation they're stamped with. */
const recovering = new Map<string, number>()

/** The cursor a list key reads by, if any. */
const cursorIn = (k: string) => (parse(k)[0] === 'list' ? new URLSearchParams(parse(k)[2]).get('cursor') : null)

/**
 * After a sign-out or a denial: nothing cached may be shown again, and replies already in flight are
 * dropped (`except`, the denied request itself, is dropped without aborting it, so its error lands).
 */
export function forgetAll(except?: string) {
  sessionBegan = generation + 1
  forget(except)
}

function forget(except?: string) {
  generation++
  generationStamp = stamps
  cache.clear()
  for (const k of [...inflight.keys()]) {
    if (k === except) inflight.delete(k)
    else dropFlight(k)
  }
  errors.clear()
  errorNavigations.clear()
  rowCounts.clear()
  revocations.clear()
  revalidationPending = false
  lastRevoked.clear()
  speculations.clear()
  consumed.clear()
  notifyAll()
  revokedListeners.forEach((listener) => listener())
}

/** Changes with the session, not with the person's rights in it (`writeLanded`). */
export function currentSession() {
  return sessionBegan
}

export function currentGeneration() {
  return generation
}

/** Whether the last generation change was an identity change (polls keep running) rather than a denial. */
export function identityChangeCount() {
  return identityResets
}

/**
 * The surface a remembered row count stands for when its exact key was never seen: one list, one
 * record's tab of one kind, the audit page. Surfaces that merely share a request kind (the audit
 * page and every record's Activity tab both read `/audit`) never share a family, so a page of 50
 * never sizes a tab that usually holds three.
 */
export type RowFamily = readonly string[]

const familySlot = (family: RowFamily) => `\u001e${family.join(SEP)}`

/** The last known row count for a list key, or for its family; memory only. */
export function rowCount(key: Key, fallback: number, family: RowFamily = [key[0], key[1]]): number {
  return rowCounts.get(serialize(key)) ?? rowCounts.get(familySlot(family)) ?? fallback
}

/** The row count `key` is known to have (`0` included), or `undefined` when it was never seen. */
export function knownRowCount(key: Key): number | undefined {
  return rowCounts.get(serialize(key))
}

/**
 * Remembers `key`'s row count. Its family only learns a count above 0: an empty result says nothing
 * about how long the family's other lists are, and a family stuck at 0 would draw a header-only
 * placeholder that its rows then push down.
 */
export function rememberRowCount(key: Key, count: number, family: RowFamily = [key[0], key[1]]) {
  rowCounts.set(serialize(key), count)
  if (count > 0) rowCounts.set(familySlot(family), count)
}

/**
 * How stale content should look (`[data-stale]`): `'change'` when it is the previous query's data
 * while the user's new query loads (it answers quickly), `'refresh'` when cached data revalidates
 * in the background (it stays quiet). `undefined` when it isn't stale.
 */
export function staleLook(state: { stale: boolean; previous: boolean }): 'change' | 'refresh' | undefined {
  return state.stale ? (state.previous ? 'change' : 'refresh') : undefined
}

/** `staleLook` as the class that dims one element (a count, a list's "1–25 of 217"). */
export function staleClass(state: { stale: boolean; previous: boolean }): 'stale-change' | 'stale-refresh' | undefined {
  const look = staleLook(state)
  return look && `stale-${look}`
}

export interface DataState<T> {
  /** What to render: this key's cache, the previous key's data, or fresh data. */
  data: T | null
  /** `data` belongs to a different key (the old page, filter, or sort). */
  previous: boolean
  /** `data` is this key's cache and a request for it is in flight. */
  revalidating: boolean
  /** `(previous || revalidating)` and `PLACEHOLDER_MS` has elapsed: drives the stale look. */
  stale: boolean
  /** For placeholders, when there is no data at all. */
  pending: 'idle' | 'waiting' | 'shown'
  /** The last error for this key (data is kept, except after a denial or a 404). */
  error: Error | null
  /** Freshness metadata, kept apart from data. */
  computedAt: string | null
  /** Refetches with the progress bar, dropping any reply still in flight. */
  reload: () => Promise<void>
  /** When the current request started (for timers that count from it). */
  since: number | undefined
  /** The serialized key `data` belongs to: list regions are keyed by it, so a new query mounts fresh rows. */
  dataKey: string | null
}

function subscribe(k: string, listener: () => void) {
  let set = listeners.get(k)
  if (!set) listeners.set(k, (set = new Set()))
  set.add(listener)
  generationListeners.add(listener)
  return () => {
    set!.delete(listener)
    generationListeners.delete(listener)
    // Nobody reads the key any more: its listener set and its snapshot (with the reply it holds)
    // go. A key still read takes new ones at the next render, so a reset leaves nothing of the old
    // identity here.
    if (!set!.size) listeners.delete(k), snapshots.delete(k)
  }
}

interface Snapshot {
  entry: Entry | undefined
  error: Error | undefined
  flight: Flight | undefined
  generation: number
  revocations: number
}

const snapshots = new Map<string, Snapshot>()

function snapshot(k: string): Snapshot {
  const entry = cache.get(k)
  const error = errors.get(k)
  const flight = inflight.get(k)
  const last = snapshots.get(k)
  if (last && last.entry === entry && last.error === error && last.flight === flight && last.generation === generation && last.revocations === revocationSeq) return last
  const next = { entry, error, flight, generation, revocations: revocationSeq }
  snapshots.set(k, next)
  return next
}

export interface UseDataOptions {
  /** Keep showing the previous key's data (marked `previous`) until this key's arrives. */
  keepPrevious?: boolean
  /** A user-triggered key change (paging, filtering, a range switch) shows the progress bar. */
  progressOnChange?: boolean
  /** Read the key without fetching it on mount (a strip card's own key, filled by polls and range switches). */
  passive?: boolean
  /** Reuse a cached entry this young (ms) instead of revalidating on mount (counts: `COUNT_FRESH_MS`). */
  freshFor?: number
  /** Abort the request when the last consumer of the key leaves. */
  abortOnLeave?: boolean
}

/**
 * The data of `key` from `url`: cached data shows at once and a request always follows on mount,
 * except when the navigation that committed this page already preloaded it.
 */
export function useData<T>(key: Key | null, url: string | null, options: UseDataOptions = {}): DataState<T> {
  const k = key ? serialize(key) : ''
  const sub = useCallback((listener: () => void) => (k ? subscribe(k, listener) : () => undefined), [k])
  const snap = useSyncExternalStore(sub, () => (k ? snapshot(k) : EMPTY))
  const keyRef = useRef<{ k: string; key: Key | null; url: string | null }>({ k, key, url })
  keyRef.current = { k, key, url }
  const shown = useRef<{ k: string; data: unknown; generation: number } | null>(null)
  const lastKey = useRef(k)

  useEffect(() => {
    if (!key || !url) return
    const active = options.passive ? 0 : 1
    const consumer = mounted.get(k)
    if (consumer) {
      consumer.count++
      consumer.active += active
      consumer.abortable ||= Boolean(options.abortOnLeave)
    } else mounted.set(k, { url, count: 1, active, abortable: Boolean(options.abortOnLeave) })
    const entry = cache.get(k)
    const flight = inflight.get(k)
    const committed = navigationProvider()
    // The navigation's own preload satisfies this mount, once: a later mount under the same
    // navigation (a range switched away and back) revalidates as usual.
    // A preload that failed counts too: the page shows its error rather than asking again at once.
    // A write since the preload (a new epoch) makes its reply, request or error stale: the page reads anew.
    const epoch = epochOf(k)
    const failed = !entry && !flight && errors.has(k) && errorNavigations.get(k) === committed
    const tagged =
      (entry?.navigationId === committed && entry.epoch === epoch) ||
      (flight?.navigationId === committed && flight.generation === generation && flight.epoch === epoch) ||
      failed
    const preloaded = committed > 0 && tagged && consumed.get(k) !== committed
    if (preloaded) {
      // Consumed after this commit, so StrictMode's immediate re-run still counts as this mount.
      setTimeout(() => consumed.set(k, committed), 0)
    } else if (!options.passive) {
      // A write since it was stored (a new epoch) makes it stale whatever its age.
      const fresh = Boolean(options.freshFor && entry && entry.epoch === epochOf(k) && Date.now() - entry.fetchedAt < options.freshFor)
      const userChange = options.progressOnChange && lastKey.current !== k
      if (!fresh) void load(key, url, { progress: Boolean(userChange), abortable: options.abortOnLeave })
    }
    lastKey.current = k
    return () => {
      const held = mounted.get(k)
      if (held) held.active -= active
      if (held && --held.count <= 0) {
        mounted.delete(k)
        // Nobody reads it any more: an abortable request is cancelled, not just ignored.
        const running = inflight.get(k)
        if (options.abortOnLeave && running?.controller) {
          running.controller.abort()
          // As a navigation's aborted poll: a new epoch, so nothing of this request is kept or shared.
          epochs.set(k, epochOf(k) + 1)
          inflight.delete(k)
        }
        wake()
      }
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [k, url])

  const entry = snap.entry
  if (entry && shown.current?.k !== k) shown.current = null
  if (entry) shown.current = { k, data: entry.data, generation: snap.generation }
  if (shown.current && shown.current.generation !== snap.generation) shown.current = null
  // Previous data whose key holds a revoked identity is never shown again.
  if (shown.current && shown.current.k !== k && [...keyIdentities(parse(shown.current.k)), ...keyDependencies(parse(shown.current.k))].some((identity) => revocations.has(identity))) shown.current = null
  const previousData = !entry && options.keepPrevious && shown.current && shown.current.k !== k ? shown.current.data : null
  const flight = snap.flight && !snap.flight.poll ? snap.flight : undefined
  const data = (entry?.data ?? previousData ?? null) as T | null
  const previous = !entry && previousData !== null
  const revalidating = Boolean(entry && flight)
  const since = flight?.started
  const waitingForData = !data && Boolean(flight || (!snap.error && key))
  const pending = usePendingFlag(waitingForData, since)
  const staleFlag = usePendingFlag(Boolean((previous || revalidating) && flight), since)
  const reload = useCallback(() => {
    const { key: current, url: currentUrl } = keyRef.current
    if (!current || !currentUrl) return Promise.resolve()
    const ck = serialize(current)
    epochs.set(ck, epochOf(ck) + 1)
    dropFlight(ck)
    return load(current, currentUrl, { progress: true, abortable: mounted.get(ck)?.abortable })
  }, [])
  const error = snap.error ?? null
  // A denial or a 404 leaves nothing to show.
  const cleared = error instanceof ApiError && [401, 403, 404].includes(error.status) && !entry
  return {
    data: cleared ? null : data,
    previous: cleared ? false : previous,
    revalidating,
    stale: !cleared && staleFlag === 'shown',
    pending: cleared ? 'idle' : pending,
    error,
    computedAt: entry?.computedAt ?? null,
    reload,
    since,
    dataKey: cleared ? null : entry ? k : previous ? shown.current?.k ?? null : null,
  }
}

const EMPTY: Snapshot = { entry: undefined, error: undefined, flight: undefined, generation: 0, revocations: 0 }

/** Re-renders when the cache generation changes (a sign-out or denial). */
export function useGeneration(): number {
  return useSyncExternalStore(
    (listener) => {
      generationListeners.add(listener)
      return () => generationListeners.delete(listener)
    },
    () => generation,
  )
}

// ── A non-cached read for pickers.

/**
 * A non-cached GET of `url` that resolves only when the cache generation and identity are unchanged
 * since it started; otherwise its reply (or failure) is dropped and the promise never settles, so a
 * picker never shows options read under another identity.
 */
export function transient<T>(url: string, { signal }: { signal?: AbortSignal } = {}): Promise<T> {
  const started = generation
  const identity = cacheIdentity()
  const current = () => started === generation && identity === cacheIdentity()
  return new Promise<T>((resolve, reject) => {
    request<T>('GET', url, undefined, {}, signal, { current }).then(
      (body) => current() && resolve(body),
      (reason: unknown) => current() && !signal?.aborted && reject(reason),
    )
  })
}

/** Whether `key` has a request in flight (polls skip it). */
export function inFlight(key: Key): boolean {
  return inflight.has(serialize(key))
}

/** The last error of `key`, if its latest request failed. */
export function errorOf(key: Key): Error | null {
  return errors.get(serialize(key)) ?? null
}

/** Subscribes to sign-outs and denials (the cache generation changing). */
export function onGeneration(listener: () => void): () => void {
  generationListeners.add(listener)
  return () => generationListeners.delete(listener)
}

/** Drops in-flight polls' replies (navigation aborts them). */
export function abortPolls() {
  for (const [k, flight] of [...inflight]) {
    if (flight.poll) {
      flight.controller?.abort()
      epochs.set(k, epochOf(k) + 1)
      inflight.delete(k)
    }
  }
}
