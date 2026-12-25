import { useEffect } from 'react'
import { ApiError } from '../api/client'
import { currentGeneration, errorOf, identityChangeCount, inFlight, isRevoked, keyIdentities, load, onGeneration, serialize } from './data'
import type { Key } from './keys'

// Polling: one timer per page. Items due within the same 1 s window are fetched in the
// same tick (at most four at a time), intervals are jittered ±10 %, an item whose previous poll or
// load is in flight is skipped, and the timer waits while the tab is hidden or offline. Polls are
// silent: no placeholders, stale dimming, or progress bar.

const WINDOW_MS = 1000
const CONCURRENCY = 4
const MAX_BACKOFF_MS = 5 * 60_000
export const MIN_POLL_SECONDS = 5
/** A live run's page may poll faster; every other key keeps `MIN_POLL_SECONDS`. */
export const RUN_POLL_SECONDS = 2
const floorOf = (key: Key) => (key[0] === 'run' ? RUN_POLL_SECONDS : MIN_POLL_SECONDS)

interface Item {
  key: Key
  url: string
  interval: number
  due: number
  failures: number
  stopped: boolean
  owners: number
}

const items = new Map<string, Item>()
let timer: ReturnType<typeof setTimeout> | undefined
let generation = currentGeneration()
let identities = identityChangeCount()

const jitter = (ms: number) => ms * (0.9 + Math.random() * 0.2)
/** Whether the tab is hidden or offline, when no timer should read anything. */
export const paused = () => (typeof document !== 'undefined' && document.hidden) || (typeof navigator !== 'undefined' && navigator.onLine === false)

function schedule() {
  clearTimeout(timer)
  timer = undefined
  if (paused()) return
  const live = [...items.values()].filter((item) => !item.stopped)
  if (!live.length) return
  const next = Math.min(...live.map((item) => item.due))
  timer = setTimeout(tick, Math.max(0, next - Date.now()))
}

/** Polls waiting for a free slot, and how many are running: one limit for the whole scheduler. */
const queue: Item[] = []
let running = 0

function tick() {
  timer = undefined
  if (paused()) return
  if (generation !== currentGeneration()) {
    if (identities === identityChangeCount()) return stopAll()
    generation = currentGeneration()
    identities = identityChangeCount()
  }
  const now = Date.now()
  for (const item of items.values()) {
    if (item.stopped || item.due > now + WINDOW_MS) continue
    item.due = now + jitter(item.interval)
    if (!queue.includes(item)) queue.push(item)
  }
  schedule()
  dispatch()
}

/** Starts queued polls while fewer than four run; each is rechecked right before it goes out. */
function dispatch() {
  while (running < CONCURRENCY && queue.length) {
    // Hidden or offline: stop dispatching; the items stay due and resume when visible again.
    if (paused()) {
      for (const item of queue.splice(0)) item.due = Math.min(item.due, Date.now())
      return
    }
    const item = queue.shift()!
    // Still mounted (owned) and still wanted?
    if (item.stopped || items.get(serialize(item.key)) !== item || item.owners <= 0) continue
    running++
    void poll(item).finally(() => {
      running--
      dispatch()
      schedule()
    })
  }
}

async function poll(item: Item) {
  if (item.stopped) return
  if (keyIdentities(item.key).some(isRevoked)) {
    item.stopped = true
    return
  }
  // One poll at a time per item: skip while its previous poll or load is in flight.
  if (inFlight(item.key)) return
  await load(item.key, item.url, { poll: true })
  const error = errorOf(item.key)
  if (!error) {
    item.failures = 0
    return
  }
  if (error instanceof ApiError && (error.status === 401 || error.status === 403)) return stopAll()
  if (error instanceof ApiError && error.status === 404) {
    item.stopped = true
    return
  }
  item.failures++
  item.due = Date.now() + Math.min(item.interval * 2 ** item.failures, MAX_BACKOFF_MS)
}

function stopAll() {
  queue.splice(0)
  for (const item of items.values()) item.stopped = true
  clearTimeout(timer)
  timer = undefined
}

if (typeof document !== 'undefined') {
  // Becoming visible (or online) refreshes any overdue item at once.
  const resume = () => {
    if (paused()) return
    const now = Date.now()
    if ([...items.values()].some((item) => !item.stopped && item.due <= now)) void tick()
    else schedule()
  }
  document.addEventListener('visibilitychange', resume)
  window.addEventListener('online', resume)
  // Only a real sign-out or denial (a new generation) stops every poll.
  onGeneration(() => {
    if (generation === currentGeneration()) return
    generation = currentGeneration()
    // An identity change (a new manifest ETag) refetches what is mounted; polls keep running.
    // A sign-out or denial stops every poll.
    if (identityChangeCount() !== identities) {
      identities = identityChangeCount()
      return
    }
    stopAll()
  })
}

/** Polls `key` from `url` every `seconds` (at least 5, or 2 for a run) while mounted; `null` turns it off. */
export function usePoll(key: Key | null, url: string | null, seconds: number | null | undefined) {
  const k = key ? serialize(key) : ''
  useEffect(() => {
    if (!key || !url || !seconds || seconds < floorOf(key)) return
    let item = items.get(k)
    if (item) {
      item.owners++
      item.stopped = false
    } else {
      item = { key, url, interval: seconds * 1000, due: Date.now() + jitter(seconds * 1000), failures: 0, stopped: false, owners: 1 }
      items.set(k, item)
    }
    schedule()
    return () => {
      const held = items.get(k)
      if (held && --held.owners <= 0) items.delete(k)
      schedule()
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [k, url, seconds])
}
