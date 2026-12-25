// The kit's test harness (`testing.js`, beside `kit.js`): a jsdom window with the globals elements
// use, a fake host that records what an element asked for, and a mount that sets properties as
// backroom does. It imports nothing at run time: the caller hands it `JSDOM`, so it depends on no
// package. Node 22.15 or later (`module.registerHooks`), to map the kit's URL to the file.
import type { ApiErrorBody, BackroomHostV1, CreatedRecord, DisplayContext, DisplayElementProps, DisplayHostV1, FieldHostV1, FormBindingV1, FormContext, FormFieldState, FormFields, FormOptionsReply, FormResult, FormValue, HostActionOutcome, HostErrorCode, JsonSchema, MoveResult, RecordModalOptions, RunActionOptions, ScreenContext, ScreenDetail, ScreenMove, ScreenPage, ScreenRecord, ScreenRow, ScreenValues, Seam, SeamProps, ToastOptions, UploadReceipt, WireLink } from './abi.js'
import { checkSet, memberKind, parseDraft, type ValueSchema } from './formValues'

/** The URL every element imports the kit from. */
const KIT = '/vendor/backroom/kit/v1/kit.js'

/** The `JSDOM` class from the `jsdom` package (the caller's own copy). */
export interface JSDOMClass {
  new (html?: string, options?: { url?: string; pretendToBeVisual?: boolean }): { window: Window & typeof globalThis }
}

export interface SetupOptions {
  /** The page's URL (default `http://localhost/admin`). */
  url?: string
  /** `innerWidth` and `innerHeight` (default 1024 × 768). */
  viewport?: { width: number; height: number }
}

interface NodeModule {
  registerHooks?: (hooks: { resolve: (specifier: string, context: unknown, next: (specifier: string, context: unknown) => unknown) => unknown }) => unknown
}
interface NodeProcess {
  getBuiltinModule?: (name: string) => unknown
}

let hooked = false

/** The globals `setupDom` installs, each taken from the window. */
const GLOBALS = [
  'window', 'document', 'navigator', 'HTMLElement', 'Element', 'customElements', 'CustomEvent', 'Event', 'Node', 'ShadowRoot', 'MutationObserver', 'getComputedStyle',
  'AbortController', 'AbortSignal', 'CSSStyleSheet', 'requestAnimationFrame', 'cancelAnimationFrame', 'sessionStorage', 'localStorage',
] as const

/**
 * Opens a jsdom window and installs its globals (never Node's own: jsdom's `addEventListener`
 * rejects Node's `AbortSignal`), `CSS.supports` (answering `false` when jsdom has none) and the
 * viewport size; maps the kit's URL to the `kit.js` beside this file, once per process.
 * `cleanup()` restores the globals and closes the window.
 */
export function setupDom(JSDOM: JSDOMClass, options: SetupOptions = {}): { window: Window & typeof globalThis; cleanup(): void } {
  const nodeModule = (globalThis as { process?: NodeProcess }).process?.getBuiltinModule?.('node:module') as NodeModule | undefined
  if (!nodeModule?.registerHooks) throw new Error('the backroom test harness needs Node 22.15 or later (module.registerHooks)')
  if (!hooked) {
    hooked = true
    // Not `new URL('./kit.js', import.meta.url)`: the bundler would inline the file as an asset.
    const kit = import.meta.url.replace(/[^/]*$/, 'kit.js')
    nodeModule.registerHooks({ resolve: (specifier, context, next) => (specifier === KIT ? { url: kit, shortCircuit: true } : next(specifier, context)) })
  }
  const { window } = new JSDOM('<!doctype html><html><body></body></html>', { url: options.url ?? 'http://localhost/admin', pretendToBeVisual: true })
  const scope = globalThis as unknown as Record<string, unknown>
  const saved = new Map<string, PropertyDescriptor | undefined>()
  const install = (name: string, value: unknown) => {
    if (!saved.has(name)) saved.set(name, Object.getOwnPropertyDescriptor(globalThis, name))
    Object.defineProperty(globalThis, name, { value, configurable: true, writable: true })
  }
  const from = window as unknown as Record<string, unknown>
  for (const name of GLOBALS) if (from[name] !== undefined) install(name, name === 'window' ? window : from[name])
  // jsdom has no `reportError`; the kit reports a batched render's throw through it.
  if (typeof window.reportError !== 'function') {
    window.reportError = (error: unknown) => {
      const event = new window.ErrorEvent('error', { error, message: String((error as Error)?.message ?? error), cancelable: true })
      if (window.dispatchEvent(event)) console.error(error)
    }
  }
  const css = (from.CSS as { supports?: unknown } | undefined) ?? {}
  install('CSS', { ...css, supports: typeof css.supports === 'function' ? css.supports : () => false })
  const { width, height } = options.viewport ?? { width: 1024, height: 768 }
  Object.defineProperty(window, 'innerWidth', { value: width, configurable: true })
  Object.defineProperty(window, 'innerHeight', { value: height, configurable: true })
  install('innerWidth', width)
  install('innerHeight', height)
  return {
    window,
    cleanup() {
      for (const [name, descriptor] of saved) {
        if (descriptor) Object.defineProperty(globalThis, name, descriptor)
        else delete scope[name]
      }
      window.close()
    },
  }
}

/** A refusal as `host` throws it. */
class HostError extends Error {
  readonly code: HostErrorCode
  constructor(code: HostErrorCode) {
    super(code)
    this.name = 'HostError'
    this.code = code
  }
}

export interface FakeHostOptions {
  /** Answers `host.api`: a `Response` as it is, any other value as a JSON `200`; `undefined` is a `404`. */
  api?: (path: string, init?: RequestInit) => unknown
  runAction?: (opts: RunActionOptions) => HostActionOutcome | null | Promise<HostActionOutcome | null>
  openRecordModal?: (opts: RecordModalOptions) => CreatedRecord | null | Promise<CreatedRecord | null>
  /** Present only when given: a file field's host. */
  upload?: (file: File) => UploadReceipt | Promise<UploadReceipt>
  landmark?: (target: string, within?: Element | string) => Element | null
  headerSlot?: () => Element | null
  nonce?: string | null
  stylesheets?: readonly string[]
  adoptedStyleSheets?: readonly CSSStyleSheet[]
}

