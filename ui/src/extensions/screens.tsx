// Screens: an extension element that draws a resource's list body (index) or its record's Details
// tab (detail) from what the page already read. The host keeps the query, the reads, the dialogs and
// every check; the element gets one frozen snapshot at a time and commands bound to what it drew.
import { type ReactNode, useEffect, useRef, useState } from 'react'
import { ApiError, panelKey } from '../api/client'
import { ExactInteger, exactJson } from '../api/exact'
import { apiPath } from '../api/paths'
import type { ActionSchema, FileValue, JsonSchema, Page, RecordResponse, ResourceSchema, Row } from '../api/types'
import type * as Wire from '../api/wire.generated'
import { placedIn } from '../components/ActionModal'
import { Alert, Skeleton, Tabs } from '../components/ui'
import { fileUrl } from '../components/Value'
import { serverText, t } from '../i18n'
import { isRevoked, onRevoked, readSince, revokedAt, useGeneration } from '../lib/data'
import { cn, display, safeUrl } from '../lib/utils'
import type { ApiErrorBody, MoveResult, ScreenDetail, ScreenMove, ScreenPage, ScreenRecord, ScreenRow } from './abi'
import { type NativeCause, useBodyChoice } from './bodyChoice'
import { Mounted } from './ExtensionElement'
import { MOVE_REFUSED, openMove } from './modals'
import { useBroken } from './registry'

export type IndexScreenEntry = Wire.IndexScreenEntry
export type DetailScreenEntry = Wire.DetailScreenEntry

/** Which body a person chose for a list or a Details tab: the screen, or backroom's own. */
export type ScreenChoice = 'custom' | 'standard'

const memory = (actorId: string, slug: string, mode: 'index' | 'detail') => panelKey(`screen:${actorId}:${slug}:${mode}`)

/** The body this person last chose here in this tab (the screen when they chose none, or storage is unavailable). */
export function readScreenChoice(actorId: string, slug: string, mode: 'index' | 'detail'): ScreenChoice {
  try {
    return sessionStorage.getItem(memory(actorId, slug, mode)) === 'standard' ? 'standard' : 'custom'
  } catch {
    return 'custom'
  }
}

/** The person's choice, remembered for the tab's session; an automatic fallback is never remembered. */
export function useScreenChoice(actorId: string, slug: string, mode: 'index' | 'detail'): [ScreenChoice, (next: ScreenChoice) => void] {
  const key = memory(actorId, slug, mode)
  const [held, setHeld] = useState(() => ({ key, choice: readScreenChoice(actorId, slug, mode) }))
  // Another person, resource or mode under the same mount reads its own remembered choice.
  const current = held.key === key ? held : { key, choice: readScreenChoice(actorId, slug, mode) }
  if (current !== held) setHeld(current)
  const choice = current.choice
  const choose = (next: ScreenChoice) => {
    setHeld({ key, choice: next })
    try {
      if (next === 'standard') sessionStorage.setItem(memory(actorId, slug, mode), 'standard')
      else sessionStorage.removeItem(memory(actorId, slug, mode))
    } catch {
      // Storage refused (a private window, blocked site data): the choice holds for this mount.
    }
  }
  return [choice, choose]
}

/**
 * The switch between a screen and backroom's own body. Its custom option is off while the screen
 * can't show (`blocked`: why, and what to do about it) or its module broke.
 */
export function ScreenToggle({ tag, label, standard, value, blocked, onChange }: {
  tag: string
  label: string
  standard: string
  value: ScreenChoice
  blocked?: ReactNode
  onChange: (next: ScreenChoice) => void
}) {
  const broken = useBroken(tag)
  const off = Boolean(blocked) || broken
  return (
    <div data-screen-toggle className="flex flex-wrap items-center gap-2">
      <Tabs
        label={t('screen.choice')}
        value={off ? 'standard' : value}
        onChange={onChange}
        options={[
          { value: 'custom', label, disabled: off },
          { value: 'standard', label: standard },
        ]}
      />
      {broken ? <span className="text-xs text-muted-foreground">{t('screen.unavailable')}</span> : blocked}
    </div>
  )
}

