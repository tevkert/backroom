import { ApiError, api, hostReply, noteWrite, panelKey, rawRequest, tokenMismatch } from '../api/client'
import type { ActorNames, Approval, AssistantEvent, AssistantManifest } from '../api/types'
import { APPROVALS_CHANGED } from '../components/Shell'
import { serverText, t } from '../i18n'
import { announce } from './announce'
import { decisionOf, NO_NAMES, type OneReply, onOutcome, outcomeOf, sendDecision, shownStatus, statusLabel } from './approvals'
import { currentGeneration, currentSession, invalidateWhere, onGeneration } from './data'

/** One line of the conversation. */
export type Entry =
  | { kind: 'prompt' | 'answer'; text: string }
  | { kind: 'call'; id: string; name: string; state: 'running' | 'done' | 'waiting' | 'refused' | 'lost'; message?: string; /** The request it made. */ request?: string; /** How that request ended without running, when nothing went wrong. */ ended?: string }
  | Request
  | { kind: 'notice'; tone: 'warning' | 'critical'; text: string }

/** A request the assistant made, and what the panel says of it since. */
export type Request = { kind: 'request' } & Omit<Extract<AssistantEvent, { type: 'approval' }>, 'type'> & {
  /** The request as the panel last answered it; none until it is read. */
  approval?: Approval
  actors?: ActorNames
  /** The panel has no such request for this person (any more). */
  missing?: boolean
  /** Whether the panel confirmed what the card shows since it came on screen; unset while it is asked. */
  check?: 'ok' | 'failed'
  /** How often its card has left the screen: what was asked before then confirms nothing after it. */
  left?: number
  /** The decision on its way. */
  deciding?: Choice
  /** Why the last decision didn't go through. */
  problem?: string
}
export type Choice = 'approve' | 'reject'

interface Conversation {
  entries: Entry[]
  running: boolean
}

/** The record or list the person is looking at. */
export interface Place {
  resource?: string | null
  record?: string | null
}

const PATH = '/assistant/messages'

/**
 * The conversation: this tab's alone, kept in the assistant's own part of the bundle. It outlives the
 * closed drawer and a change of page, never a reload, a sign-out or another identity.
 */
let conversation: Conversation = { entries: [], running: false }
/** The answer being read; `null` when none is, so a late event of a stopped one finds itself alone. */
let reading: AbortController | null = null
const listeners = new Set<() => void>()

export const current = () => conversation
export function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => void listeners.delete(listener)
}

function set(entries: Entry[], running = conversation.running) {
  conversation = { entries, running }
  listeners.forEach((listener) => listener())
}
const add = (entry: Entry) => set([...conversation.entries, entry])

/** Forgets the conversation, and ends an answer that is still coming. */
export function forget() {
  reading?.abort()
  reading = null
  turns.clear()
  set([], false)
}

let session = currentSession()
/** Says that an answer was cut off by a change of the panel. */
let cut: Entry | null = null
onGeneration(() => {
  // The same person hears of it: the answer may have changed something, and asked again it would
  // change it twice. It is the one line that a further change leaves.
  const alone = conversation.entries.length === 1 && conversation.entries[0] === cut
  const same = session === currentSession()
  const tell = same && (reading !== null || alone)
  session = currentSession()
  forget()
  if (!tell) return
  add((cut = { kind: 'notice', tone: 'critical', text: t('assistant.cut_off') }))
  // Everything else on the page is read again by the change itself.
  queueMicrotask(() => window.dispatchEvent(new Event(APPROVALS_CHANGED)))
})

/** Ends the answer that is coming. What it already did stays. */
export function stop() {
  if (!reading) return
  reading.abort()
  finish({ kind: 'notice', tone: 'warning', text: t('assistant.stopped_by_you') })
}

/**
 * The answer is over, with `notice` below it when it ended early. It may then have changed something
 * nobody told, as a call still open may have.
 */
function finish(...notice: Entry[]) {
  const lost = notice.length > 0 || conversation.entries.some((entry) => entry.kind === 'call' && entry.state === 'running')
  reading = null
  set([...conversation.entries.map((entry) => (entry.kind === 'call' && entry.state === 'running' ? { ...entry, state: 'lost' as const } : entry)), ...notice], false)
  if (lost) reread()
}

const requestOf = (id: string) => conversation.entries.find((entry): entry is Request => entry.kind === 'request' && entry.approval_id === id)
const patch = (id: string, change: Partial<Request>) => set(conversation.entries.map((entry) => (entry.kind === 'request' && entry.approval_id === id ? { ...entry, ...change } : entry)))

/** Whether nobody will decide the request any more. */
export const settled = ({ approval }: Request) => approval !== undefined && approval.status !== 'pending'