/** A host (with `upload` when the options give one) and what the element asked it for. */
export type FakeHost = BackroomHostV1 & { readonly upload?: FieldHostV1['upload'] } & {
  readonly calls: { path: string; init?: RequestInit }[]
  readonly toasts: ToastOptions[]
  readonly navigations: string[]
  readonly actions: RunActionOptions[]
  readonly modals: RecordModalOptions[]
}

/** A path backroom's host accepts: rooted, without `\` or control characters. */
const checked = (path: unknown): string => {
  // eslint-disable-next-line no-control-regex
  if (typeof path !== 'string' || !path.startsWith('/') || path.startsWith('//') || path.includes('\\') || /[\u0000-\u001f\u007f]/.test(path)) throw new HostError('invalid_path')
  return path
}

/** A frozen host with every ABI 1 member, recording calls instead of making them. */
export function fakeHost(options: FakeHostOptions = {}): FakeHost {
  const calls: { path: string; init?: RequestInit }[] = []
  const toasts: ToastOptions[] = []
  const navigations: string[] = []
  const actions: RunActionOptions[] = []
  const modals: RecordModalOptions[] = []
  const host: Record<string, unknown> = {
    abi: 1,
    api: async (path: string, init?: RequestInit) => {
      calls.push({ path: checked(path), init })
      const answer = await options.api?.(path, init)
      if (answer instanceof Response) return answer
      if (answer === undefined) return new Response('{}', { status: 404, headers: { 'Content-Type': 'application/json' } })
      return new Response(JSON.stringify(answer), { status: 200, headers: { 'Content-Type': 'application/json' } })
    },
    runAction: async (opts: RunActionOptions) => {
      actions.push(opts)
      return (await options.runAction?.(opts)) ?? null
    },
    openRecordModal: async (opts: RecordModalOptions) => {
      modals.push(opts)
      return (await options.openRecordModal?.(opts)) ?? null
    },
    navigate: (path: string) => void navigations.push(checked(path)),
    toast: (opts: ToastOptions) => void toasts.push(opts),
    nonce: options.nonce ?? null,
    stylesheets: Object.freeze([...(options.stylesheets ?? [])]),
    adoptedStyleSheets: Object.freeze([...(options.adoptedStyleSheets ?? [])]),
    calls,
    toasts,
    navigations,
    actions,
    modals,
  }
  if (options.upload) host.upload = async (file: File) => options.upload!(file)
  if (options.landmark) host.landmark = options.landmark
  if (options.headerSlot) host.headerSlot = options.headerSlot
  return Object.freeze(host) as unknown as FakeHost
}

/** Each seam's own context, before the caller's. */
const CONTEXT: Record<Seam, Record<string, unknown>> = {
  field: { resource: null, action: null, recordId: null, field: 'value', mode: 'create' },
  widget: { widgetId: 'widget', resource: null, recordId: null, pageId: null },
  page: { pageId: 'page' },
  shell: { navStyle: 'sidebar' },
}

export interface MountOptions<S extends Seam> {
  seam?: S
  /** The seam's properties (or any), set before the element connects. */
  props?: Partial<Omit<SeamProps[S], 'context' | 'host'>> & Record<string, unknown>
  /** Merged over `{ panel: 'main', locale: 'en', theme: 'light' }` and the seam's defaults. */
  context?: Partial<SeamProps[S]['context']>
  host?: BackroomHostV1
  /** Where to append it (default `document.body`). */
  parent?: Element
}

export interface Mounted<S extends Seam> {
  el: HTMLElement & Partial<SeamProps[S]>
  host: BackroomHostV1
  /** Sets properties, then settles. */
  set(props: Record<string, unknown>): Promise<void>
  /** The events of that name the element dispatched since it mounted. */
  events<T = unknown>(name: string): CustomEvent<T>[]
  unmount(): void
}

/** Lets queued renders and promise chains run: one macrotask. */
export function settle(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0))
}

/**
 * Mounts `tag` as backroom does: `host`, `context` and `props` set as properties, then appended,
 * then settled.
 */
export async function mount<S extends Seam = Seam>(tag: string, options: MountOptions<S> = {}): Promise<Mounted<S>> {
  const host = options.host ?? fakeHost()
  const el = document.createElement(tag) as HTMLElement & Record<string, unknown>
  const dispatched: Event[] = []
  const dispatch = el.dispatchEvent
  Object.defineProperty(el, 'dispatchEvent', {
    value(event: Event) {
      dispatched.push(event)
      return dispatch.call(el, event)
    },
    configurable: true,
  })
  el.host = host
  el.context = { panel: 'main', locale: 'en', theme: 'light', ...(options.seam ? CONTEXT[options.seam] : {}), ...options.context }
  for (const [name, value] of Object.entries(options.props ?? {})) el[name] = value
  ;(options.parent ?? document.body).append(el)
  await settle()
  return {
    el: el as Mounted<S>['el'],
    host,
    async set(props) {
      for (const [name, value] of Object.entries(props)) el[name] = value
      await settle()
    },
    events: <T,>(name: string) => dispatched.filter((event): event is CustomEvent<T> => event.type === name),
    unmount: () => el.remove(),
  }
}

export interface FakeDisplayHostOptions {
  nonce?: string | null
  stylesheets?: readonly string[]
  adoptedStyleSheets?: readonly CSSStyleSheet[]
}

/** A frozen display host: the four members a display element gets, and nothing to call. */
export function fakeDisplayHost(options: FakeDisplayHostOptions = {}): DisplayHostV1 {
  return Object.freeze({
    abi: 1,
    nonce: options.nonce ?? null,
    stylesheets: Object.freeze([...(options.stylesheets ?? [])]),
    adoptedStyleSheets: Object.freeze([...(options.adoptedStyleSheets ?? [])]),
  })
}