/** An error as a screen gets it: the reply's code and message (and its field problems), or a network failure. */
export function screenError(error: unknown): ApiErrorBody {
  if (error instanceof ApiError && error.status > 0) {
    const { code, message, fields } = error.body
    return Object.freeze(fields ? { code, message, fields: Object.freeze({ ...fields }) } : { code, message })
  }
  return Object.freeze({ code: 'network_error', message: error instanceof Error ? error.message : String(error) })
}

/** A frozen copy of a read value: an exact integer stays one, arrays and objects are copied. */
export function frozenData(value: unknown): unknown {
  if (value instanceof ExactInteger) return Object.freeze(new ExactInteger(value.digits))
  if (Array.isArray(value)) return Object.freeze(value.map(frozenData))
  if (value !== null && typeof value === 'object') return Object.freeze(Object.fromEntries(Object.entries(value).map(([key, item]) => [key, frozenData(item)])))
  return value
}

/** The relation titles of `value`'s keys under `field`, as text. */
export function labelsOf(labels: Record<string, Record<string, unknown>> | undefined, field: string, value: unknown): Readonly<Record<string, string>> | null {
  const known = labels?.[field]
  if (!known || value === null || value === undefined) return null
  const keys = (Array.isArray(value) ? value : [value]).map((key) => display(key))
  const out: Record<string, string> = {}
  for (const key of keys) if (key in known && known[key] !== null && known[key] !== undefined) out[key] = display(known[key])
  return Object.keys(out).length ? Object.freeze(out) : null
}

/** The actions a screen offers as moves on `place`: the resource's own, in manifest order. */
export const movable = (resource: ResourceSchema, place: 'row' | 'detail', view?: string | null): ActionSchema[] => resource.actions.filter((action) => !action.builtin && placedIn(action, place, view))
/** A field's link as a screen may follow it: an external one only to an `http`/`https` URL, as the standard page draws it. */
const followable = (link: { href: string; external?: boolean } | undefined) => Boolean(link && (!link.external || safeUrl(link.href)))

/** Whether the manifest as it is now still places action `name` there. */
const offeredBy = (resource: ResourceSchema, place: 'row' | 'detail', name: string, view?: string | null) => movable(resource, place, view).some((action) => action.name === name)

/** What a move checks before its dialog opens; `null` lets it open. */
type MoveCheck = () => MoveResult | null

/**
 * A frozen move: its refusal localized, and `run()` that checks, then opens the action's dialog.
 * The move stays tracked (so the snapshot moving on ends it) until `open` says it is over: its
 * dialog can outlive its result, a revealed secret on screen after `done`.
 */
export function screenMove(action: ActionSchema, refusal: string | null, check: MoveCheck, open: (signal: AbortSignal, ended: () => void) => Promise<MoveResult>, track: (controller: AbortController | null, previous?: AbortController) => void): ScreenMove {
  const run = async (): Promise<MoveResult> => {
    const refused = check()
    if (refused) return refused
    const controller = new AbortController()
    track(controller)
    let over = false
    const ended = () => {
      if (over) return
      over = true
      track(null, controller)
    }
    try {
      return await open(controller.signal, ended)
    } catch (error) {
      ended()
      throw error
    }
  }
  return Object.freeze({ action: action.name, label: action.label, refusal: refusal === null ? null : serverText(refusal), run })
}

/** A body's element, hidden while pending, under its skeleton once that is due. */
export function ScreenFrame({ mode, choice, children }: { mode: 'index' | 'detail'; choice: { state: string; attached: boolean; placeholder: boolean }; children: ReactNode }) {
  const custom = choice.state === 'custom'
  return (
    <div data-screen={mode} data-body={choice.state} className={cn('relative', !custom && 'min-h-24')}>
      {choice.attached && (
        <div inert={!custom || undefined} aria-hidden={!custom || undefined} className={custom ? undefined : 'invisible'}>
          {children}
        </div>
      )}
      {choice.state === 'pending' && choice.placeholder && <Skeleton className="absolute inset-0 rounded-md" />}
    </div>
  )
}

