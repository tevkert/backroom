// A panel or group whose fields an extension's form element edits. `SchemaForm` keeps the draft and
// every rule about it (`BindingApi`); this component decides, once per binding, whether the element
// or the standard fields show, gives the element its `form`, and routes focus and choices.
import { type ReactNode, type RefObject, useEffect, useId, useRef, useState } from 'react'
import type { FormPanel } from '../api/types'
import type { FormBindingV1, FormChoice, FormFieldState, FormOptionsReply, FormResult, FormValue } from '../extensions/abi'
import { Mounted } from '../extensions/ExtensionElement'
import { composedContains, deepActiveElement } from '../extensions/focus'
import { scalarKey } from '../extensions/formValues'
import { exactJson } from '../api/client'
import { Button, Skeleton } from '../components/ui'
import { useGeneration } from '../lib/data'
import { contains, target as mark } from '../lib/landmarks'
import { cn, humanLabel } from '../lib/utils'
import { type BodyState, type NativeCause, useBodyChoice } from '../extensions/bodyChoice'
import { t } from '../i18n'
import type { FormField } from './SchemaForm'

/** An edit a binding asks `SchemaForm` for. */
export type BindingEdit = { kind: 'set'; value: unknown } | { kind: 'setDraft'; text: unknown } | { kind: 'reset' }

/** Why a choice read can't start, or how to make it. */
export type ChoicePlan =
  | { code: Exclude<Extract<FormOptionsReply, { ok: false }>['code'], 'failed' | 'stale'> }
  | { scope: string; run: () => Promise<FormOptionsReply> }

/**
 * The form's screen among its bindings: a key no panel or group name can be, so a panel that
 * happens to be called "screen" (or anything else) never shares the screen's members, decision
 * or focus routing.
 */
export const SCREEN_BINDING: unique symbol = Symbol('screen')
/** A binding's key: its panel's or group's name, or the screen's. */
export type BindingId = string | typeof SCREEN_BINDING

/** What `SchemaForm` lets a binding do, read fresh on each call (a ref: the methods outlive a render). */
export interface BindingApi {
  /** The current members' entries, for the snapshot. `labels` are the ones this mount handed out. */
  entries(binding: BindingId, labels: ReadonlyMap<string, ReadonlyMap<string, string>>): Record<string, FormFieldState>
  /** Checks and applies an edit to the latest draft. `pending`: the binding isn't the editor yet. */
  edit(binding: BindingId, name: string, edit: BindingEdit, pending: boolean): FormResult
  /** How to read `name`'s choices now, or why not. */
  plan(binding: BindingId, name: string, text: string): ChoicePlan
  /** Why a waiting choice read can no longer be answered (`null`: it still can), and its scope now. */
  availability(binding: BindingId, name: string): { code: 'unavailable' | 'not_writable' | 'read_only' | null; scope: string }
  /** Whether a member has a problem (the summary's rule). */
  hasError(name: string): boolean
  /** Moves focus to a field as the summary does. */
  focus(name: string): void
  busy: boolean
  readOnly: boolean
}

/** A binding's choice for this `SchemaForm` mount. */
export type Decision = 'custom' | 'native'

/** Focus routing into a binding: whether it took the member `name` (and moved focus somewhere in it). */
export type Focuser = (name: string, path: readonly (string | number)[]) => boolean

interface Props {
  panel: FormPanel
  title: string
  tag: string
  items: FormField[]
  api: RefObject<BindingApi | null>
  decisions: Map<BindingId, Decision>
  focusers: Map<BindingId, Focuser>
  context: { resource: string; recordId: string | null; mode: 'create' | 'edit' }
  renderField: (field: FormField, panel: FormPanel | null) => ReactNode
  /**
   * The form's screen rather than a panel's binding: its context names no binding, and the form
   * lays out its members itself once it is native. `onState` hears each change, why it gave way
   * (the person's switch is `switch`), and whether focus was inside it.
   */
  screen?: { onState: (state: BodyState, cause: NativeCause | null, focused: boolean) => void }
  /** The person chose the standard fields for the whole form: this binding gives way too. */
  forceNative?: boolean
}

/** A binding, mounted again for each data generation: a new sign-in retires its `form`. */
export function FormGroup(props: Props) {
  const generation = useGeneration()
  return <Binding key={generation} {...props} />
}

const STALE: FormResult = Object.freeze({ ok: false, code: 'stale' })
const STALE_REPLY: FormOptionsReply = Object.freeze({ ok: false, code: 'stale' })

interface Waiting {
  resolve: (reply: FormOptionsReply) => void
  scope: string
}