/** The last thing asked or told about each request: whatever began before it has nothing to add. */
const turns = new Map<string, number>()
let turn = 0
function begin(id: string) {
  const mine = ++turn
  turns.set(id, mine)
  return () => turns.get(id) === mine
}

/** Takes what the panel says of request `id` into the conversation, and onto the call that made it. */
function learn(id: string, said: Approval, names: ActorNames = NO_NAMES) {
  if (!requestOf(id)) return
  // A replica that lags behind still says a decided request waits.
  const { approval, actors } = (said.status === 'pending' && outcomeOf(id)) || { approval: said, actors: names }
  patch(id, { approval, actors, missing: false })
  if (approval.status === 'pending') return
  const { status } = approval
  const state = status === 'executed' || status === 'approved' ? 'done' : 'refused'
  // The panel refused nothing when a person said no, or nobody answered in time.
  const ended = status === 'rejected' && approval.decision_kind !== 'refused'
    ? approval.confirm_by_id ? t('assistant.request_declined') : statusLabel(status)
    : status === 'withdrawn' || status === 'expired' ? statusLabel(status) : undefined
  set(conversation.entries.map((entry) => (entry.kind === 'call' && entry.request === id ? { ...entry, state, ended } : entry)))
}

// Decided here or on the Approvals page, with the drawer open or closed.
onOutcome(({ approval, actors }) => {
  begin(approval.id)
  learn(approval.id, approval, actors)
})

/** The card of request `id` left the screen: what it said is confirmed anew before it is decided there. */
export function uncheck(id: string) {
  const known = requestOf(id)
  if (known) patch(id, { check: undefined, left: (known.left ?? 0) + 1 })
}

/** Reads request `id` for its card; `retry`: the person asked for it, so what went wrong before is over. */
export async function readRequest(id: string, signal: AbortSignal, retry = false) {
  const started = currentGeneration()
  const latest = begin(id)
  const live = () => !signal.aborted && started === currentGeneration() && latest()
  if (retry) patch(id, { check: undefined, problem: undefined })
  try {
    const { data, actors } = await api.get<OneReply>(`/approvals/${encodeURIComponent(id)}`, signal)
    if (!live()) return
    learn(id, data, actors)
    patch(id, { check: 'ok' })
  } catch (reason) {
    if (live()) patch(id, reason instanceof ApiError && reason.status === 404 ? { approval: undefined, missing: true } : { check: 'failed' })
  }
}

/** Decides request `id`, once, if the panel says this person may. */
export async function decide(id: string, choice: Choice) {
  const known = requestOf(id)
  if (!known?.approval || known.deciding || known.check !== 'ok' || shownStatus(known.approval) !== 'pending' || !decisionOf(known.approval).can_decide) return
  const started = currentGeneration()
  begin(id)
  patch(id, { deciding: choice, problem: undefined })
  const decided = await sendDecision(id, choice)
  if (!decided) return
  const { after, actors, problem, failed } = decided
  const same = started === currentGeneration()
  // Read under other rights, the reply isn't this conversation's.
  if (same) {
    begin(id)
    if (after) learn(id, after, actors)
    const waits = !after || shownStatus(after) === 'pending'
    // A card that came back meanwhile asks for itself.
    const check = requestOf(id)?.left !== known.left ? undefined : after ? 'ok' : 'failed'
    patch(id, { deciding: undefined, check, problem: waits ? problem : undefined })
  }
  // One that succeeded is a write like any other, and has had everything read again.
  if (failed || !same) window.dispatchEvent(new Event(APPROVALS_CHANGED))
}

const cutOff = () => finish({ kind: 'notice', tone: 'critical', text: t('assistant.cut_off') })

/** Reads the panel's data again, as after any write whose reach isn't known. */
const reread = () => noteWrite('POST', PATH, undefined, undefined, currentGeneration())

/** What a person may let their assistant do, the least first. */
const MODES = ['read_only', 'standard', 'full'] as const
export type AssistantMode = (typeof MODES)[number]

/** The modes on offer: up to the panel's. */
export const modesOf = ({ max_mode }: AssistantManifest): AssistantMode[] => MODES.slice(0, MODES.findIndex((mode) => mode === max_mode) + 1)

const rank = (mode: string) => MODES.findIndex((one) => one === mode)

const modeKey = (actorId: string) => panelKey(`assistant:mode:${actorId}`)

/** The mode this person chose last in this browser; one that asks before what can't be undone until they choose, or when theirs is no longer on offer. */
export function readMode(actorId: string, limits: AssistantManifest): AssistantMode {
  const modes = modesOf(limits)
  let stored: string | null = null
  try {
    stored = localStorage.getItem(modeKey(actorId))
  } catch {
    // Storage is a convenience.
  }
  return modes.find((mode) => mode === stored) ?? (modes.includes('standard') ? 'standard' : modes[0])
}