// ── Index ────────────────────────────────────────────────────────────────────────────────────────

export interface IndexScreenHostProps {
  view?: string | null
  resource: ResourceSchema
  screen: IndexScreenEntry
  /** The list's reply for the current query, or the previous query's while it loads. */
  result: Page | null
  state: ScreenPage['state']
  error: Error | null
  /** The current query's turn: commands drawn under another turn answer `stale`, even for the same query string. */
  epoch: string
  /** The turn `result`'s rows were read under: `epoch`, or the previous turn's while the next query loads. */
  rowsEpoch: string
  reload: () => void
  readOnly: boolean
  /** The element gave way (never for the person's own switch, which unmounts it). */
  onNative: (cause: NativeCause) => void
}

/** An index screen, mounted again for each data generation: a new sign-in retires its commands. */
export function IndexScreenHost(props: IndexScreenHostProps) {
  const generation = useGeneration()
  return <IndexBody key={generation} {...props} />
}

interface Drawn {
  key: string
  row: ScreenRow
}

const EMPTY_ROWS: readonly ScreenRow[] = Object.freeze([])

function IndexBody({ resource, view, screen, result, state, error, epoch, rowsEpoch, reload, readOnly, onNative }: IndexScreenHostProps) {
  const slug = resource.slug
  const choice = useBodyChoice(screen.tag, { start: 'pending', notice: `the index screen \`${screen.tag}\` of \`${slug}\` gave way to the table`, load: true, onNative })
  // What the commands check against, as of the latest render.
  const now = useRef({ epoch, result, state, readOnly, reload, resource, view })
  now.current = { epoch, result, state, readOnly, reload, resource, view }
  // Each open move's dialog, by row and query: it ends `stale` when either moves on.
  const open = useRef(new Map<AbortController, { id: string; epoch: string }>())
  useEffect(() => {
    for (const [controller, move] of open.current) if (move.epoch !== epoch) controller.abort()
  }, [epoch])
  useEffect(
    () =>
      onRevoked((identity) => {
        for (const [controller, move] of open.current) if (identity === `record:${slug}:${move.id}`) controller.abort()
      }),
    [slug],
  )
  useEffect(() => () => {
    for (const controller of open.current.keys()) controller.abort()
  }, [])

  // Rows keep their object within the query they were read under while nothing in them changed:
  // the previous query's rows, kept while the next loads, stay its rows, with its moves.
  const drawn = useRef<{ epoch: string; rows: Map<string, Drawn> }>({ epoch: rowsEpoch, rows: new Map() })
  if (drawn.current.epoch !== rowsEpoch) drawn.current = { epoch: rowsEpoch, rows: new Map() }
  const fields = screen.fields
  const moves = movable(resource, 'row', view)
  const rowOf = (data: Row): ScreenRow | null => {
    const id = String(data[resource.id_field])
    const identity = `record:${slug}:${id}`
    // Hidden only while the reply predates the record's last revocation: a list read since then
    // shows the row again (a list reply never clears the revocation for the rest of the app).
    if (!readSince(result, identity)) return null
    // A row drawn before a revocation keeps that revocation's mark: its moves stay stale for good.
    const revokedWhen = revokedAt(identity)
    const version = result?.versions?.[id] ?? null
    const offered = result?.row_actions?.[id] ?? {}
    const values: Record<string, unknown> = {}
    const labels: Record<string, Readonly<Record<string, string>>> = {}
    for (const name of fields) {
      if (!(name in data)) continue
      values[name] = frozenData(data[name])
      const titles = labelsOf(result?.labels, name, data[name])
      if (titles) labels[name] = titles
    }
    const fieldLinks = result?.links?.[id] ?? {}
    const links = Object.fromEntries(fields.filter((name) => followable(fieldLinks[name])).map((name) => [name, Object.freeze({ ...fieldLinks[name] })]))
    const tone = result?.tones?.[id]
    const truncated = (result?.truncated?.[id] ?? []).filter((name) => fields.includes(name))
    const offers = moves.filter((action) => action.name in offered && !(offered[action.name] !== null && action.hide_when_refused))
    const key = exactJson([values, labels, links, tone ?? null, truncated, version, revokedWhen, offers.map((action) => [action.name, action.label, offered[action.name]])])
    const kept = drawn.current.rows.get(id)
    if (kept?.key === key) return kept.row
    const title = resource.title_field ? display(data[resource.title_field]) : ''
    const drawnEpoch = rowsEpoch
    const row: Record<string, unknown> = {
      id,
      values: Object.freeze(values),
      labels: Object.freeze(labels),
      moves: Object.freeze(
        offers.map((action) =>
          screenMove(
            action,
            offered[action.name] ?? null,
            () => {
              const latest = now.current
              const held = latest.result?.data.some((candidate) => String(candidate[resource.id_field]) === id)
              if (!choice.alive() || latest.epoch !== drawnEpoch || revokedAt(identity) !== revokedWhen || !readSince(latest.result, identity) || latest.state !== 'ready' || !held || (version !== null && latest.result?.versions?.[id] !== version)) return MOVE_REFUSED.stale
              const entry = latest.result?.row_actions?.[id]
              if (version === null || !entry || !(action.name in entry) || entry[action.name] !== null || !offeredBy(latest.resource, 'row', action.name, latest.view)) return MOVE_REFUSED.unavailable
              if (latest.readOnly) return MOVE_REFUSED.read_only
              return null
            },
            (lifetime, ended) => openMove({ resource: slug, action: action.name, id, title: title || `#${id}`, version: version!, reload: () => void (choice.alive() && now.current.reload()), lifetime, ended }),
            (controller, previous) => {
              if (controller) open.current.set(controller, { id, epoch: drawnEpoch })
              else if (previous) open.current.delete(previous)
            },
          ),
        ),
      ),
    }
    if (Object.keys(links).length) row.links = Object.freeze(links)
    if (tone) row.tone = Object.freeze({ tone: tone.tone, label: tone.label })
    if (truncated.length) row.truncated = Object.freeze(truncated)
    const built = Object.freeze(row) as unknown as ScreenRow
    drawn.current.rows.set(id, { key, row: built })
    return built
  }
  const rows = state === 'error' || !result ? EMPTY_ROWS : (result.data.map(rowOf).filter(Boolean) as ScreenRow[])

  // One frozen page per change: rows, state and error always agree.
  const published = useRef<{ parts: unknown[]; page: ScreenPage } | null>(null)
  const errorBody = state === 'error' && error ? screenError(error) : null
  // The descriptor's fields too: a manifest reload can change them under the same reply, and an
  // empty page has no row to change with them.
  const parts = [state, errorBody ? exactJson(errorBody) : null, result?.page ?? 1, Boolean(result?.has_more), exactJson(fields), ...rows]
  if (!published.current || published.current.parts.length !== parts.length || published.current.parts.some((part, index) => !Object.is(part, parts[index]))) {
    published.current = {
      parts,
      page: Object.freeze({
        rows: Object.freeze(rows),
        state,
        error: errorBody,
        count: rows.length,
        page: result?.page ?? 1,
        hasMore: Boolean(result?.has_more),
        fields: Object.freeze([...fields]),
      }),
    }
  }
  // A screen that gave way or unmounted reads nothing: its element may have kept `refresh`.
  const refresh = useRef(() => void (choice.alive() && now.current.reload())).current

  return (
    <ScreenFrame mode="index" choice={choice}>
      <Mounted
        tag={screen.tag}
        fallback={null}
        props={{ page: published.current.page, refresh, ready: choice.ready, decline: choice.decline }}
        context={{ resource: slug, mode: 'index', recordId: null, readOnly }}
        onFailed={() => choice.toNative('the element failed', 'broken')}
      />
    </ScreenFrame>
  )
}