export interface MountDisplayOptions {
  /** `value`, `label`, `schema` (default `null`, `null`, `{}`) and any of the element's own, set before it connects. */
  props?: Partial<Omit<DisplayElementProps, 'context' | 'host'>> & Record<string, unknown>
  /** Merged over `{ panel: 'main', locale: 'en', theme: 'light', resource: 'items', recordId: '1', field: 'value', placement: 'index' }`. */
  context?: Partial<DisplayContext>
  host?: DisplayHostV1
  /** Where to append it (default `document.body`). */
  parent?: Element
}

export interface MountedDisplay {
  el: HTMLElement & Partial<DisplayElementProps>
  host: DisplayHostV1
  /** Sets properties, then settles. */
  set(props: Record<string, unknown>): Promise<void>
  unmount(): void
}

/**
 * Mounts display element `tag` as backroom does: `host`, `context` and `props` set as properties,
 * then appended, then settled. A display element tells backroom nothing: a bubbling or composed
 * `backroom-*` event fails the test where it is dispatched.
 */
export async function mountDisplay(tag: string, options: MountDisplayOptions = {}): Promise<MountedDisplay> {
  const host = options.host ?? fakeDisplayHost()
  const el = document.createElement(tag) as HTMLElement & Record<string, unknown>
  const dispatch = el.dispatchEvent
  Object.defineProperty(el, 'dispatchEvent', {
    value(event: Event) {
      if (event.type.startsWith('backroom-') && (event.bubbles || event.composed)) throw new Error(`display element \`${tag}\` dispatched \`${event.type}\`: a display element sends backroom no events`)
      return dispatch.call(el, event)
    },
    configurable: true,
  })
  el.host = host
  el.context = { panel: 'main', locale: 'en', theme: 'light', resource: 'items', recordId: '1', field: 'value', placement: 'index', ...options.context }
  const props = { value: null, label: null, schema: {}, ...options.props }
  for (const [name, value] of Object.entries(props)) el[name] = value
  ;(options.parent ?? document.body).append(el)
  await settle()
  return {
    el: el as MountedDisplay['el'],
    host,
    async set(next) {
      for (const [name, value] of Object.entries(next)) el[name] = value
      await settle()
    },
    unmount: () => window.Element.prototype.remove.call(el),
  }
}

/** A call a form element made on `fakeForm`, in order. */
export interface FormCall {
  method: 'set' | 'setDraft' | 'reset' | 'options' | 'ready' | 'decline'
  name?: string
  value?: unknown
  result?: FormResult
}

export interface FakeFormOptions {
  /** A save is in flight: edits answer `busy`. */
  busy?: boolean
  /** A read-only session: edits answer `read_only`. */
  readOnly?: boolean
  mode?: 'create' | 'edit'
  /** Answers `options` for a writable member (default: no choices). */
  options?: (name: string, text: string) => FormOptionsReply | Promise<FormOptionsReply>
}

/** A form the element can call, and what it called. */
export type FakeForm<F extends { [K in keyof F]: FormValue } = FormFields> = FormBindingV1<F> & {
  readonly calls: readonly FormCall[]
  /** Whether the element called `ready()`. */
  readonly readied: boolean
  /** The reason the element declined with (`null` for none), or `undefined` when it didn't. */
  readonly declined: string | null | undefined
  /** From now on every call answers `stale`, as after a remount. */
  retire(): void
}

/** The schema a member's value suggests when the test gives none. */
const schemaOf = (value: unknown): JsonSchema =>
  typeof value === 'boolean' ? { type: 'boolean' } : typeof value === 'number' ? { type: Number.isInteger(value) ? 'integer' : 'number' } : value !== null && typeof value === 'object' ? { type: 'integer' } : { type: ['string', 'null'] }

/** A safe integer as a number, a larger one as frozen `{ digits }`. */
const exact = (digits: string): FormValue => (Number.isSafeInteger(Number(digits)) ? Number(digits) : Object.freeze({ digits }))

/**
 * A form binding over plain entries: `set` and `setDraft` check values as backroom does and apply
 * them to its own copy (the element sees them through `fields` at once, and through a re-assigned
 * `form` after `mountForm`'s `update`), `reset` restores the start, and every call is logged.
 */
