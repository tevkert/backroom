import { createContext, type FormEvent, type KeyboardEvent, type ReactNode, useCallback, useContext, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { Link } from '../router'
import { useEvaluation } from './evaluation'
import type { EvaluationPlan, ConditionState, ErrorDetail } from '../api/wire.generated'
import { api, formDays, ApiError, ExactInteger, exactJson, integerOrNumber, parseExact, query, uploadFile } from '../api/client'
import { type Checked, checkSet, memberKind, parseDraft as parseScalarDraft, scalarKey } from '../extensions/formValues'
import type { FormFieldState, FormOptionsReply, FormResult, FormValue } from '../extensions/abi'
import { type BindingApi, type BindingId, type Decision, type Focuser, FormGroup, frozenChoice, SCREEN_BINDING } from './FormGroup'
import type { BodyState, NativeCause } from '../extensions/bodyChoice'
import type { ErrorPath, FormLayout, FormPanel, JsonSchema, Labels, Num, ResourceSchema, UploadReceipt, WireLink, WriteReply } from '../api/types'
import { Chips, type FileSource, Value } from '../components/Value'
import { ActionFiles } from '../components/ActionFiles'
import { useToast } from '../components/feedback'
import { FileInput } from '../components/FileInput'
import { uploadHints } from '../lib/actionFiles'
import { CreateIntent } from '../lib/createKey'
import { useFailureFocus } from '../lib/failureFocus'
import { useBottomInset } from '../lib/hooks'
import { errorOf, load, onGeneration, peek, startWrite, transient, useData, writeCurrent, writeLanded } from '../lib/data'
import { ArrowRight, Loader2, Plus } from 'lucide-react'
import { digitsOf, minorDigits } from '../components/charts/format'
import { exampleAmount, exceeds, majorText, minorCurrency, minorUnits, moneyText } from '../lib/money'
import { Alert, Button, Checkbox, Dialog, fieldClass, FieldState, Input, KeepReadable, ReadOnlySession, Select, Tabs, Textarea } from '../components/ui'
import { FormDay, useResource } from '../lib/resources'
import { labelOf, createRecordLabel, newRecordTitle } from '../i18n/manifest'
import { Arranged, PanelCard, spanClass, tabOf } from './Layout'
import { MarkdownEditor } from './Markdown'
import { INVALID_ROWS, type Leaf, type Path, type Problem, ShapeEditor, shapeOf } from './Shapes'
import { InlineRows, inlineBody } from './InlineRows'
import { nativeProblems, roundsAway } from './native'
import { condition, visible } from './when'
import { actionOptionsKey, actionOptionsUrl } from '../lib/keys'
import { type Choice, fieldOptionsKey, fieldOptionsUrl, useProvided, useSearch } from '../lib/provided'
import { cn, display, humanLabel, isHexColor, optionLabel, optionsOf } from '../lib/utils'
import { matchesPattern, slug } from '../lib/slug'
import { activeLocale, serverText, T, t } from '../i18n'
import type { FieldContext, JsonSchema as AbiJsonSchema } from '../extensions/abi'
import { ExtensionElement } from '../extensions/ExtensionElement'
import { HostError } from '../extensions/host'
import { isLive, useDefinedVersion, useWatched } from '../extensions/registry'
import { ELEMENT_MARK, focusInto, FOCUSABLE } from '../extensions/focus'
import { type Landmark, target as mark } from '../lib/landmarks'
import { apiPath, spaPath } from '../api/paths'
import { displayBody, useDisplays } from '../extensions/display'

/** One form field: a property of an object schema, or a resource field's own schema. */
export interface FormField {
  name: string
  schema: JsonSchema
  required: boolean
  disabled: boolean
  /** A resource field shows its author's `x-admin.help`, never the generated `description`. */
  help?: boolean
  /** Shown as a `<Value>` (a non-writable field in an aside), never as an input. */
  asValue?: boolean
  /** On create, the server fills it in when omitted (`default_with`, `default_actor_key`). */
  serverDefault?: boolean
}

/** Fields of an action input (canonical object schema). */
export function objectFields(schema: JsonSchema): FormField[] {
  const required = new Set(schema.required ?? [])
  return Object.entries(schema.properties ?? {}).map(([name, property]) => ({
    name,
    schema: property,
    required: required.has(name),
    disabled: false,
  }))
}

/** Whether `field` sits in an aside panel of `layout`. */
function inAside(field: JsonSchema, layout?: FormLayout): boolean {
  const panel = field['x-admin']?.panel
  return Boolean(panel && layout?.panels.find((candidate) => candidate.name === panel)?.aside)
}

/**
 * The form fields of `fields` for `mode`. With the `layout`, a field in an aside that the
 * operation doesn't let the caller write shows as a value: on edit always (as a disabled field
 * would), on create when it has a declared default (never otherwise).
 */
export function resourceFields(fields: JsonSchema[], mode: 'create' | 'edit', layout?: FormLayout): FormField[] {
  return fields
    .filter((field) => field['x-admin']?.name)
    .filter((field) => !(mode === 'create' ? field['x-admin']?.hide_on_create : field['x-admin']?.hide_on_update))
    // A tab-mode many relation is a tab, never a form field.
    .filter((field) => field['x-admin']?.many?.mode !== 'tab')
    .map((field) => {
      const hints = field['x-admin']!
      const writable = (mode === 'create' ? hints.writable_on_create : hints.writable_on_update) ?? hints.writable
      // Inline rows keep the read schema: its columns carry their own hints, and read-only ones show.
      const schema = (hints.inline ? null : mode === 'create' ? hints.create_schema : hints.update_schema) ?? field
      const asValue = !writable && !hints.write_only && inAside(field, layout) && (mode === 'edit' || field.default !== undefined)
      const serverDefault = mode === 'create' && (hints.server_value === 'default_with' || hints.server_value === 'default_actor_key')
      return { name: hints.name!, schema: { ...schema, 'x-admin': { ...hints, ...schema['x-admin'] } }, required: mode === 'create' ? Boolean(hints.required) : Boolean(writable) && !hints.write_only && refusesBlank(schema), disabled: !writable, help: true, asValue, serverDefault }
    })
    .filter((field) => (mode === 'edit' && !field.schema['x-admin']?.write_only) || !field.disabled || field.asValue)
}

/** The fields a resource's own create or edit form shows: never the key on edit. */
export const formFieldsOf = (resource: ResourceSchema, mode: 'create' | 'edit'): FormField[] =>
  resourceFields(resource.fields, mode, resource.layout).filter((field) => mode === 'create' || field.name !== resource.id_field)

// The tests check these names against the server's, which decides what a form screen may claim.
if (__BACKROOM_TEST__ && typeof window !== 'undefined') (window as unknown as { __backroomFormFields?: object }).__backroomFormFields = (resource: ResourceSchema, mode: 'create' | 'edit') => formFieldsOf(resource, mode).map((field) => field.name)

/** Whether a write can neither blank nor clear a text field: its schema refuses `""` and `null`. */
const refusesBlank = (schema: JsonSchema) => primary(schema) === 'string' && !nullable(schema) && !schema.enum && (schema.minLength ?? 0) > 0

export function createDefaults(fields: JsonSchema[]): Record<string, unknown> {
  const values: Record<string, unknown> = {}
  for (const field of fields) {
    const name = field['x-admin']?.name
    if (name && field.default !== undefined) values[name] = field.default
  }
  return values
}

function types(schema: JsonSchema): string[] {
  if (Array.isArray(schema.type)) return schema.type
  return schema.type ? [schema.type] : []
}

/**
 * The id of the field heading that names a grouped control (`grouped`): its select, radio group or
 * checkbox list takes its accessible name from it. `undefined` inside a `<label>`.
 */
const FieldLabel = createContext<string | undefined>(undefined)

/**
 * Whether `field`'s control has several parts (radios, checkboxes, a search box beside a select, a
 * "New" button): a group named by its heading, never one `<label>` around them all (which names
 * only its first control and makes a click on the heading pick the first radio).
 */
function grouped(field: FormField, resource?: string, action?: string): boolean {
  const { schema } = field
  const hints = schema['x-admin']
  if (hints?.write_only || hints?.kind === 'file' || uploadHints(schema)) return false
  if (resource && !action && hints?.options === 'dynamic') return true
  if (resource && (hints?.relation_kind === 'many' || hints?.relation)) return true
  if (primary(schema) === 'array' && schema.items?.enum) return true
  const options = schema.enum?.filter((option) => option !== null) ?? []
  return !field.help && options.length > 0 && options.length <= 6 && optionsOf(schema).some((option) => option.description)
}

function nullable(schema: JsonSchema): boolean {
  return types(schema).includes('null') || (schema.enum?.includes(null) ?? false)
}

function primary(schema: JsonSchema): string {
  return types(schema).find((type) => type !== 'null') ?? (schema.enum ? 'string' : 'string')
}

/** `2026-12-01T10:00:00Z` ⇄ the `datetime-local` control's local `2026-12-01T11:00`. */
function toLocalInput(iso: unknown): string {
  if (typeof iso !== 'string' || !iso) return ''
  const date = new Date(iso)
  if (Number.isNaN(date.getTime())) return ''
  const offset = date.getTimezoneOffset() * 60_000
  return new Date(date.getTime() - offset).toISOString().slice(0, 16)
}

function fromLocalInput(value: string): string | null {
  return value ? new Date(value).toISOString() : null
}

interface Props {
  evaluation?: EvaluationPlan
  version?: string | null
  review?: ErrorDetail
  fields: FormField[]
  initial?: Record<string, unknown>
  /** Values to start from that count as unsaved changes (a duplicate's copy). */
  prefill?: Record<string, unknown>
  /** For relation pickers: the resource whose `options` endpoint serves relation fields. */
  resource?: string
  /** For an action's input: the action whose `options` endpoint serves computed choices. */
  action?: string
  /** The record's relation labels: a read-only many field shows its chips by them. */
  labels?: Labels
  /** The record's `relations` sidecar, which the many-field editor starts from (none on create). */
  relations?: Record<string, unknown>
  /** The record's many fields cut at `max_items` (read-only chips say "and more"). */
  truncated?: string[]
  submitLabel: string
  busy?: boolean
  /** The submit waits for something outside the form (an action's dry run). */
  blocked?: boolean
  errors?: Record<string, string[]>
  /** Only send changed values (partial updates). */
  changedOnly?: boolean
  /** Lay fields out in one column (dialogs). */
  single?: boolean
  /** The submit button is red: the change can't be undone. */
  destructive?: boolean
  /**
   * A full-page form: fields in their panels' sections, a save bar stuck to the bottom of the
   * viewport with the unsaved-change count, ⌘S / Ctrl+S, and an error summary.
   */
  page?: boolean
  /** Told the number of fields whose value differs from `initial` whenever it changes. */
  onDirty?: (count: number) => void
  /** A `422`'s nested problems. */
  paths?: ErrorPath[]
  /** The resource's tabs and panels (a page form). */
  layout?: FormLayout
  /** The resource's fields, which conditions read their controllers' domains from. */
  all?: JsonSchema[]
  /** Where the record's stored files are served from (a record, or a page section). */
  files?: FileSource
  /** Every input disabled, no submit bar and no upload controls. */
  readOnly?: boolean
  /** The record's field links, for the values shown in an aside. */
  links?: Record<string, WireLink>
  /** The edited record's key, for write pickers (`purpose=set&id=`). */
  recordId?: string

  /**
   * Several submit buttons in place of the one `submitLabel` names; `onSubmit` is
   * told the clicked one's `key`.
   */
  /** `refused`: a submit this session can't use (it can't write): disabled, saying why. */
  submits?: { key: string; label: string; destructive?: boolean; primary?: boolean; target?: Landmark; refused?: boolean }[]
  /** A form that is never shown (a section's sizer) writes no landmarks. */
  unmarked?: boolean

  onSubmit: (values: Record<string, unknown>, submit?: string) => void
  /**
   * Set by the page from the moment any save starts (the form's, a preview's, an overwrite), before
   * a render can mark the form busy: the form and its elements refuse edits and submits meanwhile.
   */
  saving?: { readonly current: boolean }
  onCancel?: () => void
  /**
   * A "Preview changes" button beside the submit: it checks and builds the body exactly as the
   * submit does, then hands it here instead of to `onSubmit`.
   */
  onPreview?: (values: Record<string, unknown>) => void
  /** Told each time the person edits a value (a reset to a new `initial` isn't an edit). */
  onEdit?: () => void
  /** A resource's create or edit page: its bound panels and groups show their form elements. */
  formElements?: boolean
  /**
   * A read-only session (an impersonation that may not write): every field shows its value but
   * takes no edit (a text field is read-only, the rest disabled), Save and Preview are disabled with
   * the reason beside them, and form elements' edits are refused with `read_only`.
   */
  readOnlySession?: boolean
  /**
   * The form's screen (with `formElements`): an element that edits `fields` above the rest of the
   * form, named `label`, until it gives way.
   */
  screen?: FormScreen
}

/** A create or edit screen as the form gets it. */
export interface FormScreen {
  tag: string
  fields: readonly string[]
  label: string
}

/** The panel a screen's binding is drawn as: it names nothing (the screen is keyed by `SCREEN_BINDING`). */
const SCREEN_PANEL: FormPanel = { name: '', tab: null, columns: 2, aside: false, collapsed: false, description: null }

const NO_VALUES: Record<string, unknown> = {}

/** The draft a form holds: its values, and the text of fields whose text doesn't parse yet. */
interface DraftState {
  values: Record<string, unknown>
  drafts: Record<string, string>
}

/** `current` without `name` (the same object when it has none). */
function without<T>(current: Record<string, T>, name: string): Record<string, T> {
  if (!(name in current)) return current
  const { [name]: _dropped, ...rest } = current
  return rest
}

/** A value as a form element gets it: an exact integer copied and frozen, so the element can't change the draft's. */
const copyValue = (value: unknown): FormValue => (value instanceof ExactInteger ? Object.freeze(new ExactInteger(value.digits)) : (value as FormValue))

/** A deep, frozen copy of a field's schema: an element reads it, and can change neither the manifest's nor the next one's. */
function frozenCopy<T>(value: T): T {
  if (value instanceof ExactInteger) return Object.freeze(new ExactInteger(value.digits)) as T
  if (Array.isArray(value)) return Object.freeze(value.map(frozenCopy)) as T
  if (value !== null && typeof value === 'object') return Object.freeze(Object.fromEntries(Object.entries(value).map(([key, item]) => [key, frozenCopy(item)]))) as T
  return value
}

/** Each manifest field list's frozen member schemas, by mode and name. */
const frozenSchemas = new WeakMap<object, Map<string, JsonSchema>>()

const refuse = (code: Extract<FormResult, { ok: false }>['code']): FormResult => ({ ok: false, code })
const ACCEPTED: FormResult = Object.freeze({ ok: true })
/** The preview button's `data-submit`. */
const PREVIEW = 'preview'
const VALID = { invalid: false }
const INVALID = { invalid: true }
// Keep renders without server errors from looking like new validation results.
const NO_ERRORS: Record<string, string[]> = {}

/** Help text with its `backticked` parts as code, the way rustdoc writes them. */
function withCode(text: string): ReactNode {
  const parts = text.split(/`([^`\n]+)`/)
  if (parts.length === 1) return text
  return parts.map((part, index) => (index % 2 ? <code key={index} className="rounded bg-muted px-1 font-mono text-[0.92em]">{part}</code> : part))
}

/** Long text, Markdown, code, JSON, structs, repeaters, key-value and lists take the full width (tags and multi-selects don't). */
function fullWidth(field: FormField): boolean {
  const hints = field.schema['x-admin']
  const shape = shapeOf(field.schema)
  return hints?.kind === 'text' || hints?.kind === 'code' || hints?.kind === 'markdown' || Boolean(hints?.raw_json) || (shape ? shape !== 'tags' && shape !== 'multi_select' : primary(field.schema) === 'object' || primary(field.schema) === 'array')
}

const NO_PROBLEMS: Problem[] = []
const isEmpty = (value: unknown) => value === undefined || value === null || value === ''

/** The columns a field's condition reads. */
const columnsOf = (clause: { col?: string; items?: unknown[] } | null | undefined): string[] =>
  clause ? [...(clause.col ? [clause.col] : []), ...(clause.items ?? []).flatMap((item) => columnsOf(item as typeof clause))] : []

/** The browser's now for a toggle: an instant, a local date, or a local civil date-time. */
function stampNow(schema: JsonSchema): string {
  const now = new Date()
  const local = new Date(now.getTime() - now.getTimezoneOffset() * 60_000).toISOString()
  return schema.format === 'date' ? local.slice(0, 10) : schema.format === 'date-time-local' ? local.slice(0, 19) : now.toISOString()
}

/** The text a text-edited control starts with. */
function initialText(schema: JsonSchema, value: unknown): string {
  if (scalarDraft(schema)) return value === undefined || value === null ? '' : String(value)
  if (primary(schema) === 'array' && !schema['x-admin']?.raw_json) return Array.isArray(value) ? value.join(', ') : ''
  return value === undefined || value === null ? '' : JSON.stringify(value, null, 2)
}

/** Fields in their panels' order; fields without a panel come first, under "Details". */
export function sections<T>(items: T[], panel: (item: T) => string | null | undefined): { title: string; panel: boolean; items: T[] }[] {
  const out: { title: string; panel: boolean; items: T[] }[] = []
  const details: T[] = []
  for (const item of items) {
    const name = panel(item)
    if (!name) {
      details.push(item)
      continue
    }
    const section = out.find((candidate) => candidate.title === name)
    if (section) section.items.push(item)
    else out.push({ title: name, panel: true, items: [item] })
  }
  return details.length ? [{ title: t('form.details'), panel: false, items: details }, ...out] : out
}

const SECTION_STYLE = 'grid gap-x-5 gap-y-5'

/** The server's "N problems in this field." (`rule.problems`), in English or as the catalog words it. */
function isProblemsSummary(line: string): boolean {
  if (/^\d+ problems? in this field\.$/.test(line)) return true
  const count = Number(/\d+/.exec(line)?.[0])
  return Number.isFinite(count) && serverText('\u0000', 'rule.problems', { count }) === line
}

/** Controls edited as text (raw JSON, an action input's scalar list) are parsed only on submit; a shape never is. */
function textual(schema: JsonSchema): boolean {
  // A file value is an object, never edited as JSON text (nor an action's file list).
  if (schema['x-admin']?.kind === 'file' || uploadHints(schema)) return false
  return Boolean(schema['x-admin']?.raw_json) || (!shapeOf(schema) && (primary(schema) === 'object' || (primary(schema) === 'array' && !schema.items?.enum)))
}

/**
 * The scalars a form may hold as text that doesn't parse yet (a form element's draft, kept through
 * its fallback). A toggle's stamp is one too: the switch never writes a draft, and an element's
 * draft shows as text until it parses.
 */
const SCALAR_DRAFTS = new Set(['integer', 'float', 'decimal', 'date', 'time', 'date_time', 'timestamp'])
function scalarDraft(schema: JsonSchema): boolean {
  const hints = schema['x-admin']
  if (hints?.kind === 'file' || hints?.write_only || hints?.raw_json || uploadHints(schema) || shapeOf(schema)) return false
  return SCALAR_DRAFTS.has(memberKind(schema))
}

/** Whether a field's text is parsed on submit: a text-edited control's, or a scalar's draft. */
const drafted = (schema: JsonSchema) => textual(schema) || scalarDraft(schema)

/** A draft's value, or the native control's message for text that doesn't parse. */
function parseDraft(text: string, schema: JsonSchema): unknown {
  if (textual(schema)) return parseText(text, schema)
  const parsed = parseScalarDraft(schema, text, { exact: integerOrNumber })
  if (parsed.ok && !('draft' in parsed)) return parsed.value
  const kind = memberKind(schema)
  throw new Error(kind === 'integer' || kind === 'float' || kind === 'decimal' ? t('form.not_a_number', { value: text }) : t('form.invalid_value'))
}

function scalar(text: string, schema: JsonSchema): unknown {
  const type = primary(schema)
  if (type === 'integer' || type === 'number') {
    if (text === '' || Number.isNaN(Number(text))) throw new Error(t('form.not_a_number', { value: text }))
    return integerOrNumber(text)
  }
  if (type === 'boolean') {
    if (text !== 'true' && text !== 'false') throw new Error(t('form.not_true_or_false', { value: text }))
    return text === 'true'
  }
  return text
}

/** The submitted value of a text-edited field: omitted (`undefined`), `null`, or parsed. */
function parseText(text: string, schema: JsonSchema): unknown {
  if (text.trim() === '') return nullable(schema) ? null : primary(schema) === 'array' ? [] : undefined
  if (primary(schema) === 'array' && !schema['x-admin']?.raw_json) {
    return text.split(',').map((part) => part.trim()).filter((part) => part !== '').map((part) => scalar(part, schema.items ?? {}))
  }
  try {
    return parseExact(text)
  } catch {
    throw new Error(t('form.invalid_json'))
  }
}

/** The portable patterns a field's value must match (checked on blur; the server checks all). */
function patterns(schema: JsonSchema): { source: string; message: string }[] {
  return (schema['x-admin']?.rules ?? []).filter((rule) => rule.rule === 'pattern' && rule.portable && rule.source).map((rule) => ({ source: rule.source!, message: rule.message ? serverText(rule.message) : t('form.invalid_value') }))
}

export function SchemaForm({ fields: given, evaluation, version, review, initial = NO_VALUES, prefill, resource, action, labels, relations, truncated, submitLabel, busy, blocked, errors = NO_ERRORS, changedOnly, single, destructive, page, onDirty, onSubmit, onCancel, paths, layout, all, files, readOnly, submits, links, recordId, unmarked, onPreview, onEdit, formElements, readOnlySession, screen, saving }: Props) {
  // Field heading ids unique on the page: an inline create's form stacks over its parent's.
  const formId = useId()
  // A read-only form disables every input, and so does a session that can't write.
  const listed = useResource(resource)
  const today = useContext(FormDay)
  const [anchor, setAnchor] = useState(today)
  const [rules, setRules] = useState<ConditionState[]>()
  const [dayWarning, warn] = useState(false)
  useLayoutEffect(() => {
    if (review?.code === 'form_day_changed' && review.today) {
      setAnchor(review.today)
      setRules(review.conditions)
      warn(true)
    }
  }, [review])
  const fields = given.map(field => {
    const rule = rules?.find(c => c.field === field.name)
    if (rule) {
      const { visible_when, readonly_when, required_when } = rule
      field = { ...field, schema: { ...field.schema, 'x-admin': { ...field.schema['x-admin'], visible_when, readonly_when, required_when } } }
    }
    return readOnly || readOnlySession ? { ...field, disabled: true } : field
  })
  const sessionReason = useId()
  // Uploads in flight; submit and ⌘S wait for 0.
  const [uploading, setUploading] = useState(0)
  // A field element's `host.upload` counts as `FileInput`'s uploads do, so submit waits.
  const uploadField = async (slug: string, name: string, file: File) => {
    setUploading((count) => count + 1)
    try {
      return await uploadFile(slug, name, file)
    } finally {
      setUploading((count) => count - 1)
    }
  }
  const [values, setValues] = useState<Record<string, unknown>>({ ...initial, ...prefill })
  const [drafts, setDrafts] = useState<Record<string, string>>({})
  // The draft as edits left it: a form element's edits read it, so two in one tick both apply.
  const latest = useRef<DraftState>({ values, drafts })
  latest.current = { values, drafts }
  const bindingApi = useRef<BindingApi>(null)
  const [localErrors, setLocalErrors] = useState<Record<string, string>>({})
  const [submitErrors, setSubmitErrors] = useState(0)
  const [clearedServer, setClearedServer] = useState<Record<string, true>>({})
  useEffect(() => {
    setClearedServer({})
  }, [errors])
  const [unread, setUnread] = useState<Record<string, string>>({})
  const reportUnread = useCallback((entry: string, field: string | null) => setUnread((current) => (field === null ? without(current, entry) : { ...current, [entry]: field })), [])
  const unreadIn = (name: string) => Object.values(unread).includes(name)
  // A new `initial` (a Reload) remounts the structured editors, so their rows and item ids follow it.
  const [epoch, setEpoch] = useState(0)
  // The fields the user edited (prefilled ones count as edited), apart from
  // values that are still what the form started with.
  const touched = useRef(new Set<string>(Object.keys(prefill ?? {})))
  const tabs = layout?.tabs ?? []
  // The tab the person picked; until then, the one the form opened on (below, once `live` is known).
  const [chosenTab, setTab] = useState<string | null>(null)
  const form = useRef<HTMLFormElement>(null)
  // One subscription for every field's element; `isLive` per field.
  const defined = useDefinedVersion()
  // The field whose fallback holds focus, so its element takes focus when it replaces it.
  const focusedField = useRef<string | null>(null)

  // Only a new `initial` or `prefill` resets: a reset on mount would remount every control just
  // after a dialog focused the first one, dropping focus to the page.
  const started = useRef({ initial, prefill })
  // Each binding's choice between its element and the standard fields, for this draft's source.
  const decisions = useRef(new Map<BindingId, Decision>())
  const focusers = useRef(new Map<BindingId, Focuser>())
  // The form's screen owns its claimed fields while it is pending or custom; once it gives way they
  // join the rest of the form for this mount.
  const screenOn = Boolean(screen && formElements && page && resource && !action)
  const [screenState, setScreenState] = useState<BodyState>(screenOn ? 'pending' : 'native')
  const claimed = useMemo(() => new Set(screenOn ? screen!.fields : []), [screenOn, screen])
  // The person's switch: every binding of the form gives way with the screen.
  const [allNative, setAllNative] = useState(false)
  // Focus was in the screen when it gave way: it moves to a claimed field once they render.
  const refocusClaimed = useRef(false)
  useEffect(() => {
    if (started.current.initial === initial && started.current.prefill === prefill) return
    if (started.current.prefill !== prefill) {
      decisions.current.clear()
      // A new draft source mounts the screen again, pending, unless the person switched to the
      // standard fields, which holds for this form: the remainder never owns the claimed fields
      // while the screen does.
      if (!allNative) setScreenState(screenOn ? 'pending' : 'native')
    }
    started.current = { initial, prefill }
    setValues({ ...initial, ...prefill })
    setDrafts({})
    touched.current = new Set(Object.keys(prefill ?? {}))
    setLocalErrors({})
    setLocalNested({})
    setClearedServer({})
    setEpoch((count) => count + 1)
    setRules(undefined)
    setAnchor(today)
    warn(false)
  }, [initial, prefill])

  // The evaluation row is the body the form will send, as the kernel reads it: on
  // create, a writable non-null boolean controller is `false` until set (and is always sent).
  const schemas = all ?? fields.map((field) => field.schema)
  const controllers = new Set(schemas.flatMap((schema) => columnsOf(schema['x-admin']?.visible_when)))
  const sentFalse = (field: FormField) => !changedOnly && !field.disabled && controllers.has(field.name) && primary(field.schema) === 'boolean' && !nullable(field.schema)
  const defaults = changedOnly ? NO_VALUES : createDefaults(schemas)
  /** On create, whether `name` still starts from its declared default (not a record or a fill). */
  const fromDefault = (name: string) => name in defaults && exactJson(initial[name]) === exactJson(defaults[name])

  /** The field's element, when its tag is live. */
  const elementOf = (field: FormField): string | null => {
    const tag = field.schema['x-admin']?.element
    return tag && !field.asValue && isLive(tag) ? tag : null
  }
  /**
   * Whether the element shows: live, and no typed draft waits (on upgrade a draft that
   * parses moves into `values`; one that doesn't keeps the fallback, and its error, until it does),
   * nor text that can't be read yet.
   */
  const upgraded = (field: FormField): boolean => elementOf(field) !== null && !(field.name in drafts) && !unreadIn(field.name)
  useEffect(() => {
    const moved: Record<string, unknown> = {}
    for (const field of given) {
      if (!(field.name in drafts) || !elementOf(field)) continue
      try {
        moved[field.name] = drafted(field.schema) ? parseDraft(drafts[field.name], field.schema) : drafts[field.name]
      } catch {
        // The element waits for a draft that parses (or is cleared).
      }
    }
    const names = Object.keys(moved)
    if (!names.length) return
    const without = <T,>(current: Record<string, T>) => names.some((name) => name in current)
      ? Object.fromEntries(Object.entries(current).filter(([name]) => !names.includes(name)))
      : current
    setValues((current) => ({ ...current, ...moved }))
    setDrafts(without)
    // The draft's parse error goes with it.
    setLocalErrors(without)
  }, [defined, drafts, given])

  /**
   * The body for `list`, and why a field can't be sent. Submit sends it; the evaluation row is it
   * overlaid on the record (edit) or the declared defaults (create).
   */
  const serialize = (list: FormField[], draft?: Record<string, unknown>, state: DraftState = { values, drafts }) => {
    const out: Record<string, unknown> = {}
    const problems: Record<string, string> = {}
    for (const field of list) {
      if (field.disabled) continue
      let value = state.values[field.name]
      if (field.schema['x-admin']?.inline) {
        value = inlineBody(field.schema, value, initial[field.name])
        if (value !== undefined) out[field.name] = value
        continue
      }
      if (field.name in state.drafts && drafted(field.schema)) {
        try {
          value = parseDraft(state.drafts[field.name], field.schema)
        } catch (error) {
          problems[field.name] = (error as Error).message
          continue
        }
      }
      if (value === INVALID_ROWS) {
        problems[field.name] = t('form.fix_keys')
        continue
      }
      // Required while shown, on create and edit, whether or not this form changed it;
      // and while `required_when` holds on the draft (`draft`: only on submit, once the row is known),
      // on edit only when the edit changes the field or a controller (a legacy empty row stays editable).
      if ((field.schema['x-admin']?.required_when_visible || (draft && requiredNow(field, draft) && triggers(field, draft))) && isEmpty(value === undefined ? initial[field.name] : value)) {
        problems[field.name] = t('form.required')
        continue
      }
      // An untouched `Option<bool>` controller is omitted; the kernel applies the same default.
      if (!changedOnly && !touched.current.has(field.name) && fromDefault(field.name) && primary(field.schema) === 'boolean' && nullable(field.schema) && controllers.has(field.name)) continue
      if (value === undefined && (field.required || sentFalse(field)) && primary(field.schema) === 'boolean' && !nullable(field.schema) && !field.schema.enum) value = false
      if (changedOnly && exactJson(value) === exactJson(initial[field.name])) continue
      // An input emptied again over a stored value the form can't see, which can't be blank: the
      // stored value stays.
      if (changedOnly && value === '' && initial[field.name] === undefined && refusesBlank(field.schema)) continue
      if (value === undefined || (value === '' && field.required)) {
        if (field.required) problems[field.name] = t('form.required')
        continue
      }
      // A field cleared from its declared default is sent empty: left out, the server's default
      // would apply, and the row (and the kernel's conditions) would read that instead.
      if (!changedOnly && value === '' && fromDefault(field.name)) value = nullable(field.schema) ? null : ''
      // Any other empty optional input is left out, so the server's own value (a default, a slug) applies.
      else if (!changedOnly && (value === '' || (value === null && initial[field.name] === undefined))) continue
      const broken = typeof value === 'string' && value !== '' ? patterns(field.schema).find((pattern) => !matchesPattern(pattern.source, value as string)) : undefined
      if (broken) {
        problems[field.name] = broken.message
        continue
      }
      out[field.name] = value
    }
    return { out, problems }
  }
  // The row from every field's body, then again from the fields that row shows (a hidden field
  // isn't sent, so it reads as the record or its default). On create it overlays the declared
  // defaults, not `initial`: a `?fill` value the user cleared isn't sent, so it isn't read.
  const rowOf = (list: FormField[], state?: DraftState) => ({ ...(changedOnly ? initial : defaults), ...serialize(list, undefined, state).out })
  // An action's inputs carry no `x-admin.name`, so its controllers are found by the
  // field's own name (the lookup only: defaults stay the resource's).
  const named = all ?? fields.map((field) => (field.schema['x-admin']?.name ? field.schema : { ...field.schema, 'x-admin': { ...field.schema['x-admin'], name: field.name } }))
  /** The evaluation row of `state`: the body, then again from the fields that body shows. */
  const rowFor = (state?: DraftState) => {
    const first = rowOf(fields, state)
    return rowOf(fields.filter((field) => visible(field.schema, named, first)), state)
  }
  const row = rowFor()
  // Read-only while the clause holds on the stored values (edit; a value outside its
  // domain counts, as the kernel's) or on the draft (create). A disabled field isn't sent.
  const held = (field: FormField, draftRow: Record<string, unknown> = row) => {
    const clause = field.schema['x-admin']?.readonly_when
    if (!clause) return false
    const result = condition(clause, named, changedOnly ? initial : draftRow)
    return result === true || (changedOnly && result === 'invalid')
  }
  /** A write picker's purpose, record and the draft's controller values. */
  const pickerOf = (field: FormField, draftRow: Record<string, unknown> = row): WritePicker | undefined => {
    const meta = field.schema['x-admin']?.picker
    if (!meta || (changedOnly && recordId === undefined)) return undefined
    return { purpose: changedOnly ? 'set' : 'create', id: changedOnly ? recordId : undefined, with: Object.fromEntries(meta.with.map((column) => [column, draftRow[column] ?? null])) }
  }
  /** Whether the draft triggers `field`'s `required_when` (always on create; on edit, a change to it or a controller). */
  const triggers = (field: FormField, draft: Record<string, unknown>) => {
    const clause = field.schema['x-admin']?.required_when
    if (!changedOnly || !clause) return true
    const changed = (name: string) => exactJson(draft[name] ?? null) !== exactJson(initial[name] ?? null)
    return changed(field.name) || columnsOf(clause).some(changed)
  }
  /** Required while `required_when` holds on `draft` (an invalid operand: the server decides). */
  const requiredNow = (field: FormField, draft: Record<string, unknown>) => {
    const clause = field.schema['x-admin']?.required_when
    return Boolean(clause) && condition(clause!, named, draft) === true
  }
  /** The fields `state` shows, each disabled while its `readonly_when` holds. */
  const liveFor = (state?: DraftState) => {
    const draftRow = state ? rowFor(state) : row
    return { draftRow, list: fields.filter((field) => visible(field.schema, named, draftRow)).map((field) => (!field.disabled && held(field, draftRow) ? { ...field, disabled: true } : field)) }
  }
  const live = liveFor().list
  const watchNames = evaluation?.evaluates_on
  const data: Record<string, unknown> = {}
  let invalid = false
  const inputs = watchNames?.map(name => {
    const field = live.find(f => f.name === name)
    if (!field || field.disabled) return initial[name]
    let value = values[name]
    if (name in drafts && drafted(field.schema)) {
      try { value = parseDraft(drafts[name], field.schema) } catch { invalid = true }
    }
    if (value === INVALID_ROWS || unreadIn(name)) invalid = true
    if (field.schema['x-admin']?.inline) {
      const lines = inlineBody(field.schema, value, initial[name])
      if (lines !== undefined) data[name] = lines
      return (value as { rows?: unknown[] } | undefined)?.rows?.length ? value : undefined
    }
    if ((value !== undefined || touched.current.has(name)) && (!changedOnly || exactJson(value) !== exactJson(initial[name]))) data[name] = value ?? null
    return value
  })
  const populated = inputs?.some(value => !isEmpty(value)) || watchNames?.some(n => touched.current.has(n))
  const evaluationState = useEvaluation(resource, recordId, version, epoch, !invalid && populated ? inputs : undefined, data, reply => {
    if (anchor && reply.today !== anchor) {
      const affected = reply.conditions.some(c => {
        const f = fields.find(f => f.name === c.field)
        return f && (visible(f.schema, named, row) !== c.visible || held(f) !== c.readonly || (c.visible && c.required_when != null && requiredNow(f, row) !== c.required))
      })
      if (affected) warn(true)
      setAnchor(reply.today)
    }
    setRules(reply.conditions)
  })
  const dependent = (name: string) => evaluation?.choices.some(c => c.field === name)
  const options = (name: string) => evaluationState.reply?.choices.find(c => c.field === name)?.options as Choice[] | undefined
  const displays: FormField[] = (evaluation?.derived ?? []).map(d => ({ name: d.name, disabled: true, required: false, asValue: true, schema: { title: d.label, 'x-admin': { name: d.name, panel: d.panel, tab: d.tab } } }))
  // The screen's members are its claimed fields that are live now; the rest of the form is the remainder.
  const members = live.filter((field) => !field.asValue && claimed.has(field.name))
  const owns = screenState !== 'native' && members.length > 0
  const owned = (name: string) => owns && claimed.has(name)
  const remainder = [...(owns ? live.filter((field) => field.asValue || !claimed.has(field.name)) : live), ...displays]
  const nested = useMemo(() => {
    const out: Record<string, Problem[]> = {}
    for (const entry of paths ?? []) (out[entry.field] ??= []).push({ path: entry.path, message: entry.message })
    return out
  }, [paths])
  // A field's problems by current path once its editor moved or cleared some, so
  // the summary, the tab badges and focus follow the inline editor (kept for this `422` only).
  const [moved, setMoved] = useState<{ from: Record<string, Problem[]>; byField: Record<string, Problem[]> }>({ from: nested, byField: {} })
  // The nested problems this form found itself, until the next submit; they follow their rows too.
  const [localNested, setLocalNested] = useState<Record<string, Problem[]>>({})
  const problemsOf = (name: string): Problem[] => localNested[name] ?? (moved.from === nested ? moved.byField[name] : undefined) ?? nested[name] ?? NO_PROBLEMS
  const onProblems = (name: string) => (list: Problem[]) => {
    const local = name in localNested
    if (local) setLocalNested((current) => ({ ...current, [name]: list }))
    // The server's own are older than these, and their rows have moved since.
    setMoved((current) => ({ from: nested, byField: { ...(current.from === nested ? current.byField : {}), [name]: local ? [] : list } }))
  }
  // A field's own messages: the generated "N problems in this field." gives way to its paths.
  const ownErrors = (name: string) => (errors[name] ?? []).filter((line) => !(nested[name] && isProblemsSummary(line)))

  const blank = isEmpty
  const isDirty = (field: FormField) => {
    if (field.disabled) return false
    if (unreadIn(field.name)) return true
    if (field.name in drafts) return drafts[field.name] !== initialText(field.schema, initial[field.name])
    const [now, then] = [values[field.name], initial[field.name]]
    return !(then === undefined && blank(now)) && exactJson(now) !== exactJson(then)
  }
  const dirty = live.filter(isDirty).length
  const reported = useRef(-1)
  useEffect(() => {
    if (reported.current === dirty) return
    reported.current = dirty
    onDirty?.(dirty)
  }, [dirty, onDirty])

  /** "Variants › #4 › SKU", by the shape's titles. */
  const pathLabel = (field: FormField, path: Path) => {
    let schema = field.schema.properties?.rows ?? field.schema
    const parts = [field.schema.title ?? humanLabel(field.name)]
    for (const segment of path) {
      const next: JsonSchema = typeof segment === 'number' ? schema.items ?? {} : schema.properties?.[segment] ?? {}
      parts.push(typeof segment === 'number' ? `#${segment + 1}` : next.title ?? (schema.properties ? humanLabel(segment) : segment))
      schema = next
    }
    return parts.join(' › ')
  }
  const messages = [
    ...live.flatMap((field) => {
      const focusable = !field.disabled && !field.asValue
      const deep = localErrors[field.name] ? [] : problemsOf(field.name)
      const message = localErrors[field.name] ?? (ownErrors(field.name).join(' ') || undefined)
      return [
        ...(message ? [{ name: field.name, path: [] as Path, label: field.schema.title ?? humanLabel(field.name), focusable, message }] : []),
        ...deep.map((problem) => ({ name: field.name, path: problem.path, label: pathLabel(field, problem.path), focusable, message: problem.message })),
      ]
    }),
    ...Object.entries(errors)
      .filter(([name]) => !live.some((field) => field.name === name))
      .map(([name, list]) => ({ name, path: [] as Path, label: humanLabel(name), focusable: false, message: list.join(' ') })),
  ]
  const tabOfField = (name: string) => tabOf((fields.find((field) => field.name === name) ?? displays.find(f => f.name === name))?.schema['x-admin'], layout)
  // While the screen owns its fields, the tabs, their badges and the first tab follow the remainder.
  const holdsLive = (key: string) => remainder.some((field) => tabOfField(field.name) === key)
  // A tab with nothing to fill in now (every field hidden on this surface, or by a condition) isn't
  // offered: the form opens on the first tab that has something, and the active tab stays in the bar,
  // even emptied by a condition, until the person leaves it.
  const [opened] = useState(() => tabs.find((candidate) => holdsLive(candidate.key))?.key ?? tabs[0]?.key ?? null)
  const tab = chosenTab ?? opened
  const barTabs = tabs.filter((candidate) => candidate.key === tab || holdsLive(candidate.key))
  // The shown fields' tags (by `visible_when`, on the active tab) count as mounted seams for the
  // undefined-tag warning.
  useWatched(remainder.flatMap((field) => (field.asValue || (page && tabs.length > 1 && tabOfField(field.name) !== tab) ? [] : (field.schema['x-admin']?.element ?? []))))
  // The read-only values drawn now (shown by `visible_when`, in an aside or on the active tab): one
  // liveness check for all of their display elements, and no undefined-tag warning for the rest.
  const offTab = (name: string) => {
    const target = tabOfField(name)
    return page && tabs.length > 1 && target !== null && target !== tab
  }
  const asideDisplay = useDisplays(live.filter((field) => field.asValue && !offTab(field.name)).map((field) => field.schema))
  // The summary (and a `422`) switches to the field's tab before focusing it.
  const focus = async (name: string, path: Path = []) => {
    // A field the screen owns is in the screen, whatever its tab.
    if (owned(name) && focusers.current.get(SCREEN_BINDING)?.(name, path)) return true
    const target = tabOfField(name)
    if (target && target !== tab) {
      setTab(target)
      await new Promise((resolve) => setTimeout(resolve))
    }
    let scope = [...(form.current?.querySelectorAll<HTMLElement>('[data-field]') ?? [])].find((element) => element.dataset.field === name)
    // A member of a form element's binding: the binding routes it.
    if (!scope) for (const into of focusers.current.values()) if (into(name, path)) return true
    for (const segment of path) scope = [...(scope?.querySelectorAll<HTMLElement>('[data-path]') ?? [])].find((element) => element.dataset.path === String(segment)) ?? scope
    // A panel the person closed opens again to show the field.
    for (let details = scope?.closest('details'); details; details = details.parentElement?.closest('details')) details.open = true
    // An upgraded field's element takes focus through its shadow root.
    const control = scope?.querySelector<HTMLElement>(`input:not([type=hidden]):not([hidden]):enabled, select:enabled, textarea:enabled, [${ELEMENT_MARK}]`)
      ?? scope?.querySelector<HTMLElement>(FOCUSABLE)
    return control && focusInto(control)
  }
  const saveBar = useRef<HTMLDivElement>(null)
  useBottomInset(saveBar, page && !readOnly)
  const summary = useRef<HTMLDivElement>(null)
  // Each rejected submission should move focus, even if the messages repeat.
  // Clearing or fixing an error on edit/blur leaves keyboard focus alone.
  useEffect(() => {
    const firstInvalid = async () => {
      for (const { focusable, name, path } of messages) {
        if (focusable && await focus(name, path)) return
      }
      summary.current?.focus()
    }
    if (messages.length) void firstInvalid()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [errors, paths, submitErrors])

  // Nobody is left on a tab the screen emptied: the form moves to the first tab with a field left.
  useEffect(() => {
    if (!owns || tab === null || holdsLive(tab)) return
    const first = tabs.find((candidate) => holdsLive(candidate.key))
    if (first) setTab(first.key)
  })
  /** The bound panels and groups whose every field in this form the screen claims. */
  const covered = () =>
    (layout?.panels ?? []).filter((panel) => {
      const own = fields.filter((field) => !field.asValue && field.schema['x-admin']?.panel === panel.name)
      return panel.form_element && own.length > 0 && own.every((field) => claimed.has(field.name))
    })
  const onScreenState = (state: BodyState, cause: NativeCause | null, focused: boolean) => {
    if (state === 'native') {
      // After the deadline the groups the screen covered show their standard fields at once (a
      // second wait would double it); after a decline or a failure they try their own elements.
      if (cause === 'deadline') for (const panel of covered()) decisions.current.set(panel.name, 'native')
      if (cause === 'switch') {
        for (const panel of layout?.panels ?? []) if (panel.form_element) decisions.current.set(panel.name, 'native')
        setAllNative(true)
      }
      refocusClaimed.current = focused
    }
    setScreenState(state)
  }
  // Focus that was in the screen goes to its first field with a problem, else its first field, as
  // the summary would move it, once those fields render where they now belong.
  useEffect(() => {
    if (screenState !== 'native' || !refocusClaimed.current) return
    refocusClaimed.current = false
    const first = members.find(hasError) ?? members[0]
    if (first) focus(first.name)
  }, [screenState])

  useEffect(() => {
    if (!page) return
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (!(event.metaKey || event.ctrlKey) || busy || document.querySelector('[role=dialog]')) return
      if (event.key === 's' || event.key === 'S' || event.key === 'Enter') {
        event.preventDefault()
        form.current?.requestSubmit()
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [page, busy])

  // ⌘↵ / Ctrl+Enter submits a non-page form from anywhere in its dialog (focus may be on the dialog
  // itself when the form has no fields) or, outside a dialog, from inside the form.
  useEffect(() => {
    if (page || !form.current) return
    const scope: HTMLElement = form.current.closest('[role=dialog]') ?? form.current
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (event.key !== 'Enter' || !(event.metaKey || event.ctrlKey)) return
      event.preventDefault()
      if (!busy) form.current?.requestSubmit()
    }
    scope.addEventListener('keydown', onKey)
    return () => scope.removeEventListener('keydown', onKey)
  }, [page, busy])

  const onKeyDown = (event: KeyboardEvent<HTMLFormElement>) => {
    const target = event.target as HTMLElement
    if (page && event.key === 'Enter' && !event.metaKey && !event.ctrlKey && target.tagName === 'INPUT') event.preventDefault()
  }

  const set = (name: string, value: unknown) => {
    // A read-only control takes no typing, but a script can still fire its change event.
    if (readOnlySession) return
    touched.current.add(name)
    setValues((current) => ({ ...current, [name]: value }))
    setLocalErrors((current) => without(current, name))
    setClearedServer((current) => (current[name] ? current : { ...current, [name]: true }))
    onEdit?.()
  }

  /** `data-path` steps as a problem's path: an array's are positions, an object's keys. */
  const pathOf = (field: FormField, steps: string[]): Path => {
    let schema: JsonSchema = field.schema.properties?.rows ?? field.schema
    return steps.map((step) => {
      const list = schema.items !== undefined
      schema = (list ? schema.items : schema.properties?.[step]) ?? {}
      return list ? Number(step) : step
    })
  }
  /** Whether the body `sent` for `field` holds the value at `path`: a kept inline row sends only what changed. */
  const sends = (field: FormField, sent: unknown, path: Path) => {
    if (sent === undefined) return false
    if (!field.schema['x-admin']?.inline || path.length < 2) return true
    const row = (sent as { rows: Record<string, unknown>[] }).rows[path[0] as number]
    return row !== undefined && String(path[1]) in row
  }

  const submit = (event: FormEvent) => {
    event.preventDefault()
    if (busy || saving?.current || blocked || uploading > 0 || readOnly || readOnlySession) return
    // A hidden field isn't sent, even if it was edited before it was hidden. The latest
    // state: a form element's edit may not have rendered yet when the save starts.
    const { draftRow, list } = liveFor(latest.current)
    const { out, problems } = serialize(list, draftRow, latest.current)
    const deep: Record<string, Problem[]> = {}
    for (const { name, path: steps, message, unread, control } of nativeProblems(form.current)) {
      const field = list.find((candidate) => candidate.name === name)
      // An extension's own control, in no field: only the browser can point at it.
      if (!field) {
        control.reportValidity()
        return
      }
      const path = pathOf(field, steps)
      // A stored value that breaks a rule and isn't sent is the server's to leave alone. Text that
      // reads as nothing is always a problem: the form would send a value nobody typed.
      if (!unread && !(field.name in problems) && !sends(field, out[field.name], path)) continue
      if (path.length) (deep[field.name] ??= []).push({ path, message })
      else if (unread || !(field.name in problems)) problems[field.name] = message
    }
    setLocalNested(deep)
    setLocalErrors(problems)
    if (Object.keys(problems).length || Object.keys(deep).length) {
      setSubmitErrors((count) => count + 1)
      return
    }
    const submitter = (event.nativeEvent as SubmitEvent).submitter?.getAttribute('data-submit')
    if (submits?.find((one) => one.key === (submitter ?? submits[0]?.key))?.refused) return
    evaluationState.cancel()
    if (anchor) formDays.set(out, anchor)
    if (submitter === PREVIEW && onPreview) onPreview(out)
    else onSubmit(out, submitter ?? submits?.[0]?.key)
  }

  /** A scalar's draft that parses becomes its value when its text input loses focus. */
  const commitDraft = (field: FormField) => {
    if (!(field.name in drafts) || !scalarDraft(field.schema)) return
    let value: unknown
    try {
      value = parseDraft(drafts[field.name], field.schema)
    } catch {
      return
    }
    set(field.name, value)
    const without = <T,>(current: Record<string, T>) => {
      if (!(field.name in current)) return current
      const { [field.name]: _dropped, ...rest } = current
      return rest
    }
    setDrafts(without)
    setLocalErrors(without)
  }
  const checkPattern = (field: FormField) => {
    const value = values[field.name]
    if (typeof value !== 'string' || value === '') return
    const broken = patterns(field.schema).find((pattern) => !matchesPattern(pattern.source, value))
    setLocalErrors((current) => {
      if (!broken) return without(current, field.name)
      return current[field.name] === broken.message ? current : { ...current, [field.name]: broken.message }
    })
  }
  const placeholderOf = (field: FormField): string | undefined => {
    const hints = field.schema['x-admin']
    if (hints?.slug_from) {
      const source = values[hints.slug_from]
      return (typeof source === 'string' && slug(source)) || t('form.automatic')
    }
    // Only on create: on edit the stored value stays as it is.
    if (field.serverDefault) return t('form.automatic')
    return undefined
  }

  /** A struct's or a repeater item's property, with the same controls (a nested list is tags or a multi-select). */
  const leaf: Leaf = (name, schema, value, onChange, problems, disabled, line) => {
    const list = primary(schema) === 'array'
    const shaped = list ? { ...schema, 'x-admin': { ...schema['x-admin'], kind: schema.items?.enum ? ('multi_select' as const) : ('tags' as const) } } : schema
    const Wrapper = list ? 'div' : 'label'
    return (
      <Wrapper key={name} data-path={name} className="block min-w-0 space-y-1">
        <span className="text-xs font-medium">{schema.title ?? humanLabel(name)}</span>
        <FieldState.Provider value={problems.length > 0 ? INVALID : VALID}>
          <Control field={{ name, schema: shaped, required: false, disabled, help: true }} value={value} draft={undefined} resource={line?.resource} labels={line?.labels} owner={line && { purpose: line.id === undefined ? 'create' : 'set', id: line.id }} leaf={leaf} problems={problems} onChange={onChange} onDraft={() => undefined} />
        </FieldState.Provider>
        {schema.description && <span className="block text-xs text-muted-foreground">{schema.description}</span>}
        {problems.length > 0 && <span className="block text-xs font-medium text-critical">{problems.map((problem) => problem.message).join(' ')}</span>}
      </Wrapper>
    )
  }
  const hasError = (field: FormField) => Boolean(localErrors[field.name] || ownErrors(field.name).length || problemsOf(field.name).length)
  // A dialog or a page section is one grid of one or two columns, whatever the fields' panels ask.
  const compact = page ? undefined : single ? 'single' : 'double'
  /** One field in its card's grid; `panel` is the card's (`null` outside panels and in a dialog). */
  const status = evaluationState.error || evaluationState.cancelled
    ? <span role="alert">{evaluationState.error} <button type="button" className="underline" disabled={busy} onClick={evaluationState.retry}>{t('form.retry')}</button></span>
    : !evaluationState.reply && <span role="status">{t('form.pending')}</span>
  const renderField = (field: FormField, panel: FormPanel | null) => {
    if (displays.includes(field)) {
      const result = evaluationState.reply?.derived.find(d => d.name === field.name)
      return <div key={field.name} data-derived={field.name} className="space-y-1.5 text-sm font-medium">{field.schema.title}<output className="block text-base" aria-live="polite">{result ? result.value ?? '—' : status}</output></div>
    }
    // A value in an aside, with its display and the record's sidecars.
    if (field.asValue) {
      const hints = field.schema['x-admin']
      const value = values[field.name]
      const many = hints?.relation_kind === 'many'
      const target = hints?.relation?.target_resource
      const label = !many && target && value !== null && value !== undefined ? labels?.[field.name]?.[display(value)] : undefined
      const body = many || !resource ? undefined : displayBody(asideDisplay(field.schema), values, field.schema, { resource, recordId: changedOnly ? (recordId ?? null) : null, placement: 'aside' })
      return (
        <div key={field.name} data-field={field.name} {...mark(unmarked ? undefined : `field:${field.name}`)} data-aside-value className={cn('block min-w-0 space-y-1.5', spanClass(hints, false, panel, compact))}>
          <span className="block text-sm font-medium">{field.schema.title ?? humanLabel(field.name)}</span>
          <div className="min-w-0 text-sm break-words [&_time]:whitespace-normal">
            {many ? (
              <Chips keys={value} labels={labels?.[field.name] as Record<string, unknown> | undefined} truncated={truncated?.includes(field.name)} />
            ) : (
              <Value value={value} schema={field.schema} full label={label} href={label !== undefined && target ? spaPath.record(target, display(value)) : undefined} link={links?.[field.name]} file={files} body={body} />
            )}
          </div>
          {field.help && hints?.help && <span className="block text-xs text-muted-foreground">{hints.help}</span>}
        </div>
      )
    }
    // The generated summary stays under the field while it has nested problems.
    const serverMessage = clearedServer[field.name] ? undefined : ((problemsOf(field.name).length ? errors[field.name] : ownErrors(field.name))?.join(' ') || undefined)
    const message = localErrors[field.name] ?? serverMessage
    const hints = field.schema['x-admin']
    // An action file input's `description` is for agents; its `help` is the author's text.
    const upload = uploadHints(field.schema)
    const help = upload ? upload.help : field.help ? hints?.help : field.schema.description
    // A composite editor is a group labelled by the field's name, so a click inside never re-targets its first input.
    const composite = Boolean(shapeOf(field.schema) || hints?.inline) || hints?.display?.type === 'markdown' || hints?.kind === 'markdown'
    // An upgraded element is a group labelled by the heading, never inside a <label>.
    const element = !hints?.dependent_options && upgraded(field) ? elementOf(field) : null
    // A file control is a group of buttons, never inside a <label> (a click on its text would press one).
    const group = hints?.dependent_options || dependent(field.name) || Boolean(element) || composite || grouped(field, resource, action)
    const Wrapper = group || hints?.kind === 'file' || upload ? 'div' : 'label'
    const id = `${formId}field-${field.name}`
    const required = Boolean(field.required || hints?.required_when_visible || requiredNow(field, row))
    // The control names its help and its error as its description, and says when it is invalid.
    const describedBy = [message && `${id}-error`, help && `${id}-help`].filter(Boolean).join(' ') || undefined
    const selected = values[field.name]
    const control = hints?.dependent_options ? (
      <div className="flex items-center gap-2 text-sm">
        <output>{display(selected)}</output>
        {!field.disabled && !busy && nullable(field.schema) && !isEmpty(selected) && <button type="button" onClick={() => set(field.name, null)}>{t('form.clear')}</button>}
        {listed?.abilities.update && !field.disabled && <Link className="underline" to={spaPath.list(listed.slug)}>{t('form.choose_record', { field: field.schema.title ?? humanLabel(field.name) })}</Link>}
      </div>
    ) : dependent(field.name) ? (
      <LocalChoices choices={options(field.name)} value={selected} disabled={field.disabled || Boolean(busy)} canBeNull={nullable(field.schema)} onChange={value => set(field.name, value)} status={status} />
    ) : (
      <UnreadField.Provider key={`${field.name}:${epoch}`} value={field.name}>
      <Control
        field={field}
        busy={Boolean(busy)}
        value={values[field.name]}
        draft={drafts[field.name]}
        resource={resource}
        action={action}
        labels={labels}
        relations={relations}
        truncated={truncated}
        base={initial[field.name]}
        files={files}
        onUploading={(delta) => setUploading((count) => count + delta)}
        placeholder={placeholderOf(field)}
        picker={pickerOf(field)}
        owner={action || (changedOnly && recordId === undefined) ? undefined : { purpose: changedOnly ? 'set' : 'create', id: changedOnly ? recordId : undefined }}
        record={recordId}
        leaf={leaf}
        // The current mapping, so an editor that remounts (hidden, then shown) starts from it.
        problems={problemsOf(field.name)}
        onProblems={onProblems(field.name)}
        onBlur={() => {
          commitDraft(field)
          checkPattern(field)
        }}
        onChange={(value) => {
          set(field.name, value)
          setDrafts((current) => without(current, field.name))
        }}
        onDraft={(text) => {
          if (readOnlySession) return
          touched.current.add(field.name)
          setDrafts((current) => ({ ...current, [field.name]: text }))
          setLocalErrors((current) => without(current, field.name))
          setClearedServer((current) => (current[field.name] ? current : { ...current, [field.name]: true }))
          onEdit?.()
        }}
      />
      </UnreadField.Provider>
    )
    const tag = field.schema['x-admin']?.element
    return (
      <Wrapper
        key={field.name}
        data-field={field.name}
        {...mark(unmarked ? undefined : `field:${field.name}`)}
        role={group ? 'group' : undefined}
        aria-labelledby={group ? id : undefined}
        aria-describedby={group ? describedBy : undefined}
        className={cn('block min-w-0 space-y-1.5', spanClass(hints, fullWidth(field), panel, compact))}
        onFocus={tag && !element ? () => { focusedField.current = field.name } : undefined}
        onBlur={tag && !element ? (event: { relatedTarget: EventTarget | null; currentTarget: HTMLElement }) => {
          // Focus that left for nowhere (the page) left too.
          if (!event.currentTarget.contains(event.relatedTarget as Node | null)) focusedField.current = null
        } : undefined}
      >
            <span id={id} className="text-sm font-medium">
              {field.schema.title ?? humanLabel(field.name)}
              {required && <span aria-hidden="true" className="text-critical"> *</span>}
            </span>
            <FieldLabel.Provider value={group || upload ? id : undefined}>
            <FieldState.Provider value={{ labelledBy: id, invalid: Boolean(message), describedBy, required }}>
            {element ? (
              <FieldElement
                key={`${field.name}:${epoch}`}
                tag={element}
                fallback={control}
                value={values[field.name]}
                schema={field.schema}
                disabled={field.disabled || Boolean(busy)}
                readOnly={Boolean(readOnly) || Boolean(readOnlySession) || held(field) || Boolean(given.find((candidate) => candidate.name === field.name)?.disabled)}
                invalid={Boolean(message)}
                required={required}
                labels={labels?.[field.name] ?? null}
                // Only an element that replaces `FileInput` (Control's file branch) uploads.
                // A disabled field (a read-only form or session) refuses without sending the file, as its own input does.
                upload={!action && hints?.kind === 'file' && resource ? (file) => (field.disabled ? Promise.reject(new HostError('unavailable')) : uploadField(resource, field.name, file)) : undefined}
                context={{ resource: resource ?? null, action: action ?? null, recordId: !action && changedOnly ? recordId ?? null : null, field: field.name, mode: action ? 'action' : changedOnly ? 'edit' : 'create' }}
                refocus={() => focusedField.current === field.name && (!document.activeElement || document.activeElement === document.body)}
                onChange={(value) => {
                  set(field.name, value)
                  setDrafts((current) => without(current, field.name))
                }}
              />
            ) : control}
            </FieldState.Provider>
            </FieldLabel.Provider>
            {help && <span id={`${id}-help`} className="block text-xs text-muted-foreground">{withCode(help)}</span>}
            {message && <span id={`${id}-error`} className="block text-xs font-medium text-critical">{message}</span>}
      </Wrapper>
    )
  }
  // Form elements: bound panels and groups of a resource's create and edit page.
  const binds = Boolean(formElements && page && resource && !action)
  const mode = changedOnly ? 'edit' : 'create'
  if (binds) {
    const membersOf = (list: FormField[], binding: BindingId) => list.filter((field) => !field.asValue && (binding === SCREEN_BINDING ? claimed.has(field.name) : field.schema['x-admin']?.panel === binding))
    const memberOf = (panel: BindingId, name: string) => {
      const { draftRow, list } = liveFor(latest.current)
      return { draftRow, field: membersOf(list, panel).find((member) => member.name === name) }
    }
    const schemaOf = (field: FormField): JsonSchema => {
      const source = all ?? given
      let cached = frozenSchemas.get(source)
      if (!cached) frozenSchemas.set(source, (cached = new Map()))
      const key = `${mode}:${field.name}`
      if (!cached.has(key)) cached.set(key, frozenCopy(field.schema))
      return cached.get(key)!
    }
    const providedOf = (name: string) => dependent(name) ? options(name) ?? null : peek<{ data: Choice[] }>(fieldOptionsKey(resource!, name))?.data ?? null
    const choiceLabelOf = (field: FormField, value: unknown, remembered: ReadonlyMap<string, ReadonlyMap<string, string>>): string | null => {
      if (value === undefined || value === null) return null
      const hints = field.schema['x-admin']
      const handed = remembered.get(field.name)?.get(scalarKey(value)) ?? null
      if (hints?.relation) {
        const known = labels?.[field.name]?.[display(value)]
        return known === undefined || known === null ? handed : String(known)
      }
      if (dependent(field.name) || hints?.options === 'dynamic') return providedOf(field.name)?.find((choice) => String(choice.value) === String(value))?.label ?? handed
      if (field.schema.enum) return optionLabel(field.schema, value)
      return null
    }
    const errorsOf = (name: string) => {
      if (localErrors[name]) return [Object.freeze({ path: Object.freeze([]), message: localErrors[name] })]
      const own = ownErrors(name)
      return [
        ...(own.length ? [Object.freeze({ path: Object.freeze([]), message: own.join(' ') })] : []),
        ...problemsOf(name).map((problem) => Object.freeze({ path: Object.freeze([...problem.path]), message: problem.message })),
      ]
    }
    const contextOf = (field: FormField, draftRow: Record<string, unknown>) => ({ picker: Boolean(pickerOf(field, draftRow)), placeholder: placeholderOf(field) !== undefined, exact: integerOrNumber })
    const availability = (panel: BindingId, name: string) => {
      const { draftRow, field } = memberOf(panel, name)
      const write = field && field.schema['x-admin']?.relation ? pickerOf(field, draftRow) : undefined
      const scope = dependent(name) ? evaluationState.signature ?? '' : write ? exactJson(write) : ''
      const code = !field ? 'unavailable' : readOnlySession ? 'read_only' : field.disabled ? 'not_writable' : null
      return { code, scope } as const
    }
    bindingApi.current = {
      busy: Boolean(busy || saving?.current),
      readOnly: Boolean(readOnlySession),
      entries: (panel, remembered) =>
        Object.fromEntries(
          membersOf(live, panel).map((field) => {
            const hints = field.schema['x-admin']
            const value = values[field.name]
            const entry: Record<string, unknown> = {
              name: field.name,
              label: field.schema.title ?? humanLabel(field.name),
              draft: drafts[field.name] ?? null,
              schema: schemaOf(field),
              writable: !field.disabled && !readOnlySession,
              required: Boolean(field.required || hints?.required_when_visible || requiredNow(field, row)),
              dirty: isDirty(field),
              choiceLabel: choiceLabelOf(field, value, remembered),
              errors: Object.freeze(errorsOf(field.name)),
            }
            if (value !== undefined) entry.value = copyValue(value)
            return [field.name, Object.freeze(entry) as unknown as FormFieldState]
          }),
        ),
      edit: (panel, name, change, pending) => {
        const state = latest.current
        const { draftRow, field } = memberOf(panel, name)
        if (!field) return refuse('unavailable')
        if (readOnlySession) return refuse('read_only')
        if (busy || saving?.current || pending) return refuse('busy')
        if (field.disabled) return refuse('not_writable')
        let next: DraftState
        let parsed = true
        if (change.kind === 'reset') {
          const start: Record<string, unknown> = { ...initial, ...prefill }
          next = { values: name in start ? { ...state.values, [name]: start[name] } : without(state.values, name), drafts: without(state.drafts, name) }
          if (prefill && name in prefill) touched.current.add(name)
          else touched.current.delete(name)
        } else {
          const context = contextOf(field, draftRow)
          const checked: Checked = change.kind === 'set' ? checkSet(field.schema, change.value, context) : typeof change.text === 'string' ? parseScalarDraft(field.schema, change.text, context) : { ok: false, code: 'invalid_value' }
          if (!checked.ok) return refuse(checked.code)
          touched.current.add(name)
          if ('draft' in checked) {
            parsed = false
            next = { values: state.values, drafts: { ...state.drafts, [name]: checked.draft } }
          } else {
            next = { values: { ...state.values, [name]: checked.value }, drafts: without(state.drafts, name) }
          }
        }
        latest.current = next
        setValues((current) => (name in next.values ? { ...current, [name]: next.values[name] } : without(current, name)))
        setDrafts((current) => (name in next.drafts ? { ...current, [name]: next.drafts[name] } : without(current, name)))
        if (parsed) {
          setLocalErrors((current) => without(current, name))
          setClearedServer((current) => (current[name] ? current : { ...current, [name]: true }))
        }
        onEdit?.()
        return ACCEPTED
      },
      plan: (panel, name, text) => {
        const { draftRow, field } = memberOf(panel, name)
        if (!field) return { code: 'unavailable' }
        if (readOnlySession) return { code: 'read_only' }
        if (field.disabled) return { code: 'not_writable' }
        // The ABI's `text` is a string; plain JavaScript may pass anything.
        if (typeof text !== 'string') return { code: 'invalid_value' }
        const hints = field.schema['x-admin']
        const slug = resource!
        if (hints?.relation) {
          const write = pickerOf(field, draftRow)
          const scope = dependent(name) ? evaluationState.signature ?? '' : write ? exactJson(write) : ''
          // An empty controller has no choices, as the native picker shows none.
          if (write && Object.values(write.with).some((controller) => controller === null || controller === undefined || controller === '')) {
            return { scope, run: async () => ({ ok: true, choices: Object.freeze([]) }) }
          }
          const params: Record<string, string | number | undefined> = { field: name, purpose: write?.purpose, id: write?.id, q: text, limit: write ? 50 : 20 }
          for (const [column, controller] of Object.entries(write?.with ?? {})) params[`with[${column}]`] = String(controller)
          return {
            scope,
            run: () =>
              transient<{ data: Option[] }>(apiPath.collection(slug, 'options', query(params))).then(
                (reply): FormOptionsReply => ({ ok: true, choices: Object.freeze(reply.data.map((option) => frozenChoice(option.value, option.label, copyValue))) }),
                (error: Error): FormOptionsReply => ({ ok: false, code: 'failed', message: error.message }),
              ),
          }
        }
        if (dependent(name) || hints?.options === 'dynamic') {
          const key = fieldOptionsKey(slug, name)
          return {
            scope: dependent(name) ? evaluationState.signature ?? '' : '',
            run: async (): Promise<FormOptionsReply> => {
              let list = providedOf(name)
              if (!list && dependent(name)) return { ok: false, code: 'unavailable' }
              if (!list) {
                await load(key, fieldOptionsUrl(slug, name)).catch(() => undefined)
                list = providedOf(name)
              }
              if (!list) {
                const error = errorOf(key)
                return error ? { ok: false, code: 'failed', message: error.message } : { ok: false, code: 'unavailable' }
              }
              const needle = text.trim().toLocaleLowerCase()
              return { ok: true, choices: Object.freeze(list.filter((choice) => !needle || String(choice.label).toLocaleLowerCase().includes(needle)).map((choice) => frozenChoice(choice.value, choice.label, copyValue))) }
            },
          }
        }
        return { code: 'invalid_value' }
      },
      availability,
      hasError: (name) => {
        const field = live.find((candidate) => candidate.name === name)
        return Boolean(field && hasError(field))
      },
      focus: (name) => focus(name),
    }
  }
  const size = page ? 'sm' : 'default'
  // A session that can't write: every submit is disabled and says why.
  const cantSave = Boolean(readOnlySession)
  const stopped = busy || blocked || uploading > 0 || cantSave
  const why = cantSave ? sessionReason : undefined
  // Some submits refused, the rest open: the refused ones say why. A form of actions says that an
  // action can't run; a record's form, that it can't be saved.
  const someRefused = !cantSave && Boolean(submits?.some((one) => one.refused))
  const buttons: ReactNode = (
    <>
      {(cantSave || someRefused) && <span id={sessionReason} data-read-only-reason className="mr-auto text-sm text-muted-foreground">{t(cantSave && !submits ? 'impersonation.ui.read_only_form' : 'impersonation.ui.read_only_action')}</span>}
      {onCancel && <Button type="button" size={size} variant="outline" onClick={onCancel}>{t('shell.cancel')}</Button>}
      {submits ? (
        submits.map((one) => (
          <Button key={one.key} type="submit" data-submit={one.key} {...mark(one.target)} size={size} variant={one.destructive ? 'destructive' : one.primary ? 'default' : 'outline'} disabled={stopped || one.refused} aria-describedby={one.refused ? sessionReason : why}>{one.label}</Button>
        ))
      ) : (
        <>
        {onPreview && <Button type="submit" data-submit={PREVIEW} size={size} variant="outline" disabled={stopped} aria-describedby={why}>{t('form.preview')}</Button>}
        <Button type="submit" size={size} variant={destructive ? 'destructive' : undefined} disabled={stopped} aria-describedby={why}>{busy && <Loader2 className="animate-spin" />}{busy ? t('form.working') : submitLabel}</Button>
        </>
      )}
    </>
  )

  /** The problems in `list`, each a link to its field when it can be fixed there. */
  const summaryOf = (list: typeof messages, className?: string) => list.length > 0 && (
    <Alert ref={summary} tabIndex={-1} tone="critical" className={className} title={t('form.fix_fields', { count: list.length })}>
      {/* One row per field, flat on the alert's own tint (no box inside the box): its name is a
          link to the field (underlined at rest, in the alert's tone), and the message follows it. */}
      <ul data-error-summary className="mt-1.5 space-y-1">
        {list.map(({ name, path, label, focusable, message }) => (
          <li key={`${name}:${path.join('.')}`} className="flex min-w-0 flex-wrap items-baseline gap-x-2">
            {focusable ? (
              <button type="button" className="group inline-flex shrink-0 items-center gap-1 rounded-sm font-medium text-critical underline decoration-critical/40 underline-offset-2 outline-none hover:decoration-critical focus-visible:ring-2 focus-visible:ring-ring" onClick={() => focus(name, path)}>
                {label}<ArrowRight aria-hidden className="size-3.5 transition-transform group-hover:translate-x-0.5 motion-reduce:transition-none" />
              </button>
            ) : (
              <span className="shrink-0 font-medium text-foreground">{label}</span>
            )}
            <span className="min-w-0 text-foreground/80"><span className="sr-only">: </span>{message}</span>
          </li>
        ))}
      </ul>
    </Alert>
  )

  if (!page) {
    return (
      <Unread.Provider value={reportUnread}>
    <KeepReadable.Provider value={cantSave}>
      <form ref={form} noValidate onSubmit={submit} className={cn(SECTION_STYLE, !single && 'sm:grid-cols-2')}>
        {/* A field's problem shows at the field; this is for the ones that can't be fixed at one. */}
        {summaryOf(messages.filter((message) => !message.focusable), 'col-span-full')}
        {live.map((field) => renderField(field, null))}
        {!readOnly && <div className="col-span-full flex flex-wrap justify-end gap-2 border-t pt-4">{buttons}</div>}
      </form>
      </KeepReadable.Provider>
    </Unread.Provider>
    )
  }
  // Each tab trigger counts its fields with errors, in a box that keeps its width.
  const tabBar = barTabs.length > 1 && (
    <Tabs
      label={t('form.sections')}
      value={tab ?? ''}
      onChange={setTab}
      options={barTabs.map((candidate) => {
        const count = remainder.filter((field) => tabOfField(field.name) === candidate.key && hasError(field)).length
        return { value: candidate.key, label: <>{candidate.label}<span className="ml-1.5 inline-block min-w-4 text-critical tabular-nums">{count || ''}</span></> }
      })}
    />
  )
  return (
    <Unread.Provider value={reportUnread}>
    <KeepReadable.Provider value={cantSave}>
    <form ref={form} noValidate onSubmit={submit} onKeyDown={onKeyDown} className="space-y-4 [&_input:not([type=checkbox])]:h-8 [&_select]:h-8">
      {dayWarning && <p role="alert">{t('form.day_review')}</p>}
      {summaryOf(messages)}
      <Arranged
        items={remainder}
        hints={(field) => field.schema['x-admin'] ?? {}}
        layout={layout}
        tab={tab}
        all
        before={
          screenOn && members.length > 0 ? (
            <FormGroup
              key={`screen:${epoch}`}
              panel={SCREEN_PANEL}
              title={screen!.label}
              tag={screen!.tag}
              items={members}
              api={bindingApi}
              decisions={decisions.current}
              focusers={focusers.current}
              context={{ resource: resource!, recordId: changedOnly ? (recordId ?? null) : null, mode }}
              renderField={renderField}
              screen={{ onState: onScreenState }}
              forceNative={allNative}
            />
          ) : null
        }
        header={tabBar}
        card={(panel, title, items, key) => (
          <PanelCard key={key} panel={panel} title={title} open={items.some(hasError)}>
            {binds && panel?.form_element ? (
              <FormGroup
                key={`${panel.name}:${epoch}`}
                panel={panel}
                title={title}
                tag={panel.form_element}
                items={items}
                api={bindingApi}
                decisions={decisions.current}
                focusers={focusers.current}
                context={{ resource: resource!, recordId: changedOnly ? (recordId ?? null) : null, mode }}
                renderField={renderField}
                forceNative={allNative}
              />
            ) : (
              items.map((field) => renderField(field, panel))
            )}
          </PanelCard>
        )}
      />
      {!readOnly && (
        <div ref={saveBar} role="region" aria-label={t('form.save')} className="sticky bottom-0 z-10 -mx-1 flex flex-wrap items-center justify-end gap-2 rounded-lg border bg-surface px-4 py-2.5 shadow-sm">
          {dirty > 0 && !cantSave && <span className="mr-auto text-sm text-muted-foreground">{t('form.unsaved', { count: dirty })}</span>}
          {buttons}
        </div>
      )}
    </form>
    </KeepReadable.Provider>
    </Unread.Provider>
  )
}

/** The currency's symbol in the viewer's language (`€`, `$`), or its code where there is none. */
export function currencySymbol(code: string): string {
  try {
    return new Intl.NumberFormat(activeLocale(), { style: 'currency', currency: code, currencyDisplay: 'narrowSymbol' }).formatToParts(0).find((part) => part.type === 'currency')?.value ?? code
  } catch {
    return code
  }
}

/** A plain decimal with fewer fraction digits than `digits`, padded with zeros; anything else as typed. */
export function padMinor(text: string, digits: number): string {
  const found = /^(-?\d+)(?:\.(\d*))?$/.exec(text.trim())
  if (!found || digits === 0) return text
  const fraction = found[2] ?? ''
  return fraction.length >= digits ? text : `${found[1]}.${fraction.padEnd(digits, '0')}`
}

/**
 * An amount in a currency: it wears the currency's symbol and reads with the currency's cents
 * ("68.1" shows as "68.10"), both as it loads and once the field is left. Until the person types,
 * the cents are only shown: the value the form holds, and sends, stays the stored one, so opening
 * a record never makes it look edited. What was typed is never rounded.
 */
function MoneyInput({ name, code, value, disabled, placeholder, onChange }: { name?: string; code: string; value: unknown; disabled?: boolean; placeholder?: string; onChange: (raw: string) => void }) {
  const [typing, setTyping] = useState(false)
  const digits = minorDigits(code)
  const raw = typeof value === 'string' ? value : typeof value === 'number' ? String(value) : ''
  return (
    <Input
      name={name}
      inputMode="decimal"
      disabled={disabled}
      placeholder={placeholder}
      icon={<span data-currency className="text-sm">{currencySymbol(code)}</span>}
      className="[&_input]:tabular-nums"
      value={typing ? raw : padMinor(raw, digits)}
      onChange={(event) => {
        setTyping(true)
        onChange(event.target.value)
      }}
      onBlur={(event) => {
        if (!typing) return
        setTyping(false)
        const padded = padMinor(event.target.value, digits)
        if (padded !== event.target.value) onChange(padded)
      }}
    />
  )
}

/**
 * Which entries of the form can't be read yet, by the field they are in: the values behind them are
 * older than what the person sees.
 */
const Unread = createContext<((entry: string, field: string | null) => void) | null>(null)
const UnreadField = createContext('')

/**
 * An amount stored in the currency's smallest unit, shown and typed in its major one. The value the
 * form holds is always the stored integer. Text that can't be read as an amount stays here and marks
 * the input invalid, so the form can't be sent until it reads; the form's value goes back to the one
 * before the typing, not to what the first digits of the text spelled (`1` of `1,234.50`), so an
 * input that goes away with such text leaves nothing nobody meant.
 *
 * `draft` is text a form element left that isn't a whole number of the smallest unit. Which unit the
 * element meant isn't known, so it is only shown, and never read as an amount: typing replaces it.
 */
function MinorMoneyInput({ name, code, value, draft, min, max, disabled, nullable: canBeNull, placeholder, onChange }: { name?: string; code: string; value: unknown; draft?: string; min?: number; max?: number; disabled?: boolean; nullable: boolean; placeholder?: string; onChange: (value: unknown) => void }) {
  const digits = digitsOf(value as Num)
  const [typed, setTyped] = useState<{ text: string; value: string; before: unknown; left: boolean } | null>(null)
  // A value set by anything but this input replaces the typed text.
  const own = typed && typed.value === exactJson(value ?? null) ? typed : null
  const left = own ? undefined : draft
  const text = disabled ? null : own?.text ?? left ?? null
  const units = text === null || left !== undefined || text.trim() === '' ? null : minorUnits(text, code)
  const unread = text !== null && text.trim() !== '' && units === null
  const bound = units !== null && min !== undefined && exceeds(String(min), units) ? ['form.at_least', { min: moneyText(min, code) }] as const
    : units !== null && max !== undefined && exceeds(units, String(max)) ? ['form.at_most', { max: moneyText(max, code) }] as const
      : null
  const problem = unread ? t('form.enter_amount', { example: exampleAmount(code) }) : bound ? t(bound[0], bound[1]) : ''
  const input = useRef<HTMLInputElement>(null)
  useEffect(() => input.current?.setCustomValidity(problem), [problem])
  const id = useId()
  const report = useContext(Unread)
  const field = useContext(UnreadField)
  useEffect(() => {
    if (!unread) return
    report?.(id, field)
    return () => report?.(id, null)
  }, [unread, id, field, report])
  const state = useContext(FieldState)
  const said = Boolean(problem) && (own?.left ?? true) && !state.invalid
  return (
    <>
      <Input
        ref={input}
        name={name}
        data-out-of-range={bound !== null || undefined}
        inputMode="decimal"
        autoComplete="off"
        disabled={disabled}
        placeholder={placeholder}
        icon={<span data-currency className="text-sm">{currencySymbol(code)}</span>}
        className="[&_input]:tabular-nums"
        value={text ?? (digits === null ? '' : majorText(digits, code))}
        {...(said ? { 'aria-invalid': true, 'aria-describedby': [state.describedBy, `${id}-amount`].filter(Boolean).join(' ') } : {})}
        onChange={(event) => {
          const next = event.target.value
          const read = next.trim() === '' ? (canBeNull ? null : undefined) : minorUnits(next, code)
          const readable = next.trim() === '' || read !== null
          const before = own ? own.before : value
          const now = !readable ? before : typeof read === 'string' ? integerOrNumber(read) : read
          setTyped({ text: next, value: exactJson(now ?? null), before, left: false })
          onChange(now)
        }}
        onBlur={() => setTyped((current) => (current && problem ? { ...current, left: true } : null))}
      />
      {said && <span id={`${id}-amount`} className="block text-xs font-medium text-critical">{problem}</span>}
    </>
  )
}

/** What a write picker sends besides the field. */
export interface WritePicker {
  purpose: 'create' | 'set'
  id?: string
  with: Record<string, unknown>
}

/** The record a relation's value is chosen for: a new one, or a stored one by its key. */
type Owner = Pick<WritePicker, 'purpose' | 'id'>

interface ControlProps {
  field: FormField
  busy?: boolean
  value: unknown
  draft: string | undefined
  resource?: string
  action?: string
  labels?: Labels
  relations?: Record<string, unknown>
  truncated?: string[]
  /** The field's starting value. */
  base?: unknown
  /** Where the stored file is served from. */
  files?: FileSource
  /** An upload started (+1) or ended (-1). */
  onUploading?: (delta: number) => void
  /** A placeholder the form computes (a generated slug, "Automatic"). */
  placeholder?: string
  /** The field's write picker, when it has one. */
  picker?: WritePicker
  /** Whose value this is; none for an action's input, or when the record isn't known. */
  owner?: Owner
  /** The edited record's key. */
  record?: string
  /** The structured editors' leaves, and their problems. */
  leaf: Leaf
  problems: Problem[]
  /** The problems by current path, after the editor moved or cleared some. */
  onProblems?: (problems: Problem[]) => void
  onBlur?: () => void
  onChange: (value: unknown) => void
  onDraft: (text: string) => void
}

function Control({ field, busy, value, draft, resource, action, labels, relations, truncated, base, files, onUploading, placeholder, picker, owner, record, leaf, problems, onProblems, onBlur, onChange, onDraft }: ControlProps) {
  const { schema, disabled, name } = field
  const hints = schema['x-admin']
  const labelledBy = useContext(FieldLabel)
  const type = primary(schema)
  const canBeNull = nullable(schema)
  // An action's file input holds `File`s; its modal uploads them with the request.
  const upload = action ? uploadHints(schema) : null
  if (upload) return <ActionFiles labelledBy={labelledBy} hints={upload} value={value} disabled={disabled || Boolean(busy)} nullable={canBeNull} onChange={onChange} />
  if (hints?.kind === 'file') return <FileInput name={name} hints={hints} value={value} base={base} slug={resource} source={files} disabled={disabled} nullable={canBeNull} onChange={onChange} onUploading={onUploading ?? (() => {})} />
  const empty = (raw: string) => (raw === '' ? (canBeNull ? null : undefined) : raw)
  const blank = (raw: string) => (raw === '' && canBeNull ? null : raw)

  if (hints?.write_only) {
    return (
      <Input
        name={name}
        type="password"
        autoComplete="new-password"
        disabled={disabled}
        placeholder={hints.placeholder ?? undefined}
        value={typeof value === 'string' ? value : ''}
        onChange={(event) => onChange(event.target.value === '' ? undefined : event.target.value)}
      />
    )
  }
  const provided = resource && hints?.options === (action ? 'computed' : 'dynamic')
  const minor = type === 'integer' && !schema.enum && !provided ? minorCurrency(schema) : null
  if (minor) return <MinorMoneyInput name={name} code={minor} value={value} draft={draft} min={schema.minimum} max={schema.maximum} disabled={disabled} nullable={canBeNull} placeholder={placeholder ?? hints?.placeholder ?? undefined} onChange={onChange} />
  // A scalar holding text that doesn't parse (from a form element) shows it in a plain text input
  // until it parses, on blur or on submit.
  if (draft !== undefined && scalarDraft(schema)) {
    const kind = memberKind(schema)
    return <Input name={name} inputMode={kind === 'integer' ? 'numeric' : kind === 'float' || kind === 'decimal' ? 'decimal' : undefined} disabled={disabled} className="tabular-nums" value={draft} onBlur={onBlur} onChange={(event) => onDraft(event.target.value)} />
  }
  // What a provider offers is chosen, whatever the column's own input would be.
  if (hints?.options === 'dynamic' && resource && !action) {
    return <ProvidedOptions resource={resource} name={name} value={value} disabled={disabled} nullable={canBeNull} placeholder={placeholder} onChange={onChange} />
  }
  if (hints?.options === 'computed' && resource && action) {
    return <ComputedOptions resource={resource} action={action} name={name} value={value} multiple={type === 'array'} all={type === 'array' && Boolean(hints.default_all)} disabled={disabled} nullable={canBeNull} onChange={onChange} />
  }
  const money = hints?.kind === 'decimal' && hints.display?.type === 'currency' && !hints.display.minor_units ? hints.display.code : null
  if (money) return <MoneyInput name={name} code={money} value={value} disabled={disabled} placeholder={hints?.placeholder ?? undefined} onChange={(raw) => onChange(empty(raw))} />
  if (hints?.kind === 'date_time') {
    // A wall-clock date and time reads with a space ("2026-12-10 09:00"), the way people write it;
    // the value keeps the `T` the server reads. Either is accepted as typed.
    return (
      <Input
        name={name}
        disabled={disabled}
        placeholder={hints.placeholder ?? t('form.date_time_placeholder')}
        className="tabular-nums"
        value={typeof value === 'string' ? value.replace(/^(\d{4}-\d{2}-\d{2})T/, '$1 ') : ''}
        onChange={(event) => onChange(empty(event.target.value.replace(/^(\d{4}-\d{2}-\d{2}) +(?=\d)/, '$1T')))}
      />
    )
  }
  if (hints?.kind === 'decimal' || hints?.kind === 'time') {
    return (
      <Input
        name={name}
        inputMode={hints.kind === 'decimal' ? 'decimal' : undefined}
        disabled={disabled}
        placeholder={hints.placeholder ?? (hints.kind === 'time' ? t('form.time_placeholder') : undefined)}
        className="tabular-nums"
        value={typeof value === 'string' ? value : ''}
        onChange={(event) => onChange(empty(event.target.value))}
      />
    )
  }
  if (hints?.relation_kind === 'many' && resource) {
    return <Many resource={resource} field={field} value={value} base={base} labels={labels?.[name]} rel={relations?.[name] as Sidecar | undefined} create={!relations} truncated={truncated?.includes(name)} onChange={onChange} />
  }
  if (hints?.relation && resource) {
    return <RelationPicker resource={resource} field={name} value={value} disabled={disabled} nullable={canBeNull} placeholder={placeholder} write={picker} labels={labels?.[name]} owner={picker || !hints.picker?.with.length ? owner : undefined} inline={hints.create_inline ? hints.relation.target_resource : undefined} onChange={onChange} />
  }
  if (hints?.inline) return <InlineRows schema={schema} value={value} disabled={disabled} problems={problems} parent={record} leaf={leaf} onChange={onChange} onProblems={onProblems} />
  if (shapeOf(schema)) return <ShapeEditor schema={schema} value={value} disabled={disabled} problems={problems} leaf={leaf} onChange={onChange} onProblems={onProblems} />
  if (hints?.toggle) {
    // On restores the stored stamp, else the browser's now; off is `null`.
    const on = !isEmpty(value)
    return (
      <span className="flex h-9 items-center gap-2 text-sm">
        <Checkbox name={name} role="switch" disabled={disabled} checked={on} onChange={(event) => onChange(event.target.checked ? (isEmpty(base) ? stampNow(schema) : base) : null)} />
        {on ? <span className="text-muted-foreground"><T k="form.toggle_since" values={{ when: <Value value={value} schema={{ ...schema, 'x-admin': { ...hints, toggle: false } }} full /> }} /></span> : t('form.off')}
      </span>
    )
  }
  if (hints?.display?.type === 'markdown' || hints?.kind === 'markdown') {
    return <MarkdownEditor labelledBy={labelledBy} value={typeof value === 'string' ? value : ''} disabled={disabled} placeholder={placeholder ?? hints?.placeholder ?? undefined} onChange={(text) => onChange(blank(text))} />
  }
  if (hints?.raw_json || type === 'object') {
    return (
      <Textarea
        name={name}
        className="font-mono"
        disabled={disabled}
        value={draft ?? (value === undefined || value === null ? '' : JSON.stringify(value, null, 2))}
        onChange={(event) => onDraft(event.target.value)}
      />
    )
  }
  if (schema.enum) {
    const options = schema.enum.filter((option) => option !== null)
    // By the canonical writer: an exact integer choice stays selected.
    const selected = value === undefined || value === null ? -1 : options.findIndex((option) => exactJson(option) === exactJson(value))
    // An action input's described variants: radio buttons up to six, else the chosen
    // variant's description under the select. Resource fields (with `help`) keep their select.
    const described = field.help ? [] : optionsOf(schema)
    if (described.some((option) => option.description)) {
      if (options.length <= 6) {
        const pick = (option: unknown) => onChange(option)
        return (
          <div role="radiogroup" aria-labelledby={labelledBy} data-described-options className="space-y-1.5">
            {canBeNull && (
              <label className="flex items-start gap-2 text-sm">
                <input type="radio" name={name} className="mt-1" disabled={disabled} checked={value === null || value === undefined} onChange={() => onChange(null)} />
                <span>{t('form.none')}</span>
              </label>
            )}
            {described.map((option) => (
              <label key={String(option.value)} className="flex items-start gap-2 text-sm">
                <input type="radio" name={name} className="mt-1" disabled={disabled} checked={value !== undefined && value !== null && exactJson(value) === exactJson(option.value)} onChange={() => pick(option.value)} />
                <span>
                  <span className="block">{option.label}</span>
                  {option.description && <span className="block text-xs text-muted-foreground">{option.description}</span>}
                </span>
              </label>
            ))}
          </div>
        )
      }
      const chosen = described.find((option) => value !== undefined && value !== null && exactJson(option.value) === exactJson(value))?.description
      return (
        <div className="space-y-1">
          <Select name={name} disabled={disabled} value={selected < 0 ? '' : String(selected)} onChange={(event) => onChange(event.target.value === '' ? (canBeNull ? null : undefined) : options[Number(event.target.value)])}>
            <option value="">{canBeNull ? t('form.none') : t('form.choose')}</option>
            {options.map((option, index) => (
              <option key={String(option)} value={String(index)}>{optionLabel(schema, option)}</option>
            ))}
          </Select>
          {chosen && <p data-option-description className="text-xs text-muted-foreground">{chosen}</p>}
        </div>
      )
    }
    return (
      <Select name={name} disabled={disabled} value={selected < 0 ? '' : String(selected)} onChange={(event) => onChange(event.target.value === '' ? (canBeNull ? null : undefined) : options[Number(event.target.value)])}>
        <option value="">{canBeNull ? t('form.none') : t('form.choose')}</option>
        {options.map((option, index) => (
          <option key={String(option)} value={String(index)}>{optionLabel(schema, option)}</option>
        ))}
      </Select>
    )
  }
  if (type === 'boolean') {
    if (canBeNull) {
      return (
        <Select name={name} disabled={disabled} value={value === null || value === undefined ? '' : String(value)} onChange={(event) => onChange(event.target.value === '' ? null : event.target.value === 'true')}>
          <option value="">—</option>
          <option value="true">{t('record.yes')}</option>
          <option value="false">{t('record.no')}</option>
        </Select>
      )
    }
    return (
      <span className="flex h-9 items-center gap-2 text-sm text-muted-foreground">
        <Checkbox name={name} disabled={disabled} checked={Boolean(value)} onChange={(event) => onChange(event.target.checked)} />
        {value ? t('record.yes') : t('record.no')}
      </span>
    )
  }
  if (type === 'integer' || type === 'number') {
    return (
      <Input
        name={name}
        type="number"
        step={type === 'integer' ? 1 : 'any'}
        min={schema.minimum}
        max={schema.maximum}
        disabled={disabled}
        placeholder={placeholder ?? hints?.placeholder ?? undefined}
        value={value === null || value === undefined ? '' : String(value)}
        onChange={(event) => {
          const text = event.target.value
          // Kept as text, a fraction a float has no room for still shows, and the form refuses it.
          onChange(text === '' ? (canBeNull ? null : undefined) : type === 'integer' && roundsAway(text) ? text : integerOrNumber(text))
        }}
      />
    )
  }
  if (type === 'array') {
    const items = schema.items ?? {}
    const list = Array.isArray(value) ? value : []
    if (items.enum) {
      // Each choice by its title, with its description when it has one.
      const choices = optionsOf(items)
      const described = choices.some((option) => option.description)
      return (
        <div role="group" aria-labelledby={labelledBy} className={described ? 'space-y-1.5' : 'flex flex-wrap gap-3'}>
          {choices.map((option) => (
            <label key={String(option.value)} className={described ? 'flex items-start gap-2 text-sm' : 'flex items-center gap-1 text-sm'}>
              <Checkbox
                disabled={disabled}
                checked={list.includes(option.value)}
                onChange={(event) => onChange(event.target.checked ? [...list, option.value] : list.filter((item) => item !== option.value))}
              />
              <span>
                <span className="block">{option.label}</span>
                {option.description && <span className="block text-xs text-muted-foreground">{option.description}</span>}
              </span>
            </label>
          ))}
        </div>
      )
    }
    return <Input name={name} disabled={disabled} placeholder={t('form.comma_separated')} value={draft ?? list.join(', ')} onChange={(event) => onDraft(event.target.value)} />
  }
  if (schema.format === 'date-time') {
    return <Input name={name} type="datetime-local" disabled={disabled} value={toLocalInput(value)} onChange={(event) => onChange(fromLocalInput(event.target.value) ?? (canBeNull ? null : undefined))} />
  }
  if (schema.format === 'date' || schema.format === 'time') {
    return <Input name={name} type={schema.format} disabled={disabled} value={typeof value === 'string' ? value : ''} onChange={(event) => onChange(empty(event.target.value))} />
  }
  if (hints?.kind === 'code') {
    return (
      <Textarea
        name={name}
        className="font-mono"
        spellCheck={false}
        disabled={disabled}
        placeholder={placeholder ?? hints?.placeholder ?? undefined}
        value={typeof value === 'string' ? value : ''}
        onKeyDown={(event) => {
          // A field that takes no typing lets Tab move on, as any other field does.
          if (event.key !== 'Tab' || event.shiftKey || event.currentTarget.readOnly || event.currentTarget.disabled) return
          event.preventDefault()
          const target = event.currentTarget
          const [start, end] = [target.selectionStart, target.selectionEnd]
          const text = target.value
          onChange(blank(`${text.slice(0, start)}\t${text.slice(end)}`))
          requestAnimationFrame(() => target.setSelectionRange(start + 1, start + 1))
        }}
        onChange={(event) => onChange(blank(event.target.value))}
      />
    )
  }
  // A color: the browser's picker and the code beside it, bound to one value. The picker alone
  // can't say "not set", so clearing the code is how a nullable color goes back to `null`.
  if (hints?.display?.type === 'color') {
    const code = value === null || value === undefined ? '' : String(value)
    return (
      <span className="flex items-center gap-2">
        <input
          type="color"
          aria-label={t('form.pick_color')}
          disabled={disabled}
          value={isHexColor(code) ? code.toLowerCase() : '#000000'}
          onChange={(event) => onChange(event.target.value)}
          className="h-9 w-11 shrink-0 cursor-pointer rounded-md border border-input bg-surface p-1 disabled:cursor-not-allowed disabled:opacity-70"
        />
        <Input name={name} className="font-mono" disabled={disabled} maxLength={7} placeholder={placeholder ?? hints?.placeholder ?? undefined} value={code} onBlur={onBlur} onChange={(event) => onChange(blank(event.target.value))} />
      </span>
    )
  }
  if (hints?.kind === 'text') {
    return <Textarea name={name} disabled={disabled} placeholder={placeholder ?? hints?.placeholder ?? undefined} value={typeof value === 'string' ? value : ''} onBlur={onBlur} onChange={(event) => onChange(blank(event.target.value))} />
  }
  const url = (hints?.rules ?? []).some((rule) => rule.rule === 'url')
  return (
    <Input
      name={name}
      type={url ? 'url' : undefined}
      disabled={disabled}
      maxLength={schema.maxLength}
      placeholder={placeholder ?? hints?.placeholder ?? undefined}
      value={value === null || value === undefined ? '' : String(value)}
      onBlur={onBlur}
      onChange={(event) => onChange(blank(event.target.value))}
    />
  )
}

interface Option {
  value: string | number
  label: unknown
}

/** What an option is called; `null` for one the caller may not read the name of. */
const nameOf = (option?: Option) => (option?.label === null || option?.label === undefined ? null : display(option.label))

type Sidecar = { can_edit?: boolean; selected?: unknown[]; selected_truncated?: boolean; approval?: unknown }
const has = (list: unknown[] | undefined, key: unknown) => Boolean(list?.some((item) => display(item) === display(key)))

/**
 * A many field's editor. It starts from the sidecar's `selected` (removable
 * chips); other visible keys are locked chips; adds come from the picker (`purpose=set`, or
 * `create` on a create form). Its value is the delta `{ add?, remove? }` against that snapshot, or
 * the starting value when there is none (so the field is left out). Read-only chips, with the
 * approval hint under a rule, when the actor can't edit it here.
 */
function Many({ resource, field, value, base, labels, rel, create, truncated, onChange }: {
  resource: string
  field: FormField
  value: unknown
  base: unknown
  labels?: Record<string, unknown>
  rel?: Sidecar
  create: boolean
  /** The record cut this field at `max_items`. */
  truncated?: boolean
  onChange: (value: unknown) => void
}) {
  const [picked, setPicked] = useState<Record<string, unknown>>({})
  const snap = rel?.selected ?? []
  const delta = (value && !Array.isArray(value) ? value : {}) as { add?: unknown[]; remove?: unknown[] }
  const chosen = [...snap.filter((key) => !has(delta.remove, key)), ...(delta.add ?? [])]
  const shown = Array.isArray(base) ? base : []
  // A create that may send no links: a person approves them, once there is a record to link.
  if (create && field.schema.properties && !field.schema.properties.add) return <span className="block text-xs text-muted-foreground">{t('form.relation_needs_approval_create', { relation: field.schema.title ?? field.name })}</span>
  if (field.disabled || !(create || rel?.can_edit)) {
    return (
      <span className="block space-y-1">
        <Chips keys={shown} labels={labels} truncated={truncated} />
        {Boolean(rel?.approval) && <span className="block text-xs text-muted-foreground">{t('form.relation_needs_approval', { relation: field.schema.title ?? field.name })}</span>}
      </span>
    )
  }
  const locked = shown.filter((key) => !has(snap, key))
  const set = (next: unknown[]) => {
    const out: Record<string, unknown[]> = {}
    const add = next.filter((key) => !has(snap, key))
    const remove = snap.filter((key) => !has(next, key))
    if (add.length) out.add = add
    if (remove.length) out.remove = remove
    onChange(add.length || remove.length ? out : base)
  }
  return (
    <span className="block space-y-1">
      <RelationPicker
        resource={resource}
        field={field.name}
        value={null}
        disabled={false}
        nullable={false}
        purpose={create ? 'create' : 'set'}
        inline={field.schema['x-admin']?.create_inline ? field.schema['x-admin']?.many?.target : undefined}
        onChange={(choice) => {
          const option = choice as Option
          setPicked((current) => ({ ...current, [display(option.value)]: option.label }))
          if (!has(chosen, option.value)) set([...chosen, option.value])
        }}
      />
      <Chips keys={[...locked, ...chosen]} labels={{ ...picked, ...labels }} truncated={rel?.selected_truncated} locked={(key) => has(locked, key)} onRemove={(key) => set(chosen.filter((item) => display(item) !== key))} />
    </span>
  )
}

/**
 * An action input whose choices the server computes: a select, or for a list a native
 * multi-select, in its final box from the first frame; the choices fill in when they load.
 */
function ComputedOptions({ resource, action, name, value, multiple, all, disabled, nullable: canBeNull, onChange }: {
  resource: string
  action: string
  name: string
  value: unknown
  multiple: boolean
  /** `default_all`: an untouched list starts with every offered value (an explicit `[]` stays). */
  all: boolean
  disabled: boolean
  nullable: boolean
  onChange: (value: unknown) => void
}) {
  const { data, error } = useData<{ data: Option[] }>(actionOptionsKey(resource, action, name), actionOptionsUrl(resource, action, name))
  const options = data?.data ?? []
  const seeded = useRef(false)
  useEffect(() => {
    if (!all || !data || seeded.current) return
    seeded.current = true
    if (value === undefined) onChange(data.data.map((option) => option.value))
    // Once, when the choices first arrive.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [all, data])
  const valueOf = (raw: string) => options.find((option) => String(option.value) === raw)?.value ?? raw
  const items = options.map((option) => <option key={String(option.value)} value={String(option.value)}>{String(option.label)}</option>)
  if (multiple) {
    return (
      <select
        multiple
        aria-busy={!data && !error}
        disabled={disabled}
        className={cn(fieldClass, 'h-24 px-2 py-1')}
        value={Array.isArray(value) ? value.map(String) : []}
        onChange={(event) => onChange([...event.target.selectedOptions].map((option) => valueOf(option.value)))}
      >
        {error ? <option disabled>{t('form.choices_failed')}</option> : items}
      </select>
    )
  }
  return (
    <Select aria-busy={!data && !error} disabled={disabled} value={value === undefined || value === null ? '' : String(value)} onChange={(event) => onChange(event.target.value === '' ? (canBeNull ? null : undefined) : valueOf(event.target.value))}>
      <option value="">{error ? t('form.choices_failed') : canBeNull ? t('form.none') : t('form.choose')}</option>
      {items}
    </Select>
  )
}

/**
 * A field whose values a provider offers: a select (with a search box above 20 choices),
 * read through the cache. A stored value no longer offered stays shown as itself.
 */
function ProvidedOptions({ resource, name, value, disabled, nullable: canBeNull, placeholder, onChange }: {
  resource: string
  name: string
  value: unknown
  disabled: boolean
  nullable: boolean
  placeholder?: string
  onChange: (value: unknown) => void
}) {
  const { choices, error } = useProvided(fieldOptionsKey(resource, name), fieldOptionsUrl(resource, name))
  return <LocalChoices choices={choices} error={error} value={value} disabled={disabled} canBeNull={canBeNull} placeholder={placeholder} onChange={onChange} />
}

function LocalChoices({ choices, error, value, disabled, canBeNull, placeholder, onChange, status }: {
  choices?: Choice[] | null
  error?: Error | null
  value: unknown
  disabled: boolean
  canBeNull: boolean
  placeholder?: string
  onChange: (value: unknown) => void
  status?: ReactNode
}) {
  const current = value === undefined || value === null ? '' : String(value)
  const { searchable, term, setTerm, shown } = useSearch(choices ?? [], current ? [current] : [])
  const known = (choices ?? []).some((choice) => String(choice.value) === current)
  const labelledBy = useContext(FieldLabel)
  return (
    <div className="space-y-1">
      {searchable && !disabled && <Input aria-label={t('shell.search_ellipsis')} placeholder={t('shell.search_ellipsis')} value={term} onChange={(event) => setTerm(event.target.value)} />}
      <Select
        aria-labelledby={labelledBy}
        aria-busy={!choices && !error}
        disabled={disabled}
        value={current}
        onChange={(event) => {
          const choice = (choices ?? []).find((option) => String(option.value) === event.target.value)
          onChange(choice ? choice.value : canBeNull && !placeholder ? null : undefined)
        }}
      >
        <option value="">{error ? t('form.choices_failed') : (placeholder ?? (canBeNull ? t('form.none') : t('form.choose')))}</option>
        {!known && current && <option value={current}>{current}</option>}
        {shown.map((choice) => <option key={String(choice.value)} value={String(choice.value)}>{choice.label}</option>)}
      </Select>
      {status}
      {status !== undefined && choices && !known && current && <span role="alert">{t('form.not_offered')}</span>}
    </div>
  )
}

/**
 * Searches the relation's target through `GET /resources/{resource}/options?field=…`. With a
 * `purpose` (a many relation's `set`, `create` or `attach`) it reads that eligible set and
 * hands each choice (`{ value, label }`) to `onChange`, staying on its placeholder.
 */
export function RelationPicker({ resource, field, value, disabled, nullable: canBeNull, purpose, placeholder, write, labels, owner, inline, onChange }: {
  resource: string
  field: string
  value: unknown
  disabled: boolean
  nullable: boolean
  purpose?: string
  /** A belongs-to field's write set: its purpose, the record and the controller values. */
  write?: WritePicker
  /** The record's labels for this field, by key. */
  labels?: Record<string, unknown>
  /** Whose value this is, to look up the label of one nothing names (a prefilled key). */
  owner?: Owner
  /** A value the server fills in ("Automatic"): the empty choice says so and leaves the field out. */
  placeholder?: string
  /** `create_inline`: the target's slug, created in a dialog beside the picker. */
  inline?: string
  onChange: (value: unknown) => void
}) {
  const labelledBy = useContext(FieldLabel)
  const [term, setTerm] = useState('')
  const [options, setOptions] = useState<Option[]>([])
  const [error, setError] = useState<string | null>(null)
  // Records created here and chosen (shown by their label until a search lists them),
  // and the notice of one that can't be chosen.
  const [created, setCreated] = useState<Option[]>([])
  const [notice, setNotice] = useState<string | null>(null)
  // The labels of what was chosen or looked up here, by key: a search or a page of options that
  // doesn't list the value still shows its name. `null`: asked, and not named.
  const [named, setNamed] = useState<Record<string, string | null>>({})
  const [loaded, setLoaded] = useState(false)

  const scope = write ? exactJson(write) : ''
  // A created choice and its notice belong to the scope they were made in (another country's city
  // isn't this one's), and so do the labels learnt in it.
  useEffect(() => {
    setCreated([])
    setNotice(null)
    setNamed({})
  }, [scope])
  useEffect(() => {
    if (disabled) return
    // An empty controller has no options; a new one refetches, and the cleanup below
    // drops the older reply, so a stale list never shows.
    if (write && Object.values(write.with).some((controller) => controller === null || controller === undefined || controller === '')) {
      setOptions([])
      setError(null)
      return
    }
    let current = true
    const timer = setTimeout(() => {
      const params: Record<string, string | number | undefined> = { field, purpose: write?.purpose ?? purpose, id: write?.id, q: term, limit: purpose || write ? 50 : 20 }
      for (const [column, controller] of Object.entries(write?.with ?? {})) params[`with[${column}]`] = String(controller)
      // Read through `transient`: a reply from before an identity change is dropped.
      transient<{ data: Option[] }>(apiPath.collection(resource, 'options', query(params)))
        .then((response) => {
          if (!current) return
          setOptions(response.data)
          setLoaded(true)
          setError(null)
        })
        .catch((reason: Error) => current && setError(reason.message))
    }, 200)
    return () => {
      current = false
      clearTimeout(timer)
    }
  }, [resource, field, term, disabled, purpose, scope])

  const searched = term.trim().toLowerCase()
  const listed = [
    ...created.filter((option) => !options.some((other) => String(other.value) === String(option.value)) && (!searched || String(option.label ?? option.value).toLowerCase().includes(searched))),
    ...options,
  ]
  const known = listed.some((option) => String(option.value) === String(value))
  const key = value === null || value === undefined ? null : display(value)
  const given = key === null ? undefined : labels?.[key]
  const label = given === null || given === undefined ? key === null ? undefined : named[key] : display(given)
  // A key nothing names is asked for once, by itself. Asking takes a write purpose, and the owner's
  // key with `set`; a controller with no value has no options at all.
  const ask = !disabled && loaded && !known && label === undefined && owner && !Object.values(write?.with ?? {}).some(isEmpty) ? key : null
  useEffect(() => {
    if (ask === null) return
    let current = true
    const params: Record<string, string | undefined> = { field, purpose: owner!.purpose, id: owner!.id, key: ask }
    for (const [column, controller] of Object.entries(write?.with ?? {})) params[`with[${column}]`] = String(controller)
    const learn = (found: string | null) => current && setNamed((known) => ({ ...known, [ask]: found }))
    transient<{ data: Option[] }>(apiPath.collection(resource, 'options', query(params)))
      .then((response) => learn(nameOf(response.data[0])))
      .catch(() => learn(null))
    return () => {
      current = false
    }
  }, [resource, field, scope, ask, owner?.purpose, owner?.id])
  const select = (
    <Select
      aria-labelledby={labelledBy}
      disabled={disabled}
      className={cn(error && '[&_select]:border-critical', inline && 'min-w-0 flex-1')}
      value={value === null || value === undefined ? '' : String(value)}
      onChange={(event) => {
        const choice = listed.find((option) => String(option.value) === event.target.value)
        setNotice(null)
        // With a purpose there is nothing to hand back without a choice (the placeholder).
        if (purpose && !choice) return
        if (choice) setNamed((known) => ({ ...known, [display(choice.value)]: nameOf(choice) }))
        onChange(purpose ? choice : choice ? choice.value : canBeNull && !placeholder ? null : undefined)
      }}
    >
      <option value="">{placeholder ?? (canBeNull ? t('form.none') : t('form.choose'))}</option>
      {!known && value !== null && value !== undefined && <option value={String(value)}>{label ?? `#${String(value)}`}</option>}
      {listed.map((option) => (
        <option key={String(option.value)} value={String(option.value)}>{String(option.label ?? option.value)}</option>
      ))}
    </Select>
  )
  return (
    <div className="space-y-1">
      {!disabled && <Input aria-label={t('shell.search_ellipsis')} placeholder={t('shell.search_ellipsis')} value={term} onChange={(event) => setTerm(event.target.value)} />}
      {inline && !disabled ? (
        <div className="flex items-start gap-2">
          {select}
          <InlineCreate
            resource={resource}
            field={field}
            slug={inline}
            purpose={write?.purpose ?? purpose ?? 'create'}
            write={write}
            onNotice={setNotice}
            onCreated={(option) => {
              setNotice(null)
              if (!purpose) {
                setCreated((current) => [option, ...current.filter((other) => String(other.value) !== String(option.value))])
                setNamed((known) => ({ ...known, [display(option.value)]: nameOf(option) }))
              }
              onChange(purpose ? option : option.value)
            }}
          />
        </div>
      ) : (
        select
      )}
      {error && <span className="block text-xs text-critical">{error}</span>}
      {notice && <span role="status" data-inline-notice className="block text-xs text-muted-foreground">{notice}</span>}
    </div>
  )
}

/**
 * "New {target}" beside a relation picker: the target's create form in a stacked
 * dialog (`CreateRecordDialog`), then a probe of the new key under the field's own write check
 * (`options?field&purpose&key`, with the record's `id` and the controller values). An eligible
 * record is chosen; otherwise it stays created and a notice says so. The parent's draft is kept
 * either way.
 */
function InlineCreate({ resource, field, slug, purpose, write, onCreated, onNotice }: {
  resource: string
  field: string
  slug: string
  purpose: string
  write?: WritePicker
  onCreated: (option: Option) => void
  onNotice: (notice: string) => void
}) {
  const target = useResource(slug)
  const [open, setOpen] = useState(false)
  if (!target) return null
  const created = async (reply: WriteReply, current: () => boolean) => {
    // The actor can't read what they created: there is no key to probe.
    if (reply.data === null) {
      setOpen(false)
      onNotice(t('form.inline_created_hidden'))
      return
    }
    const params: Record<string, string | undefined> = { field, purpose, id: write?.id, key: display(reply.data[target.id_field]) }
    for (const [column, controller] of Object.entries(write?.with ?? {})) params[`with[${column}]`] = isEmpty(controller) ? undefined : String(controller)
    let option: Option | undefined
    // An empty controller has no options: nothing to probe.
    if (!Object.values(write?.with ?? {}).some(isEmpty)) {
      try {
        option = (await transient<{ data: Option[] }>(apiPath.collection(resource, 'options', query(params)))).data[0]
      } catch {
        option = undefined
      }
    }
    // The dialog (and its busy state) covers the probe too.
    setOpen(false)
    if (!current()) return
    if (option) onCreated(option)
    else onNotice(t('form.inline_unchoosable', { label: labelOf(target, true) }))
  }
  return (
    <>
      <Button type="button" variant="outline" size="sm" data-inline-create className="h-9 shrink-0" onClick={() => setOpen(true)}>
        <Plus />{newRecordTitle(target)}
      </Button>
      {open && <CreateRecordDialog target={target} scope={`inline:${resource}:${field}`} onCreated={created} onClose={() => setOpen(false)} />}
    </>
  )
}

/**
 * A resource's create form in a stacked dialog and its `POST /resources/{target}`, under
 * a write ticket. Its initial values (`createDefaults` overlaid with `defaults`, only the form's
 * own writable fields) are computed once per opening (each opening mounts it), so a `422` keeps
 * what the person typed. `onCreated` runs while the dialog is still busy; it closes the dialog.
 */
export function CreateRecordDialog({ target, defaults, scope, onCreated, onClose }: {
  target: ResourceSchema
  defaults?: Record<string, unknown>
  /** The write ticket's scope: a newer save in the same scope supersedes this one. */
  scope: string
  onCreated: (reply: WriteReply, current: () => boolean) => void | Promise<void>
  onClose: () => void
}) {
  const [busy, setBusy] = useState(false)
  // Set before the first await, so a second submit in the same tick never sends a second create.
  const saving = useRef(false)
  const intent = useRef(new CreateIntent())
  const toast = useToast()
  const shown = useRef(true)
  useLayoutEffect(() => {
    shown.current = true
    return () => void (shown.current = false)
  }, [])
  const [failure, setFailure] = useState<ApiError | null>(null)
  const failed = useFailureFocus(failure)
  const readOnlySession = useContext(ReadOnlySession)
  const [fields] = useState(() => resourceFields(target.fields, 'create'))
  const [initial] = useState(() => {
    const values = createDefaults(target.fields)
    for (const field of fields) if (!field.disabled && defaults && Object.hasOwn(defaults, field.name)) values[field.name] = defaults[field.name]
    return values
  })
  const save = async (values: Record<string, unknown>) => {
    if (saving.current) return
    saving.current = true
    setBusy(true)
    setFailure(null)
    const ticket = startWrite(scope)
    const current = () => writeCurrent(ticket, [])
    try {
      let response: WriteReply
      try {
        response = await api.post<WriteReply>(apiPath.list(target.slug), values, false, values, intent.current.headers(target, values, scope))
        intent.current.settle()
      } catch (reason) {
        intent.current.settle(reason)
        throw reason
      }
      // A reply after a sign-out (or a newer save) shows nothing. When only the panel moved on
      // under the same person, the record is there: a toast says so, also when the dialog went
      // with the form it was opened from.
      if (current()) {
        // What follows may read more, and such a read never ends once the panel moved on.
        let stop = () => {}
        const moved = new Promise<true>((resolve) => (stop = onGeneration(() => resolve(true))))
        const cut = await Promise.race([Promise.resolve(onCreated(response, current)).then(() => false), moved]).finally(() => stop())
        if (!cut) return
      }
      if (!writeLanded(ticket, [])) return
      toast({ tone: 'positive', title: t('record.created_toast', { label: labelOf(target) }) })
      if (shown.current) onClose()
    } catch (reason) {
      if (!writeLanded(ticket, [])) return
      const error = reason instanceof ApiError ? reason : new ApiError(0, { code: 'network_error', message: (reason as Error).message })
      if (shown.current) setFailure(error)
      else toast({ tone: 'critical', title: t('form.save_failed'), description: error.message })
    } finally {
      saving.current = false
      setBusy(false)
    }
  }
  const fieldErrors = Boolean(failure?.body.fields && Object.keys(failure.body.fields).length > 0)
  return (
    <Dialog open onClose={() => !busy && onClose()} size="lg" title={newRecordTitle(target)} description={t('record.required_note')}>
      {/* The dialog is portaled, but React events still bubble to the parent form: its submit
          and Enter stay here. */}
      <div data-inline-form onSubmit={(event) => event.stopPropagation()} onKeyDown={(event) => event.key === 'Enter' && event.stopPropagation()}>
        {failure && !fieldErrors && <Alert ref={failed} tabIndex={-1} className="mb-4 outline-none" tone="critical" title={t('form.save_failed')}>{failure.message}</Alert>}
        <SchemaForm
          single
          fields={fields}
          evaluation={target.evaluation?.create}
          review={failure?.body}
          initial={initial}
          resource={target.slug}
          all={target.fields}
          submitLabel={createRecordLabel(target)}
          busy={busy}
          errors={failure?.body.fields}
          paths={failure?.body.paths}
          readOnlySession={readOnlySession}
          onSubmit={save}
          onCancel={onClose}
        />
      </div>
    </Dialog>
  )
}

/**
 * A field's extension element, with the built-in control as its fallback. The form keeps
 * the value, conditions, dirty tracking and errors; the element is told and reports `backroom-change`.
 */
export function FieldElement({ tag, fallback, value, schema, disabled, readOnly, invalid, required, labels, context, refocus, upload, onChange }: {
  tag: string
  fallback: ReactNode
  value: unknown
  schema: JsonSchema
  disabled: boolean
  readOnly: boolean
  invalid: boolean
  required: boolean
  labels: Labels[string] | null
  context: Omit<FieldContext, 'panel' | 'locale' | 'theme'>
  refocus?: () => boolean
  /** A file field's upload, which becomes `host.upload` (bound at mount; the latest runs). */
  upload?: (file: File) => Promise<UploadReceipt>
  onChange?: (value: unknown) => void
}) {
  const uploadRef = useRef(upload)
  uploadRef.current = upload
  const [scope] = useState(() => (upload ? { field: { upload: (file: File) => uploadRef.current!(file) } } : {}))
  return (
    <ExtensionElement
      seam="field"
      tag={tag}
      // The ABI promises the schema's documented keys; `abi.check.ts` keeps the wire's a superset.
      props={{ value, schema: schema as AbiJsonSchema, disabled, readOnly, invalid, required, labels }}
      context={context}
      // `ExtensionElement` calls the latest handler.
      events={{ 'backroom-change': (event) => onChange?.(event.detail?.value) }}
      fallback={fallback}
      className="block min-w-0"
      scope={scope}
      refocus={refocus}
    />
  )
}