export function writeMode(actorId: string, mode: AssistantMode) {
  try {
    localStorage.setItem(modeKey(actorId), mode)
  } catch {
    // The choice holds for this page.
  }
}

const length = (text: string) => [...text].length

/** Server-owned summary of a request card so the next prompt knows what was asked and decided. */
function requestNote(entry: Request): string {
  const approval = entry.approval
  const target = approval
    ? approval.target_ids.length === 1
      ? ` (#${approval.target_ids[0]})`
      : approval.target_count
        ? ` (${approval.target_count} records)`
        : ''
    : ''
  const status = approval ? shownStatus(approval) : 'pending'
  const state =
    status === 'executed' ? (entry.confirm ? 'confirmed and ran' : 'approved and ran') :
    status === 'approved' ? 'approved and queued' :
    status === 'rejected' ? (entry.confirm ? 'declined' : 'rejected') :
    status === 'pending' ? (entry.confirm ? 'waiting for confirmation' : 'waiting for approval') :
    status
  return `${entry.tool}${target}: ${state}`
}

/** The earlier turns a prompt goes with: the last ones that fit, as plain text, a prompt first. */
export function history(entries: Entry[], limits: AssistantManifest): { role: 'user' | 'assistant'; text: string }[] {
  const turns: { role: 'user' | 'assistant'; text: string }[] = []
  for (const entry of entries) {
    if (entry.kind !== 'prompt' && entry.kind !== 'answer' && entry.kind !== 'request') continue
    const role = entry.kind === 'prompt' ? 'user' : 'assistant'
    const text = entry.kind === 'request' ? requestNote(entry) : entry.text
    const last = turns.at(-1)
    if (role === 'assistant' && last?.role === role) last.text += `\n\n${text}`
    else turns.push({ role, text })
  }
  let from = turns.length
  for (let left = limits.max_history_chars; from > 0 && turns.length - from < limits.max_turns; from--) {
    left -= length(turns[from - 1].text)
    if (left < 0) break
  }
  while (turns[from]?.role === 'assistant') from++
  return turns.slice(from)
}

/**
 * Sends `prompt` and reads its answer into the conversation. Resolves with why it was refused before
 * it began (the prompt then isn't part of the conversation), else with `null` once it is over.
 */
export async function ask(prompt: string, place: Place, limits: AssistantManifest, mode: AssistantMode): Promise<string | null> {
  if (reading) return null
  const controller = new AbortController()
  const live = () => reading === controller
  const before = conversation.entries
  const body = JSON.stringify({
    prompt,
    mode,
    history: history(before, limits),
    ...(place.resource ? { context: { resource: place.resource, ...(place.record && length(place.record) <= 128 ? { record_id: place.record } : {}) } } : {}),
  })
  const started = currentGeneration()
  reading = controller
  const sent: Entry = { kind: 'prompt', text: prompt }
  set([...before, sent], true)
  // Only the prompt goes: a request above it may have been decided meanwhile.
  const takeBack = () => set(conversation.entries.filter((entry) => entry !== sent), false)
  let begun = false
  try {
    const response = await rawRequest('POST', PATH, { headers: { Accept: 'text/event-stream, application/json', 'Content-Type': 'application/json' }, body, signal: controller.signal })
    if (!live()) return null
    if (!response.ok) {
      const refusal = await refused(response, body, started)
      if (!live()) return null
      rereadTokens()
      reading = null
      takeBack()
      return refusal
    }
    begun = true
    rereadTokens()
    let over = false
    for await (const event of events(response)) {
      if (!live()) return null
      over = event.type === 'done'
      take(event, mode)
    }
    if (!live()) return null
    if (over) {
      finish()
      // Once, when it is whole; a notice announces itself. An approval-only turn announces the
      // pending request instead of a generic "done".
      const said = conversation.entries.slice(before.length)
      const text = said.flatMap((entry) => (entry.kind === 'answer' ? [entry.text] : [])).join('\n')
      const request = said.findLast((entry): entry is Request => entry.kind === 'request' && !settled(entry))
      const requestText = request
        ? [
            request.confirm ? t('assistant.request_confirm') : t('assistant.request_approval'),
            request.tool,
            !request.confirm && request.approver_roles.length > 0 ? t('assistant.request_by', { roles: request.approver_roles.join(', ') }) : null,
          ].filter(Boolean).join('. ')
        : ''
      if (text || requestText || !said.some((entry) => entry.kind === 'notice')) {
        announce([text, requestText].filter(Boolean).join('. ') || t('assistant.answered'))
      }
    } else cutOff()
  } catch {
    if (!live()) return null
    // An event nobody can read: the rest would only cost money.
    controller.abort()
    if (begun) cutOff()
    else {
      reading = null
      takeBack()
      return t('assistant.offline')
    }
  }
  return null
}