export function fakeForm<F extends { [K in keyof F]: FormValue } = FormFields>(fields: { [K in keyof F & string]?: Partial<FormFieldState> }, options: FakeFormOptions = {}): FakeForm<F> {
  const entry = (name: string, given: Partial<FormFieldState>): FormFieldState => {
    const state: Record<string, unknown> = {
      name,
      label: given.label ?? name,
      draft: given.draft ?? null,
      schema: Object.freeze(given.schema ?? schemaOf(given.value)),
      writable: given.writable ?? true,
      required: given.required ?? false,
      dirty: given.dirty ?? false,
      choiceLabel: given.choiceLabel ?? null,
      errors: Object.freeze([...(given.errors ?? [])]),
    }
    if ('value' in given && given.value !== undefined) state.value = given.value
    return Object.freeze(state) as unknown as FormFieldState
  }
  const start: Record<string, FormFieldState> = {}
  for (const [name, given] of Object.entries(fields as Record<string, Partial<FormFieldState>>)) start[name] = entry(name, given)
  let current = { ...start }
  const calls: FormCall[] = []
  let readied = false
  let declined: string | null | undefined
  // `stale` from `scenario` retires every binding of this form; `retire()` only its own.
  const core = { retired: false }
  // Reads still waiting for their reply: each ends at a retirement, as backroom's do.
  const reading = new Set<() => void>()
  const sweep = () => {
    for (const check of [...reading]) check()
  }
  const store = (name: string, patch: { value?: unknown; draft: string | null }) => {
    const { value: _value, ...rest } = current[name] as FormFieldState & { value?: unknown }
    const next: Record<string, unknown> = { ...rest, draft: patch.draft, dirty: true, errors: Object.freeze([]) }
    if (patch.value !== undefined) next.value = patch.value
    current = { ...current, [name]: Object.freeze(next) as unknown as FormFieldState }
  }
  // What the native control can't do, as backroom reads it from the schema: a picker with a write
  // purpose can't be emptied; a server default or a slug source leaves an emptied choice out.
  const contextOf = (schema: ValueSchema) => {
    const hints = schema['x-admin'] ?? {}
    const serverDefault = options.mode !== 'edit' && (hints.server_value === 'default_with' || hints.server_value === 'default_actor_key')
    return { exact, picker: Boolean(hints.picker), placeholder: Boolean(hints.slug_from) || serverDefault }
  }
  const bind = (view: FormView): FakeForm<F> => {
    const own = { retired: false }
    const retired = () => core.retired || own.retired
    const locked = (name: string) => view.locked === 'all' || view.locked.has(name)
    const present = (name: string) => Boolean(current[name]) && !view.hidden.has(name)
    const shown = (name: string): FormFieldState => (locked(name) && current[name].writable ? (Object.freeze({ ...current[name], writable: false }) as FormFieldState) : current[name])
    // `busy` is a save in flight, as backroom publishes it; a binding that isn't the editor yet
    // (`pending`) refuses edits with the same code without saying so in `busy`.
    const busy = Boolean(options.busy)
    // In backroom's order; `options` reads while the form is busy, so it skips that one.
    const refusal = (name: string, edits = true): FormResult | null => {
      if (retired()) return { ok: false, code: 'stale' }
      if (!present(name)) return { ok: false, code: 'unavailable' }
      if (options.readOnly) return { ok: false, code: 'read_only' }
      if (edits && (busy || view.pending)) return { ok: false, code: 'busy' }
      if (!shown(name).writable) return { ok: false, code: 'not_writable' }
      return null
    }
    const edit = (method: 'set' | 'setDraft', name: string, value: unknown): FormResult => {
      let result = refusal(name)
      if (!result) {
        const schema = current[name].schema as ValueSchema
        const checked = (method === 'set' ? checkSet : parseDraft)(schema, value as never, contextOf(schema))
        if (!checked.ok) result = { ok: false, code: checked.code }
        else {
          store(name, 'draft' in checked ? { value: current[name].value, draft: checked.draft } : { value: checked.value, draft: null })
          result = { ok: true }
        }
      }
      calls.push({ method, name, value, result })
      return result
    }
    const form = {
      get fields() {
        return Object.freeze(Object.fromEntries(Object.keys(current).filter(present).map((name) => [name, shown(name)])))
      },
      busy,
      readOnly: Boolean(options.readOnly),
      set: (name: string, value: unknown) => edit('set', name, value),
      setDraft: (name: string, text: string) => edit('setDraft', name, text),
      reset: (name: string) => {
        const result = refusal(name) ?? { ok: true as const }
        if (result.ok) current = { ...current, [name]: start[name] }
        calls.push({ method: 'reset', name, result })
        return result
      },
      options: (name: string, text: string): Promise<FormOptionsReply> => {
        // Logged when called, with its reply once it comes (a refusal at once).
        const call: FormCall = { method: 'options', name, value: text }
        calls.push(call)
        const answer = (reply: FormOptionsReply) => {
          call.result = reply as FormResult
          return reply
        }
        const refused = refusal(name, false)
        if (refused && !refused.ok) return Promise.resolve(answer({ ok: false, code: refused.code as Exclude<typeof refused.code, 'busy' | 'lossy'> }))
        if (typeof text !== 'string') return Promise.resolve(answer({ ok: false, code: 'invalid_value' }))
        // Only a relation or a provider field has choices to read; the schema has the others'.
        const kind = memberKind(current[name].schema as ValueSchema)
        if (kind !== 'relation' && kind !== 'provider') return Promise.resolve(answer({ ok: false, code: 'invalid_value' }))
        return new Promise<FormOptionsReply>((resolve, reject) => {
          let done = false
          const end = (reply: FormOptionsReply) => {
            done = true
            reading.delete(check)
            resolve(answer(reply))
          }
          // Retired before the reply: `stale` at once, and the reply is dropped when it comes.
          const check = () => void (!done && retired() && end({ ok: false, code: 'stale' }))
          reading.add(check)
          Promise.resolve(options.options?.(name, text)).then(
            (reply) => void (!done && end(retired() ? { ok: false, code: 'stale' } : (reply ?? { ok: true, choices: [] }))),
            (error: unknown) => {
              if (done) return
              done = true
              reading.delete(check)
              reject(error)
            },
          )
        })
      },
      ready: () => {
        calls.push({ method: 'ready' })
        if (!retired()) readied = true
      },
      decline: (reason?: string) => {
        calls.push({ method: 'decline', value: reason })
        if (!retired() && declined === undefined) declined = reason ?? null
      },
      get calls() {
        return calls
      },
      get readied() {
        return readied
      },
      get declined() {
        return declined
      },
      retire: () => {
        own.retired = true
        sweep()
      },
    }
    const frozen = Object.freeze(form) as unknown as FakeForm<F>
    forms.set(frozen, {
      view,
      bind: bind as (view: FormView) => object,
      retireAll: () => {
        core.retired = true
        sweep()
      },
    })
    return frozen
  }
  return bind(NO_VIEW)
}

/** What `scenario` changes on a form: members gone, members read-only, and whether it waits. */
interface FormView {
  readonly hidden: ReadonlySet<string>
  readonly locked: ReadonlySet<string> | 'all'
  readonly pending: boolean
}
const NO_VIEW: FormView = { hidden: new Set(), locked: new Set(), pending: false }
/** Each fake form's way to another view of the same draft. */
const forms = new WeakMap<object, { view: FormView; bind: (view: FormView) => object; retireAll: () => void }>()

export interface MountFormOptions<F extends { [K in keyof F]: FormValue } = FormFields> {
  /** Default: `fakeForm({})`. */
  form?: FormBindingV1<F>
  /** Merged over `{ panel: 'main', locale: 'en', theme: 'light', resource: 'items', recordId: null, mode: 'create', binding: 'Details' }`. */
  context?: Partial<FormContext>
  host?: BackroomHostV1
  /** Any of the element's own properties, set before it connects. */
  props?: Record<string, unknown>
  /** Where to append it (default `document.body`). */
  parent?: Element
}