function Binding({ panel, title, tag, items, api, decisions, focusers, context, renderField, screen, forceNative }: Props) {
  const name: BindingId = screen ? SCREEN_BINDING : panel.name
  const container = useRef<HTMLDivElement>(null)
  const element = useRef<HTMLElement | null>(null)
  const waiting = useRef(new Map<string, Waiting>())
  const labels = useRef(new Map<string, Map<string, string>>())
  const [, republish] = useState(0)
  const [notice, setNotice] = useState<string | null>(null)
  const refocus = useRef(false)
  const labelId = useId()

  const settleAll = (reply: FormOptionsReply) => {
    for (const call of waiting.current.values()) call.resolve(reply)
    waiting.current.clear()
  }
  // Already decided for this form (a fallback, or the person's switch): standard at once, with no
  // pending frame and no module to load.
  const start = forceNative || decisions.get(name) === 'native' ? 'native' : 'pending'
  const choice = useBodyChoice(tag, {
    start,
    load: start === 'pending',
    notice: `the form element \`${tag}\` of \`${screen ? 'the screen' : panel.name}\` gave way to the standard fields`,
    onNative: (cause) => {
      // Focus inside the element or on the switch moves to the native fields once they commit.
      refocus.current = Boolean(container.current && composedContains(container.current, deepActiveElement()))
      settleAll(STALE_REPLY)
      decisions.set(name, 'native')
      screen?.onState('native', cause, refocus.current)
    },
    onCustom: () => {
      decisions.set(name, 'custom')
      screen?.onState('custom', null, false)
    },
  })
  const { state, now, alive } = choice

  // The stable methods every snapshot carries.
  const methods = useRef<Pick<FormBindingV1, 'set' | 'setDraft' | 'reset' | 'options' | 'ready' | 'decline'>>(null)
  if (!methods.current) {
    const edit = (field: string, change: BindingEdit) => (alive() ? api.current!.edit(name, field, change, now() !== 'custom') : STALE)
    methods.current = {
      set: (field: string, value: unknown) => edit(field, { kind: 'set', value }),
      setDraft: (field: string, text: string) => edit(field, { kind: 'setDraft', text }),
      reset: (field: string) => edit(field, { kind: 'reset' }),
      options: (field: string, text: string) => {
        if (!alive()) return Promise.resolve(STALE_REPLY)
        const plan = api.current!.plan(name, field, text)
        if ('code' in plan) return Promise.resolve({ ok: false, code: plan.code })
        waiting.current.get(field)?.resolve(STALE_REPLY)
        return new Promise<FormOptionsReply>((resolve) => {
          let done = false
          const call: Waiting = {
            resolve: (reply) => {
              if (done) return
              done = true
              if (waiting.current.get(field) === call) waiting.current.delete(field)
              resolve(reply)
            },
            scope: plan.scope,
          }
          waiting.current.set(field, call)
          void plan.run().then((reply) => {
            if (done) return
            if (!alive()) return call.resolve(STALE_REPLY)
            const now = api.current!.availability(name, field)
            if (now.code) return call.resolve({ ok: false, code: now.code })
            if (now.scope !== call.scope) return call.resolve(STALE_REPLY)
            // Even with no match: the read may have filled the provider's list, which names the value.
            if (reply.ok) {
              const known = labels.current.get(field) ?? new Map<string, string>()
              for (const choice of reply.choices) known.set(scalarKey(choice.value), choice.label)
              labels.current.set(field, known)
              republish((count) => count + 1)
            }
            call.resolve(reply)
          })
        })
      },
      ready: choice.ready,
      decline: choice.decline,
    }
  }

  useEffect(() => {
    if (forceNative) choice.toNative('', 'switch')
  }, [forceNative])
  // The mount ends: every snapshot it handed out answers `stale`.
  useEffect(() => () => settleAll(STALE_REPLY), [])
  // A waiting choice read whose field stopped being a current, writable member answers now.
  useEffect(() => {
    for (const [field, call] of [...waiting.current]) {
      const now = api.current!.availability(name, field)
      if (now.code) call.resolve({ ok: false, code: now.code })
      else if (now.scope !== call.scope) call.resolve(STALE_REPLY)
    }
  })
  // Focus that was in the element moves to the first member with a problem, else the first member.
  // (A screen's form lays its members out again, and moves focus itself.)
  useEffect(() => {
    if (state !== 'native' || !refocus.current || screen) return
    refocus.current = false
    const first = items.find((field) => api.current!.hasError(field.name)) ?? items[0]
    if (first) api.current!.focus(first.name)
  }, [state])

  // Focus into the binding: the element's `focusField`, else its container with a notice.
  const focuser: Focuser = (field, path) => {
    if (now() === 'native' || !items.some((item) => item.name === field)) return false
    const box = container.current
    if (!box) return false
    for (let details = box.closest('details'); details; details = details.parentElement?.closest('details') ?? null) details.open = true
    const el = element.current
    if (now() === 'custom' && el) {
      let landed = false
      try {
        landed = (el as HTMLElement & { focusField?: (name: string, path: readonly (string | number)[]) => unknown }).focusField?.(field, path) === true
      } catch (error) {
        console.error(`backroom: the form element \`${tag}\` failed to focus \`${field}\``, error)
      }
      if (landed && composedContains(el, deepActiveElement())) {
        setNotice(null)
        return true
      }
      const label = items.find((item) => item.name === field)!
      setNotice(t('form.element_unfocusable', { label: label.schema.title ?? humanLabel(field) }))
    }
    box.focus()
    return true
  }
  useEffect(() => {
    focusers.set(name, focuser)
    return () => {
      if (focusers.get(name) === focuser) focusers.delete(name)
    }
  })

  // The snapshot: a new frozen `form` only when something in it changed.
  const published = useRef<{ key: string; form: FormBindingV1 } | null>(null)
  const binding = api.current!
  const entries = binding.entries(name, labels.current)
  const key = exactJson([binding.busy, binding.readOnly, Object.values(entries).map((entry) => ({ ...entry, schema: entry.name }))])
  if (published.current?.key !== key) {
    published.current = { key, form: Object.freeze({ fields: Object.freeze(entries), busy: binding.busy, readOnly: binding.readOnly, ...methods.current! }) as FormBindingV1 }
  }

  if (state === 'native') return screen ? null : <>{items.map((field) => renderField(field, panel))}</>
  const custom = state === 'custom'
  const problems = items.filter((field) => binding.hasError(field.name))
  const heading = title || items.map((field) => field.schema.title ?? humanLabel(field.name)).join(', ')
  return (
    <div
      ref={container}
      role="group"
      tabIndex={-1}
      aria-labelledby={labelId}
      data-form-element={screen ? undefined : panel.name}
      data-screen={screen ? context.mode : undefined}
      data-form-state={state}
      data-body={state}
      {...mark(custom && items[0] ? `field:${items[0].name}` : undefined)}
      {...(custom ? contains(items.map((field) => `field:${field.name}`)) : {})}
      className="col-span-full min-w-0 space-y-3 outline-none"
    >
      <span id={labelId} className="sr-only">{heading}</span>
      <div className="flex justify-end">
        <Button type="button" size="sm" variant="outline" aria-label={t('form.use_standard_fields_for', { panel: heading })} onClick={() => choice.toNative('', 'switch')}>{t('form.use_standard_fields')}</Button>
      </div>
      {notice && <p role="status" className="text-xs text-muted-foreground">{notice}</p>}
      {/* The placeholder lies over the element's own box, so nothing moves when it becomes ready. */}
      <div data-form-body className={cn('relative', !custom && 'min-h-24')}>
        {choice.attached && (
          <div inert={!custom || undefined} aria-hidden={!custom || undefined} className={custom ? undefined : 'invisible'}>
            <Mounted
              tag={tag}
              fallback={null}
              props={{ form: published.current.form }}
              context={{ resource: context.resource, recordId: context.recordId, mode: context.mode, binding: screen ? null : panel.name }}
              onElement={(el) => {
                element.current = el
              }}
              onFailed={() => choice.toNative('the element failed', 'broken')}
            />
          </div>
        )}
        {state === 'pending' && choice.placeholder && <Skeleton className="absolute inset-0 rounded-md" />}
      </div>
      {problems.length > 0 && (
        <p data-form-problems className="flex flex-wrap items-baseline gap-x-2 text-xs font-medium text-critical">
          <span>{t('form.element_problems')}</span>
          {problems.map((field) => (
            <button key={field.name} type="button" className="underline underline-offset-2" onClick={() => binding.focus(field.name)}>
              {field.schema.title ?? humanLabel(field.name)}
            </button>
          ))}
        </p>
      )}
    </div>
  )
}

/** A choice as an element gets it: its value copied and frozen, its label a string. */
export function frozenChoice(value: unknown, label: unknown, copy: (value: unknown) => FormValue): FormChoice {
  return Object.freeze({ value: copy(value), label: String(label ?? value) })
}
