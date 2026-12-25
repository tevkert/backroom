import type { ApiError } from '../api/client'
import type { ActionOutcome, Manifest, ResourceSchema } from '../api/types'
import type { RunEnd } from '../components/ActionModal'
import { openPeek } from '../components/RecordPeek'
import { appText } from '../i18n'
import { onIdentityReset } from '../lib/data'
import { pageEntries, type ResolvedAction, resolveActions } from '../lib/pageOwner'
import type { BackroomHostV1, CreatedRecord, MoveResult, RecordModalOptions, RunActionOptions } from './abi'
import { HostError, type HostScope } from './host'

/** What `host.runAction` resolves: the reply without its secret. */
export type HostOutcome = Omit<ActionOutcome, 'reveal'>

/**
 * The action `resource.action` as this viewer's manifest holds it: a page's header or
 * actions-section entry first (its schema comes with it, so a `page.<id>` action and one on a
 * resource the viewer can't list resolve as on that page), then the resource's own actions.
 */
export function findAction(manifest: Manifest | null, resource: string, action: string): ResolvedAction | null {
  if (!manifest) return null
  const listed = (manifest.pages ?? []).flatMap(pageEntries).filter((entry) => entry.resource === resource && entry.action === action && entry.schema)
  return resolveActions(manifest, [...listed, { resource, action }])[0] ?? null
}

/** `slug` when the viewer may create its records. */
export function creatable(manifest: Manifest | null, slug: string): ResourceSchema | null {
  const target = manifest?.resources.find((candidate) => candidate.slug === slug)
  return target?.abilities.create ? target : null
}

/** `slug` when the viewer may open its records. */
function peekable(manifest: Manifest | null, slug: string): ResourceSchema | null {
  const target = manifest?.resources.find((candidate) => candidate.slug === slug)
  return target?.abilities.get ? target : null
}

/** Why a dialog ended other than the person closing it: its action left the manifest, or what it was opened for moved on. */
export type EndReason = 'gone' | 'stale'

interface Common {
  /** Ends the request: closes what it opened and resolves `null` unless it already resolved. */
  end(reason?: EndReason): void
}
/** An extension-opened dialog or sheet: one at a time. */
export type ModalEntry = Common &
  (
    | {
        kind: 'action'
        key: number
        resource: string
        action: string
        ids: string[]
        defaults?: Record<string, unknown>
        page: string | null
        settle(outcome: HostOutcome): void
        /** A screen's move: the target's title, and the version it was drawn with. */
        titles?: string[]
        versions?: Record<string, string>
        fail?(error: ApiError | null, phase: 'review' | 'run'): void
        /** A screen's move: each run's own end (a run goes on after the dialog closes). */
        run?(): (end: RunEnd) => void
        /** A screen's move ended `stale` or `gone`: its run's late reply stays silent. */
        retired?(): boolean
      }
    | { kind: 'create'; key: number; resource: string; defaults?: Record<string, unknown>; settle(created: { id: string; label: string } | null): void }
    | { kind: 'peek' }
  )

let manifest: Manifest | null = null
let slot: ModalEntry | null = null
let keys = 0
const listeners = new Set<() => void>()
const set = (next: ModalEntry | null) => {
  slot = next
  for (const listener of listeners) listener()
}

export const subscribe = (listener: () => void) => {
  listeners.add(listener)
  return () => listeners.delete(listener)
}
export const snapshot = () => slot

/** `ExtensionModals` keeps the manifest a host call resolves against. */
export function setModalManifest(next: Manifest | null) {
  manifest = next
}

// The identity resets: whatever an extension opened closes.
onIdentityReset(() => slot?.end('stale'))

type Make<T> = (end: () => void, settle: (value: T | null) => void) => ModalEntry

/**
 * Takes the slot for an entry `make` builds, or refuses (`busy`). The promise resolves what the
 * entry settles, or `null` when it ends first (closed, the caller unmounted, the identity reset).
 */