export interface MountedForm<F extends { [K in keyof F]: FormValue } = FormFields> {
  el: HTMLElement & Partial<{ form: FormBindingV1<F>; context: FormContext; host: BackroomHostV1 }>
  form: FormBindingV1<F>
  host: BackroomHostV1
  /** Re-assigns `form`, as backroom does after a change, then settles. */
  update(form: FormBindingV1<F>): Promise<void>
  unmount(): void
}

/** Mounts form element `tag` as backroom does: `host`, `context` and `form` set as properties, then appended, then settled. */
export async function mountForm<F extends { [K in keyof F]: FormValue } = FormFields>(tag: string, options: MountFormOptions<F> = {}): Promise<MountedForm<F>> {
  const host = options.host ?? fakeHost()
  const form = options.form ?? (fakeForm({}) as unknown as FormBindingV1<F>)
  const el = document.createElement(tag) as HTMLElement & Record<string, unknown>
  el.host = host
  el.context = { panel: 'main', locale: 'en', theme: 'light', resource: 'items', recordId: null, mode: 'create', binding: 'Details', ...options.context }
  for (const [name, value] of Object.entries(options.props ?? {})) el[name] = value
  el.form = form
  ;(options.parent ?? document.body).append(el)
  await settle()
  return {
    el: el as MountedForm<F>['el'],
    form,
    host,
    async update(next) {
      el.form = next
      await settle()
    },
    unmount: () => el.remove(),
  }
}

// ── Screens ──────────────────────────────────────────────────────────────────────────────────────

/** A move a test offers: its result is what `run()` resolves when backroom's checks let it through. */
export interface FakeMoveSpec<A extends string = string> {
  action: A
  /** Default: the action's name. */
  label?: string
  /** The server's reason it can't run: `run()` answers `unavailable`, as backroom does. */
  refusal?: string | null
  /** Default `{ kind: 'done', outcome: { status: 'completed' } }`; a promise keeps the dialog open until it settles. */
  result?: MoveResult | (() => MoveResult | Promise<MoveResult>)
}

/** A `run()` a screen made, in order: the row or record, the action, and what it resolved. */
export interface MoveCall {
  id: string
  action: string
  result: MoveResult
}

/** What a fake page or record adds to the snapshot: what was run, and a way to retire it. */
export interface FakeMoves {
  readonly runs: readonly MoveCall[]
  /** From now on every move answers `stale`, as after a new query or a re-read. */
  retire(): void
}

/** What a fake page or record and every `scenario` copy of it share: the log, the dialog slot and the moves' runs. */
interface MoveOwner {
  runs: MoveCall[]
  /** Retired by `scenario(…, 'stale')`: every snapshot of the fake. Each snapshot also has its own. */
  retired: boolean
  open: boolean
  readOnly: boolean
  ready: () => boolean
  /** Runs still waiting for their result: each ends at a retirement, as backroom's do. */
  running: Set<() => void>
}

/** Ends every run a retirement left without its snapshot. */
const sweep = (owner: MoveOwner) => {
  for (const check of [...owner.running]) check()
}

/** A snapshot's own retirement (`retire()`, an update or an unmount), apart from its family's. */
interface Own {
  retired: boolean
}

const DONE: MoveResult = Object.freeze({ kind: 'done', outcome: Object.freeze({ status: 'completed' }) })

/**
 * Each move's run, given the snapshot's own retirement to check: the fake's or a `scenario`
 * copy's, so retiring one snapshot leaves the others' moves working, and a run whose snapshot is
 * retired before its result comes answers `stale`.
 */
const moveRuns = new WeakMap<object, (retired: () => boolean) => Promise<MoveResult>>()

/** A frozen move with backroom's checks before its dialog opens: `stale`, `unavailable`, `read_only`, `busy`. */
function fakeMove<A extends string>(owner: MoveOwner, own: Own, id: string, spec: FakeMoveSpec<A>): ScreenMove<A> {
  const refusal = spec.refusal ?? null
  const refused = (code: 'stale' | 'unavailable' | 'read_only' | 'busy'): MoveResult => Object.freeze({ kind: 'refused', code })
  const answer = (snapshotRetired: () => boolean): Promise<MoveResult> => {
    const gone = () => owner.retired || snapshotRetired()
    if (gone() || !owner.ready()) return Promise.resolve(refused('stale'))
    if (refusal !== null) return Promise.resolve(refused('unavailable'))
    if (owner.readOnly) return Promise.resolve(refused('read_only'))
    if (owner.open) return Promise.resolve(refused('busy'))
    owner.open = true
    return new Promise<MoveResult>((resolve, reject) => {
      let done = false
      const end = () => {
        done = true
        owner.open = false
        owner.running.delete(check)
      }
      // Retired before the result: `stale` at once, the dialog slot free, and the result dropped.
      const check = () => {
        if (done || !gone()) return
        end()
        resolve(refused('stale'))
      }
      owner.running.add(check)
      try {
        Promise.resolve(typeof spec.result === 'function' ? spec.result() : (spec.result ?? DONE)).then(
          (result) => {
            if (done) return
            end()
            resolve(gone() ? refused('stale') : result)
          },
          (error: unknown) => {
            if (done) return
            end()
            reject(error)
          },
        )
      } catch (error) {
        end()
        reject(error)
      }
    })
  }
  const runWith = async (snapshotRetired: () => boolean) => {
    const result = await answer(snapshotRetired)
    owner.runs.push({ id, action: spec.action, result })
    return result
  }
  const move = Object.freeze({ action: spec.action, label: spec.label ?? spec.action, refusal, run: () => runWith(() => own.retired) })
  moveRuns.set(move, runWith)
  return move
}

/** One row a test gives `fakePage`. */
export interface FakeRow<V extends ScreenValues = ScreenValues, A extends string = string> {
  id: string | number
  values?: Partial<V>
  labels?: Partial<Record<keyof V & string, Record<string, string>>>
  links?: Partial<Record<keyof V & string, WireLink>>
  tone?: { tone: string; label: string }
  truncated?: readonly (keyof V & string)[]
  moves?: readonly FakeMoveSpec<A>[]
}