// ── Detail ───────────────────────────────────────────────────────────────────────────────────────

export interface DetailScreenHostProps {
  resource: ResourceSchema
  screen: DetailScreenEntry
  id: string
  /** The record page's read, as it holds it. */
  record: RecordResponse
  /** The last read's failure: a re-read that failed while the earlier record is still held. */
  error: Error | null
  /** The fields the standard record page shows this viewer on this record, on any tab. */
  shown: JsonSchema[]
  title: string
  reload: () => void
  readOnly: boolean
  onNative: (cause: NativeCause) => void
}

/** A detail screen, mounted again for each data generation. */
export function DetailScreenHost(props: DetailScreenHostProps) {
  const generation = useGeneration()
  return <DetailBody key={generation} {...props} />
}

/** One published snapshot and what its commands and file helper check against. */
interface Snapshot {
  from: RecordResponse
  failed: Error | null
  revoked: boolean
  shape: string
  detail: ScreenDetail
}

function DetailBody({ resource, screen, id, record, error, shown, title, reload, readOnly, onNative }: DetailScreenHostProps) {
  const slug = resource.slug
  const identity = `record:${slug}:${id}`
  const choice = useBodyChoice(screen.tag, { start: 'pending', notice: `the detail screen \`${screen.tag}\` of \`${slug}\` gave way to the standard page`, load: true, onNative })
  const now = useRef({ record, error, readOnly, reload, title, resource })
  now.current = { record, error, readOnly, reload, title, resource }
  const [revoked, setRevoked] = useState(() => isRevoked(identity))
  const open = useRef(new Set<AbortController>())
  useEffect(
    () =>
      onRevoked((gone) => {
        if (gone !== identity) return
        setRevoked(true)
        for (const controller of open.current) controller.abort()
      }),
    [identity],
  )
  useEffect(() => () => {
    for (const controller of open.current) controller.abort()
  }, [])

  // A new snapshot for each read, failure or revocation; publishing one retires every earlier one.
  const published = useRef<Snapshot | null>(null)
  const last = published.current
  // What the manifest lets this record show: a reload that drops a field or an action under the
  // same record publishes a snapshot without it.
  const shape = exactJson([shown.map((field) => [field['x-admin']?.name, field['x-admin']?.kind]), movable(resource, 'detail').map((action) => [action.name, action.label, Boolean(action.hide_when_refused)])])
  if (!last || last.from !== record || last.failed !== error || last.revoked !== revoked || last.shape !== shape) {
    const snapshot = { from: record, failed: error, revoked, shape } as Snapshot
    const current = () => published.current === snapshot && choice.alive() && !isRevoked(identity)
    // Errors first: a failed read or a revoked record draws no record, even though one is held.
    const errorBody = revoked ? Object.freeze({ code: 'unavailable', message: t('screen.unavailable') }) : error ? screenError(error) : null
    const drawn = errorBody ? null : detailRecord(resource, id, record, shown, choice.alive, now, open)
    const files = new Set(shown.filter((field) => field['x-admin']?.kind === 'file').map((field) => field['x-admin']!.name!))
    const fileUrlOf = (field: string, opts?: { download?: boolean }): string | null => {
      if (!current() || !drawn || !files.has(field)) return null
      const value = (drawn.values as Record<string, unknown>)[field]
      if (value === null || typeof value !== 'object' || 'upload' in value) return null
      return fileUrl({ base: apiPath.record(slug, id), trashed: false }, field, (value as FileValue).version ?? null, Boolean(opts?.download))
    }
    snapshot.detail = Object.freeze({ record: drawn, state: errorBody ? 'error' : 'ready', error: errorBody, fileUrl: fileUrlOf }) as ScreenDetail
    published.current = snapshot
  }
  const detail = published.current!.detail
  // A screen that gave way or unmounted reads nothing: its element may have kept `refresh`.
  const refresh = useRef(() => void (choice.alive() && now.current.reload())).current

  return (
    <>
      {detail.error && (
        <Alert className="mb-4" tone="critical" title={t('record.load_failed')}>
          {detail.error.message}
        </Alert>
      )}
      <ScreenFrame mode="detail" choice={choice}>
        <Mounted
          tag={screen.tag}
          fallback={null}
          props={{ detail, refresh, ready: choice.ready, decline: choice.decline }}
          context={{ resource: slug, mode: 'detail', recordId: id, readOnly }}
          onFailed={() => choice.toNative('the element failed', 'broken')}
        />
      </ScreenFrame>
    </>
  )
}