function claim<T>(lifetime: AbortSignal, make: Make<T>): Promise<T | null> {
  if (slot) return Promise.reject(new HostError('busy'))
  if (lifetime.aborted) return Promise.resolve(null)
  return new Promise((resolve) => {
    let settled = false
    const settle = (value: T | null) => {
      if (settled) return
      settled = true
      resolve(value)
    }
    // The entry's own `end` (a peek closes its sheet first).
    const abort = () => entry.end('stale')
    const end = () => {
      lifetime.removeEventListener('abort', abort)
      if (slot === entry) set(null)
      settle(null)
    }
    const entry = make(end, settle)
    lifetime.addEventListener('abort', abort, { once: true })
    set(entry)
  })
}

const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null && !Array.isArray(value)
const unavailable = () => Promise.reject(new HostError('unavailable'))

/** `host.runAction` and `host.openRecordModal`, on `host` for the mount `scope`. */
export function modalMembers({ lifetime, page }: HostScope): Pick<BackroomHostV1, 'runAction' | 'openRecordModal'> {
  const runAction = (opts: RunActionOptions): Promise<HostOutcome | null> => {
    const resource = opts?.resource
    const action = opts?.action
    if (typeof resource !== 'string' || typeof action !== 'string' || !findAction(manifest, resource, action)) return unavailable()
    const ids = Array.isArray(opts.ids) ? opts.ids.map(String) : []
    // One object per call: the form resets whenever its `initial` changes identity.
    const defaults = isRecord(opts.defaults) ? { ...opts.defaults } : undefined
    return claim<HostOutcome>(lifetime, (end, settle) => ({ kind: 'action', key: ++keys, resource, action, ids, defaults, page: page ?? null, end, settle }))
  }
  const openRecordModal = (opts: RecordModalOptions): Promise<CreatedRecord | null> => {
    const resource = opts?.resource
    if (typeof resource !== 'string') return unavailable()
    if (opts.mode === 'create') {
      if (!creatable(manifest, resource)) return unavailable()
      const defaults = isRecord(opts.defaults) ? { ...opts.defaults } : undefined
      return claim<{ id: string; label: string }>(lifetime, (end, settle) => ({ kind: 'create', key: ++keys, resource, defaults, end, settle }))
    }
    if (opts.mode === 'peek') {
      const target = peekable(manifest, resource)
      const id = typeof opts.id === 'number' ? String(opts.id) : opts.id
      if (!target || typeof id !== 'string' || id === '') return unavailable()
      const title = typeof opts.title === 'string' && opts.title.trim() ? opts.title : `${appText((target.english ?? target).label)} ${id}`
      return claim<never>(lifetime, (end) => {
        const sheet = openPeek(resource, id, title)
        // The sheet closing (closed, a navigation, a new peek) frees the slot.
        void sheet.closed.then(end)
        return {
          kind: 'peek',
          end: () => {
            sheet.close()
            end()
          },
        }
      })
    }
    return unavailable()
  }
  return { runAction, openRecordModal }
}

const REFUSED = {
  stale: Object.freeze({ kind: 'refused', code: 'stale' }),
  unavailable: Object.freeze({ kind: 'refused', code: 'unavailable' }),
  read_only: Object.freeze({ kind: 'refused', code: 'read_only' }),
  busy: Object.freeze({ kind: 'refused', code: 'busy' }),
} as const satisfies Record<string, MoveResult>
export { REFUSED as MOVE_REFUSED }
const CANCELLED: MoveResult = Object.freeze({ kind: 'cancelled' })

/** A screen's move: one action on one row or record, under the version the screen drew. */
export interface MoveRequest {
  resource: string
  action: string
  id: string
  /** The target's title, which the dialog names. */
  title: string
  version: string
  /** Reads the list or the record again: at once after a stale refusal, on close after a failed run. */
  reload: () => void
  /** Aborts when the move's snapshot is no longer current: the dialog ends `stale`. */
  lifetime: AbortSignal
  /**
   * Called once the move is over: it resolved and its dialog is gone. A dialog can outlive the
   * result (a revealed secret stays on screen after `done`), and the result the dialog (a run
   * still in flight when the person closed it).
   */
  ended?: () => void
}