export interface FakePageOptions<V extends ScreenValues = ScreenValues> {
  /** Default `'ready'`: rows are dropped with `'error'`, and moves answer `stale` unless `'ready'`. */
  state?: ScreenPage['state']
  error?: ApiErrorBody | null
  page?: number
  hasMore?: boolean
  /** Default: every value name the rows hold. */
  fields?: readonly (keyof V & string)[]
  /** A read-only session: moves answer `read_only`. */
  readOnly?: boolean
}

export type FakePage<V extends ScreenValues = ScreenValues, A extends string = string> = ScreenPage<V, A> & FakeMoves

/** Frozen copies, keys left out when empty as backroom leaves them out. */
const frozenRecord = <T,>(value: Record<string, T> | undefined, each: (item: T) => T = (item) => item): Readonly<Record<string, T>> =>
  Object.freeze(Object.fromEntries(Object.entries(value ?? {}).map(([key, item]) => [key, each(item)])))

/** An index screen's page as backroom builds it: frozen, with moves that record their runs. */
export function fakePage<V extends ScreenValues = ScreenValues, A extends string = string>(rows: readonly FakeRow<V, A>[], options: FakePageOptions<V> = {}): FakePage<V, A> {
  const state = options.state ?? 'ready'
  const owner: MoveOwner = { runs: [], retired: false, open: false, readOnly: Boolean(options.readOnly), ready: () => state === 'ready', running: new Set() }
  const own: Own = { retired: false }
  const built = state === 'error' ? [] : rows.map((given) => {
    const id = String(given.id)
    const row: Record<string, unknown> = {
      id,
      values: frozenRecord(given.values as Record<string, unknown>),
      labels: frozenRecord(given.labels as Record<string, Record<string, string>>, (keys) => Object.freeze({ ...keys })),
      moves: Object.freeze((given.moves ?? []).map((spec) => fakeMove(owner, own, id, spec))),
    }
    if (given.links && Object.keys(given.links).length) row.links = frozenRecord(given.links as Record<string, WireLink>, (link) => Object.freeze({ ...link }))
    if (given.tone) row.tone = Object.freeze({ ...given.tone })
    if (given.truncated?.length) row.truncated = Object.freeze([...given.truncated])
    return Object.freeze(row) as unknown as ScreenRow<V, A>
  })
  const fields = options.fields ?? [...new Set(rows.flatMap((row) => Object.keys(row.values ?? {})))]
  return owned(owner, {
    rows: Object.freeze(built),
    state,
    error: options.error ?? (state === 'error' ? Object.freeze({ code: 'network_error', message: 'Failed to fetch' }) : null),
    count: built.length,
    page: options.page ?? 1,
    hasMore: options.hasMore ?? false,
    fields: Object.freeze([...fields]) as readonly (keyof V & string)[],
    get runs() {
      return owner.runs
    },
    retire: () => {
      own.retired = true
      sweep(owner)
    },
  }) as FakePage<V, A>
}

type FileUrl = (field: string, opts?: { download?: boolean }) => string | null
/** Each record snapshot's `fileUrl` without its own retirement, for a `scenario` copy to build on. */
const fileUrls = new WeakMap<object, FileUrl>()

/** Each fake page's or record's moves, so `scenario` can retire them. */
const owners = new WeakMap<object, MoveOwner>()
const owned = <T extends object>(owner: MoveOwner, snapshot: T): T => {
  const frozen = Object.freeze(snapshot)
  owners.set(frozen, owner)
  return frozen
}

export interface FakeRecordOptions<V extends ScreenValues = ScreenValues, A extends string = string> {
  /** Default `'1'`. */
  id?: string | number
  labels?: Partial<Record<keyof V & string, Record<string, string>>>
  links?: Partial<Record<keyof V & string, WireLink>>
  inline?: ScreenRecord<V, A>['inline']
  truncated?: readonly (keyof V & string)[]
  pending?: number
  actions?: readonly FakeMoveSpec<A>[]
  /** The file fields `fileUrl` answers for, with the URL it answers (`download=1` added on request). */
  files?: Partial<Record<keyof V & string, string>>
  /** Default `'ready'`; with `'loading'` or `'error'` the record is `null`. */
  state?: ScreenDetail['state']
  error?: ApiErrorBody | null
  /** A read-only session: actions answer `read_only`. */
  readOnly?: boolean
}

export type FakeDetail<V extends ScreenValues = ScreenValues, A extends string = string> = ScreenDetail<V, A> & FakeMoves

/** A detail screen's snapshot as backroom builds it: frozen, with a `fileUrl` that stops answering once retired. */
export function fakeRecord<V extends ScreenValues = ScreenValues, A extends string = string>(values: Partial<V> | null, options: FakeRecordOptions<V, A> = {}): FakeDetail<V, A> {
  const state = options.state ?? 'ready'
  const id = String(options.id ?? '1')
  const owner: MoveOwner = { runs: [], retired: false, open: false, readOnly: Boolean(options.readOnly), ready: () => true, running: new Set() }
  const own: Own = { retired: false }
  const shown = state === 'ready' && values !== null
  const record = shown
    ? (Object.freeze({
        id,
        values: frozenRecord(values as Record<string, unknown>),
        labels: frozenRecord(options.labels as Record<string, Record<string, string>>, (keys) => Object.freeze({ ...keys })),
        links: frozenRecord(options.links as Record<string, WireLink>, (link) => Object.freeze({ ...link })),
        inline: Object.freeze({ ...(options.inline ?? {}) }),
        truncated: Object.freeze([...(options.truncated ?? [])]),
        pending: options.pending ?? 0,
        actions: Object.freeze((options.actions ?? []).map((spec) => fakeMove(owner, own, id, spec))),
      }) as unknown as ScreenRecord<V, A>)
    : null
  const files = (options.files ?? {}) as Record<string, string>
  // Only a named file this snapshot holds a value for, while the family is current; each snapshot
  // adds its own retirement.
  const familyUrl: FileUrl = (field, opts) => {
    if (owner.retired || !record || !Object.hasOwn(files, field) || (values as Record<string, unknown>)[field] == null) return null
    const url = files[field]
    return opts?.download ? `${url}${url.includes('?') ? '&' : '?'}download=1` : url
  }
  const snapshot = owned(owner, {
    record,
    state,
    error: options.error ?? (state === 'error' ? Object.freeze({ code: 'network_error', message: 'Failed to fetch' }) : null),
    fileUrl: (field: string, opts?: { download?: boolean }) => (own.retired ? null : familyUrl(field, opts)),
    get runs() {
      return owner.runs
    },
    retire: () => {
      own.retired = true
      sweep(owner)
    },
  })
  fileUrls.set(snapshot, familyUrl)
  return snapshot as unknown as FakeDetail<V, A>
}