type DetailNow = { current: { record: RecordResponse; error: Error | null; readOnly: boolean; reload: () => void; title: string; resource: ResourceSchema } }

/** The record as a detail screen draws it: the fields the standard page shows, frozen, with its actions as moves. */
function detailRecord(resource: ResourceSchema, id: string, record: RecordResponse, shown: JsonSchema[], alive: () => boolean, now: DetailNow, open: { current: Set<AbortController> }): ScreenRecord {
  const slug = resource.slug
  const data = record.data
  // Inline rows arrive beside the record's data, not in it: only a scalar value needs to be there.
  const visible = shown.map((field) => field['x-admin']!.name!)
  const names = visible.filter((name) => Object.hasOwn(data, name))
  const values: Record<string, unknown> = {}
  const labels: Record<string, Readonly<Record<string, string>>> = {}
  const links: Record<string, unknown> = {}
  const inline: Record<string, unknown> = {}
  const fieldLinks = record.links?.[String(data[resource.id_field])] ?? {}
  for (const name of names) {
    values[name] = frozenData(data[name])
    const titles = labelsOf(record.labels, name, data[name])
    if (titles) labels[name] = titles
    if (followable(fieldLinks[name])) links[name] = Object.freeze({ ...fieldLinks[name] })
  }
  for (const name of visible) {
    const set = record.inline?.[name]
    if (set) {
      inline[name] = Object.freeze({
        rows: frozenData(set.rows),
        labels: Object.freeze(Object.fromEntries(Object.entries(set.labels ?? {}).map(([field, keys]) => [field, Object.freeze(Object.fromEntries(Object.entries(keys).map(([key, label]) => [key, display(label)])))]))),
        locked: Boolean(set.locked),
      })
    }
  }
  const version = record.version
  const offered = record.actions ?? {}
  const moves = movable(resource, 'detail').filter((action) => action.name in offered && !(offered[action.name] !== null && action.hide_when_refused))
  return Object.freeze({
    id,
    values: Object.freeze(values),
    labels: Object.freeze(labels),
    links: Object.freeze(links),
    inline: Object.freeze(inline),
    truncated: Object.freeze((record.truncated ?? []).filter((name) => names.includes(name))),
    pending: record.pending?.data.length ?? 0,
    actions: Object.freeze(
      moves.map((action) =>
        screenMove(
          action,
          offered[action.name] ?? null,
          () => {
            const latest = now.current
            // Drawn under another version, or the record is gone or failed to read: stale.
            if (!alive() || latest.error || isRevoked(`record:${slug}:${id}`) || latest.record.version !== version) return MOVE_REFUSED.stale
            const entry = latest.record.actions ?? {}
            if (!(action.name in entry) || entry[action.name] !== null || !offeredBy(latest.resource, 'detail', action.name)) return MOVE_REFUSED.unavailable
            if (latest.readOnly) return MOVE_REFUSED.read_only
            return null
          },
          (lifetime, ended) => openMove({ resource: slug, action: action.name, id, title: now.current.title, version, reload: () => void (alive() && now.current.reload()), lifetime, ended }),
          (controller, previous) => {
            if (controller) open.current.add(controller)
            else if (previous) open.current.delete(previous)
          },
        ),
      ),
    ),
  }) as unknown as ScreenRecord
}