/** The person's assistant is a token too: made or used just now, by a prompt refused later as well. */
const rereadTokens = () => void invalidateWhere((key) => key[0] === 'tokens')

/** Why the panel refused the prompt, once the client's own rules (a sign-out, another identity) ran. */
async function refused(response: Response, body: string, started: number): Promise<string> {
  await hostReply('POST', PATH, body, response, started)
  if (tokenMismatch(response)) return t('shell.page_expired')
  const payload = await response.json().catch(() => null)
  const { message, body: { fields } } = new ApiError(response.status, payload?.error ?? { code: 'http_error', message: response.statusText || String(response.status) })
  // Which limit the prompt is over; the message only says that something is wrong with it.
  return Object.values(fields ?? {}).flat()[0] ?? message
}

/** One event of the answer to a prompt sent in mode `asked`, into the conversation. */
function take(event: AssistantEvent, asked: AssistantMode) {
  const { entries } = conversation
  const last = entries.at(-1)
  switch (event.type) {
    case 'start': {
      // Held below the choice: the panel's limit or the person's rights changed. Said once in a conversation.
      const text = t('assistant.mode_held', { mode: t(`assistant.mode.${event.mode}`) })
      if (rank(event.mode) < rank(asked) && !entries.some((entry) => entry.kind === 'notice' && entry.text === text)) add({ kind: 'notice', tone: 'warning', text })
      break
    }
    case 'text':
      if (last?.kind === 'answer') set([...entries.slice(0, -1), { ...last, text: last.text + event.delta }])
      else add({ kind: 'answer', text: event.delta })
      break
    case 'tool_call':
      add({ kind: 'call', id: event.id, name: event.name, state: 'running' })
      break
    case 'tool_result': {
      const message = event.message ? serverText(event.message, event.message_i18n?.key, event.message_i18n?.params) : undefined
      // The ids start again with each answer, so the call is the last with its id.
      const at = entries.findLastIndex((entry) => entry.kind === 'call' && entry.id === event.id)
      set(entries.map((entry, index) => (index === at && entry.kind === 'call' ? { ...entry, state: event.ok ? 'done' : 'refused', message } : entry)))
      if (event.changed) reread()
      break
    }
    case 'approval': {
      const { type: _, ...request } = event
      // The tool call that produced this approval request hasn't changed anything yet: mark it
      // waiting instead of done so it agrees with the amber request card below it. The ids start
      // again with each answer, so the call is the last with its id.
      const at = entries.findLastIndex((entry) => entry.kind === 'call' && entry.id === request.id && entry.name === request.tool)
      const next = at >= 0
        ? entries.map((entry, index) => (index === at && entry.kind === 'call' ? { ...entry, state: 'waiting' as const, request: request.approval_id } : entry))
        : entries
      set([...next, { kind: 'request', ...request }])
      window.dispatchEvent(new Event(APPROVALS_CHANGED))
      break
    }
    case 'stopped':
      // The request above it already says so.
      if (event.reason !== 'pending_approval') add({ kind: 'notice', tone: 'warning', text: t('assistant.stopped', { reason: serverText(event.message, event.message_i18n?.key, event.message_i18n?.params) }) })
      break
    case 'error':
      reread()
      add({ kind: 'notice', tone: 'critical', text: serverText(event.message, event.message_i18n?.key, event.message_i18n?.params) })
      break
    case 'done':
      if (event.reason === 'max_steps' || event.reason === 'incomplete') add({ kind: 'notice', tone: 'warning', text: t(`assistant.${event.reason}`) })
      break
  }
}

/** The events of a `text/event-stream` reply. */
async function* events(response: Response): AsyncGenerator<AssistantEvent> {
  const reader = response.body!.getReader()
  const decoder = new TextDecoder()
  let held = ''
  for (;;) {
    const { done, value } = await reader.read()
    if (done) return
    held += decoder.decode(value, { stream: true })
    // A proxy may have rewritten the line ends.
    const blocks = held.split(/\r?\n\r?\n/)
    held = blocks.pop() ?? ''
    for (const block of blocks) {
      const data = block.split(/\r?\n/).filter((line) => line.startsWith('data:')).map((line) => line.slice(5)).join('\n')
      // Anything else keeps the connection open.
      if (data.trim()) yield JSON.parse(data) as AssistantEvent
    }
  }
}