export interface MountScreenOptions<M extends 'index' | 'detail' = 'index' | 'detail'> {
  mode: M
  /** An index screen's page (default `fakePage([])`). */
  page?: ScreenPage
  /** A detail screen's snapshot (default `fakeRecord({})`). */
  detail?: ScreenDetail
  /** Merged over `{ panel: 'main', locale: 'en', theme: 'light', resource: 'items', mode, recordId, readOnly: false }`. */
  context?: Partial<ScreenContext>
  host?: BackroomHostV1
  /** Any of the element's own properties, set before it connects. */
  props?: Record<string, unknown>
  /** Where to append it (default `document.body`). */
  parent?: Element
}

export interface MountedScreen {
  el: HTMLElement & Record<string, unknown>
  host: BackroomHostV1
  /** Whether the element called `ready()`. */
  readonly readied: boolean
  /** The reason the element declined with (`null` for none), or `undefined` when it didn't. */
  readonly declined: string | null | undefined
  /** How many times the element called `refresh()`. */
  readonly refreshes: number
  /** Sets a new page or snapshot, as backroom does after a read, then settles. A replaced fake snapshot is retired. */
  update(next: ScreenPage | ScreenDetail): Promise<void>
  /** Removes the element and retires its fake page or snapshot: a kept move answers `stale`, a kept `fileUrl` null. */
  unmount(): void
}

/**
 * Mounts screen `tag` as backroom does: `host`, `context`, `ready`, `decline`, `refresh` and the
 * page or snapshot set as properties, then appended, then settled. `ready` and `decline` are the
 * same functions for the mount, and stop counting once it unmounts.
 */
export async function mountScreen(tag: string, options: MountScreenOptions): Promise<MountedScreen> {
  const host = options.host ?? fakeHost()
  const key = options.mode === 'index' ? 'page' : 'detail'
  let current: ScreenPage | ScreenDetail = (options.mode === 'index' ? options.page ?? fakePage([]) : options.detail ?? fakeRecord({})) as ScreenPage | ScreenDetail
  let readied = false
  let declined: string | null | undefined
  let refreshes = 0
  let live = true
  const el = document.createElement(tag) as HTMLElement & Record<string, unknown>
  el.host = host
  const recordId = options.mode === 'detail' ? ((current as ScreenDetail).record?.id ?? '1') : null
  el.context = { panel: 'main', locale: 'en', theme: 'light', resource: 'items', mode: options.mode, recordId, readOnly: false, ...options.context }
  for (const [name, value] of Object.entries(options.props ?? {})) el[name] = value
  el.ready = () => void (live && declined === undefined && (readied = true))
  el.decline = (reason?: string) => void (live && declined === undefined && (declined = reason ?? null))
  el.refresh = () => void (live && refreshes++)
  el[key] = current
  ;(options.parent ?? document.body).append(el)
  await settle()
  return {
    el,
    host,
    get readied() {
      return readied
    },
    get declined() {
      return declined
    },
    get refreshes() {
      return refreshes
    },
    async update(next) {
      if (key === 'detail') (current as Partial<FakeMoves>).retire?.()
      current = next
      el[key] = next
      await settle()
    },
    unmount: () => {
      // Unmounting ends every handle the element was given, as backroom's does: a kept `fileUrl`
      // answers null and a kept move answers `stale`.
      live = false
      ;(current as Partial<FakeMoves>).retire?.()
      el.remove()
    },
  }
}

// ── States ───────────────────────────────────────────────────────────────────────────────────────

/** A state an element meets in backroom: a viewer who may do or read less, a form that isn't the editor yet or a first read, a value that is absent, a retired mount or snapshot. */
export type ScenarioState = 'restricted' | 'pending' | 'missing' | 'stale'

/** What `scenario` takes for a form, a page and a record: `fakeForm`'s, `fakePage`'s and `fakeRecord`'s results, and its own. */
interface ScenarioForm {
  readonly calls: readonly FormCall[]
  readonly fields: object
}
interface ScenarioPage {
  readonly rows: readonly { readonly moves: readonly { readonly action: string }[] }[]
  readonly fields: readonly string[]
  readonly runs: readonly MoveCall[]
}
interface ScenarioDetail {
  readonly record: { readonly actions: readonly { readonly action: string }[] } | null
  readonly fileUrl: (field: never, opts?: { download?: boolean }) => string | null
  readonly runs: readonly MoveCall[]
}

/** A page's field names and its moves' action names: what `scenario` takes for a page. */
export type PageName<T extends ScenarioPage> = T['fields'][number] | T['rows'][number]['moves'][number]['action']
/** A record's field names and its actions' names: what `scenario` takes for a record. */
export type RecordName<T extends ScenarioDetail> = Parameters<T['fileUrl']>[0] | NonNullable<T['record']>['actions'][number]['action']

const STATES: readonly string[] = ['restricted', 'pending', 'missing', 'stale']