/**
 * Opens the action's dialog for a move, or refuses (`busy`, `stale`). Resolves once: `done` with
 * the outcome (never its secret); else, as it ends, `unavailable` when the action left the
 * manifest, `stale` when its snapshot moved on, else the failure the dialog last showed, else
 * `cancelled`. Closed while a run is in flight, it resolves as that run ends (and reads again if
 * it failed, since the write may have landed). Once resolved, nothing the dialog reports later
 * counts.
 */
export function openMove({ resource, action, id, title, version, reload, lifetime, ended }: MoveRequest): Promise<MoveResult> {
  if (slot || lifetime.aborted) {
    ended?.()
    return Promise.resolve(slot ? REFUSED.busy : REFUSED.stale)
  }
  return new Promise((resolve) => {
    let settled = false
    let failed: MoveResult | null = null
    let reloadOnClose = false
    // Runs in flight: each reports its own end, whichever run of the action is the newest.
    let inFlight = 0
    // Closed by the person while a run was in flight: the run's end decides the result.
    let closedRunning = false
    let gone = false
    let retired = false
    const over = () => {
      if (settled && gone) {
        lifetime.removeEventListener('abort', abort)
        ended?.()
      }
    }
    const finish = (result: MoveResult) => {
      if (settled) return
      settled = true
      resolve(result)
      over()
    }
    const closed = () => finish(failed ?? CANCELLED)
    const abort = () => entry.end('stale')
    const entry: ModalEntry & { kind: 'action' } = {
      kind: 'action',
      key: ++keys,
      resource,
      action,
      ids: [id],
      titles: [title],
      versions: { [id]: version },
      page: null,
      settle: (outcome) => {
        if (settled) return
        // A run that succeeded after one that failed already read again: closing reads nothing.
        failed = null
        reloadOnClose = false
        finish(Object.freeze({ kind: 'done', outcome: Object.freeze({ ...outcome }) }))
      },
      fail: (error, phase) => {
        if (settled) return
        if (!error) {
          failed = null
          return
        }
        if (error.status === 409 && error.body.code === 'stale_context') {
          failed = REFUSED.stale
          reload()
        } else if (error.status === 403 && error.body.key === 'impersonation.read_only') failed = REFUSED.read_only
        else if (error.status === 403 || error.status === 404) failed = REFUSED.unavailable
        else failed = Object.freeze({ kind: 'failed', code: 'failed', message: error.message })
        // A run that failed may still have written (a timeout, a lost reply): read again on close,
        // or now when the dialog already closed.
        if (phase === 'run' && failed.kind === 'failed') {
          if (closedRunning) reload()
          else reloadOnClose = true
        }
      },
      run: () => {
        inFlight++
        let heard = false
        return (end) => {
          if (heard) return
          heard = true
          inFlight--
          if (end && 'outcome' in end) entry.settle(end.outcome)
          else if (end) entry.fail?.(end.error, 'run')
          if (closedRunning && inFlight === 0) closed()
        }
      },
      retired: () => retired,
      end: (reason) => {
        if (slot === entry) set(null)
        gone = true
        if (reason) retired = true
        if (!reason && inFlight > 0 && !settled) {
          // The run goes on: the snapshot moving on still ends the move `stale` meanwhile.
          closedRunning = true
          return
        }
        // Only the person's close reads again: a dialog ended `stale` or `gone` leaves a page that
        // already moved on, and reading it again would only repeat that read.
        if (reloadOnClose && !reason && !settled) reload()
        if (reason === 'gone') finish(REFUSED.unavailable)
        else if (reason === 'stale') finish(REFUSED.stale)
        else closed()
        over()
      },
    }
    lifetime.addEventListener('abort', abort, { once: true })
    set(entry)
  })
}