/**
 * A copy of a fake form, page or record in a state an element meets in backroom, refusing with
 * the codes backroom answers, in its order. On a form, `restricted` makes the named members (every
 * member without `names`) read-only, `pending` makes its edits answer `busy` (with `form.busy`
 * still false: that is a save in flight) until the test hands the element another form, `missing`
 * takes the named members away, and `stale` retires it. On a page or record, `restricted` takes
 * away the named fields and the moves or actions of the named actions (names may hold both; a
 * field and an action of one name both go), `missing` takes away the named fields' values,
 * `pending` is the first read, and `stale` retires it. `stale` retires the fake and every copy of
 * it, as backroom retires a mount; a mount's update or unmount retires only the snapshot it
 * replaces. A move or `options` read still waiting when its snapshot retires answers `stale` at
 * once. `pending` and `stale` take no names. Calls go to the same log as the fake's.
 */
export function scenario<T extends ScenarioForm>(fake: T, state: 'restricted', names?: readonly (keyof T['fields'] & string)[]): T
export function scenario<T extends ScenarioForm>(fake: T, state: 'missing', names: readonly (keyof T['fields'] & string)[]): T
export function scenario<T extends ScenarioForm>(fake: T, state: 'pending' | 'stale'): T
export function scenario<T extends ScenarioPage>(fake: T, state: 'restricted' | 'missing', names: readonly PageName<T>[]): T
export function scenario<T extends ScenarioPage>(fake: T, state: 'pending' | 'stale'): T
export function scenario<T extends ScenarioDetail>(fake: T, state: 'restricted' | 'missing', names: readonly RecordName<T>[]): T
export function scenario<T extends ScenarioDetail>(fake: T, state: 'pending' | 'stale'): T
export function scenario(fake: object, state: ScenarioState, names?: readonly string[]): object {
  if (!STATES.includes(state)) throw new TypeError(`scenario: \`${String(state)}\` isn't one of ${STATES.join(', ')}`)
  const named = names === undefined ? null : new Set(names)
  const form = forms.get(fake)
  if (form) {
    const { view } = form
    if ((state === 'pending' || state === 'stale') && named !== null) throw new TypeError(`scenario: \`${state}\` takes no names`)
    if (state === 'stale') {
      form.retireAll()
      return form.bind(view)
    }
    if (state === 'pending') return form.bind({ ...view, pending: true })
    if (state === 'missing') {
      if (!named?.size) throw new TypeError('scenario: `missing` needs the names of the members that are absent')
      return form.bind({ ...view, hidden: new Set([...view.hidden, ...named]) })
    }
    const locked = named === null || view.locked === 'all' ? 'all' : new Set([...view.locked, ...named])
    return form.bind({ ...view, locked })
  }
  const root = owners.get(fake)
  if (!root) throw new TypeError('scenario: give it what fakeForm, fakePage or fakeRecord returned')
  if (state === 'restricted' || state === 'missing') {
    if (!named?.size) throw new TypeError(`scenario: \`${state}\` on a page or record needs the names of the fields (or actions) it takes away`)
  } else if (named !== null) {
    throw new TypeError(`scenario: \`${state}\` takes no names`)
  }
  if (state === 'stale') {
    root.retired = true
    sweep(root)
  }
  // The copy's own retirement: retiring it (as `mountScreen` does on an update or an unmount)
  // leaves the fake it copies and every other copy working.
  const own: Own = { retired: false }
  const wrap = <M extends ScreenMove>(move: M): M => {
    const runWith = moveRuns.get(move)
    if (!runWith) throw new TypeError('scenario: a move that fakePage or fakeRecord did not make')
    const copy = Object.freeze({ ...move, run: () => runWith(() => own.retired) })
    moveRuns.set(copy, runWith)
    return copy
  }
  const gone = (name: string) => named?.has(name) ?? false
  const without = <T,>(map: Readonly<Record<string, T>> | undefined) => (map === undefined ? undefined : Object.freeze(Object.fromEntries(Object.entries(map).filter(([name]) => !gone(name)))))
  const moves = (list: readonly ScreenMove[]) => Object.freeze(list.filter((move) => state !== 'restricted' || !gone(move.action)).map(wrap))
  // The same log as the fake's: an array backroom's checks and the copy's own append to.
  const handles = {
    runs: root.runs as readonly MoveCall[],
    retire: () => {
      own.retired = true
      sweep(root)
    },
  }
  if ('rows' in fake) {
    const page = fake as FakePage
    if (state === 'pending') return owned(root, { rows: Object.freeze([]), state: 'loading', error: null, count: 0, page: page.page, hasMore: false, fields: page.fields, ...handles })
    const rows = page.rows.map((row) => {
      const copy: Record<string, unknown> = { ...row, values: without(row.values), labels: without(row.labels), moves: moves(row.moves) }
      if (row.links) copy.links = without(row.links)
      if (row.truncated) copy.truncated = Object.freeze(row.truncated.filter((name) => !gone(name)))
      return Object.freeze(copy)
    })
    const fields = state === 'restricted' ? Object.freeze(page.fields.filter((name) => !gone(name))) : page.fields
    return owned(root, { rows: Object.freeze(rows), state: state === 'stale' ? 'stale' : page.state, error: page.error, count: rows.length, page: page.page, hasMore: page.hasMore, fields, ...handles })
  }
  const detail = fake as FakeDetail
  const parentUrl = fileUrls.get(fake)
  if (!parentUrl) throw new TypeError('scenario: give it what fakeRecord returned')
  const familyUrl: FileUrl = (field, opts) => (state === 'pending' || gone(field) ? null : parentUrl(field, opts))
  const fileUrl = (field: string, opts?: { download?: boolean }) => (own.retired ? null : familyUrl(field, opts))
  const detailCopy = <T extends object>(snapshot: T): T => {
    const frozen = owned(root, snapshot)
    fileUrls.set(frozen, familyUrl)
    return frozen
  }
  if (state === 'pending') return detailCopy({ record: null, state: 'loading', error: null, fileUrl, ...handles })
  const source = detail.record
  const record = source
    ? Object.freeze({
        ...source,
        values: without(source.values),
        labels: without(source.labels),
        links: without(source.links),
        inline: without(source.inline),
        truncated: Object.freeze(source.truncated.filter((name) => !gone(name))),
        actions: moves(source.actions),
      })
    : null
  return detailCopy({ record, state: detail.state, error: detail.error, fileUrl, ...handles })
}

