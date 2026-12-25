// A list filter's grammar, shared by the toolbar's pills and chips, the "+ Filter" menu and the
// value panels: what a field is, which operators it takes, how typed shorthand reads, and how a set
// of conditions reads back as words.
import type { JsonSchema, Labels, NamedFilter, ResourceSchema } from '../api/types'
import { activeLocale, t } from '../i18n'
import { peek } from './data'
import { type Condition, type DayKind, type DayOp, dayConditions, joinList, readDays, splitList, startOfDay } from './listState'
import { type Choice, filterOptionsKey } from './provided'
import { exampleAmount, exceeds, majorText, minorCurrency, minorUnits, moneyText, PLUS } from './money'
import { display, humanLabel, optionLabel, optionsOf } from './utils'

export type Kind = 'text' | 'number' | 'enum' | 'bool' | 'relation' | 'many' | 'date' | 'day' | 'time' | 'uuid'

export function kindOf(field: JsonSchema): Kind {
  const kind = field['x-admin']?.kind
  // A many field filters with `has` / `has_none`.
  if (field['x-admin']?.relation_kind === 'many') return 'many'
  if (field['x-admin']?.relation) return 'relation'
  if (field.enum || kind === 'enum') return 'enum'
  switch (kind) {
    case 'integer':
    case 'float':
    case 'decimal':
      return 'number'
    case 'bool':
      return 'bool'
    case 'date':
      return 'date'
    case 'timestamp':
    case 'date_time':
      return 'day'
    case 'time':
      return 'time'
    case 'uuid':
      return 'uuid'
    default:
      return 'text'
  }
}

export const dayKind = (field: JsonSchema): DayKind => (field['x-admin']?.kind === 'date_time' ? 'date_time' : 'timestamp')
export const nullable = (field: JsonSchema) => (Array.isArray(field.type) && field.type.includes('null')) || (field.enum?.includes(null) ?? false)
export const nameOf = (field: JsonSchema) => field['x-admin']!.name!
export const labelOf = (field: JsonSchema) => field.title ?? humanLabel(nameOf(field))

// What the server takes for each kind when a manifest doesn't list a field's operators.
const KIND_OPS: Record<Kind, string[]> = {
  text: ['eq', 'ne', 'contains', 'in', 'null'],
  uuid: ['eq', 'in', 'null'],
  number: ['eq', 'ne', 'gt', 'gte', 'lt', 'lte', 'in', 'null'],
  date: ['eq', 'gt', 'gte', 'lt', 'lte', 'within', 'null'],
  time: ['eq', 'gt', 'gte', 'lt', 'lte', 'null'],
  day: ['gt', 'gte', 'lt', 'lte', 'within', 'null'],
  enum: ['eq', 'ne', 'in', 'null'],
  bool: ['eq', 'null'],
  relation: ['eq', 'in', 'null'],
  many: ['has', 'has_none'],
}

/**
 * The operators a filter on `field` may use: the field's own list when the manifest publishes one
 * (the server's word for this viewer), else its kind's. A via field compares its target with `eq`
 * and `in` only.
 */
export function allowedOps(field: JsonSchema): string[] {
  const published = field['x-admin']?.filter_operators
  if (published) return published
  const kind = kindOf(field)
  if (field['x-admin']?.via && kind !== 'many') return ['eq', 'in']
  return KIND_OPS[kind]
}

/** Whether "Is empty" / "Is not empty" are offered: a nullable field that takes `null`. */
export const emptiable = (field: JsonSchema) => nullable(field) && allowedOps(field).includes('null')

/** Whether a named filter is a toggle (`{"type": "boolean", "const": true}`). */
export const isToggle = (filter: NamedFilter) => filter.input_schema.const === true

// ── Modes: what an operator switch offers, per kind ────────────────────────────────────────────

/**
 * A filter's mode: its operator as a person picks it. Dates have day forms (`on`, `before`,
 * `after`, `between`), a relative period (`within`) and exact instants (`exact`); `empty` and
 * `present` are `null=true|false`.
 */
export type Mode = 'in' | 'eq' | 'ne' | 'contains' | 'gt' | 'gte' | 'lt' | 'lte' | 'between' | 'has' | 'has_none' | 'within' | 'on' | 'before' | 'after' | 'exact' | 'empty' | 'present'

/** The date modes a field takes, in the order the switch shows them. */
export function dateModes(field: JsonSchema): Mode[] {
  const ops = allowedOps(field)
  const has = (...names: string[]) => names.every((name) => ops.includes(name))
  const kind = kindOf(field)
  const modes: Mode[] = []
  // A via field and a time of day never take a period.
  if (kind !== 'time' && !field['x-admin']?.via && has('within')) modes.push('within')
  if (kind === 'day') {
    if (has('gte', 'lt')) modes.push('on')
    if (has('lt')) modes.push('before')
    if (has('gte')) modes.push('after')
    if (has('gte', 'lt')) modes.push('between')
    if (['gt', 'gte', 'lt', 'lte'].some((op) => ops.includes(op))) modes.push('exact')
  } else {
    if (has('eq')) modes.push('on')
    if (has('lt')) modes.push('before')
    if (has('gt')) modes.push('after')
    if (has('gte', 'lte')) modes.push('between')
  }
  return modes
}

/** The modes a field's operator switch offers (empty and present last, when the field takes them). */
export function modesOf(field: JsonSchema, picked = 0): Mode[] {
  const ops = allowedOps(field)
  const kind = kindOf(field)
  const empties: Mode[] = emptiable(field) ? ['empty', 'present'] : []
  const only = (modes: Mode[]) => modes.filter((mode) => ops.includes(mode))
  switch (kind) {
    case 'enum':
      // "is not" holds one value: offered while one (or none) is picked.
      return [...(ops.includes('in') || ops.includes('eq') ? (['in'] as Mode[]) : []), ...(ops.includes('ne') && picked <= 1 ? (['ne'] as Mode[]) : []), ...empties]
    case 'relation':
    case 'bool':
    case 'uuid':
      return [...(ops.includes('in') || ops.includes('eq') ? ([kind === 'relation' ? 'in' : 'eq'] as Mode[]) : []), ...empties]
    case 'many':
      return only(['has', 'has_none'])
    case 'text':
      return [...only(['contains', 'eq']), ...empties]
    case 'number':
      return [...only(['eq', 'ne', 'gt', 'gte', 'lt', 'lte']), ...(ops.includes('gte') && ops.includes('lte') ? (['between'] as Mode[]) : []), ...empties]
    case 'date':
    case 'day':
    case 'time':
      return [...dateModes(field), ...empties]
  }
}

/** A mode's words (`is any of`, `before`, `≥`). */
export function modeWord(mode: Mode, count = 1): string {
  switch (mode) {
    case 'in':
      return count > 1 ? t('filter.op_in') : t('filter.op_eq')
    case 'eq':
      return t('filter.op_eq')
    case 'ne':
      return t('filter.op_ne')
    case 'contains':
      return t('filter.op_contains')
    case 'has':
      return t('filter.op_has')
    case 'has_none':
      return t('filter.op_has_none')
    case 'within':
      return t('filter.op_within')
    case 'on':
      return t('filter.op_on')
    case 'before':
      return t('filter.op_before')
    case 'after':
      return t('filter.op_after')
    case 'between':
      return t('filter.op_between')
    case 'exact':
      return t('filter.exact_time')
    case 'empty':
      return t('filter.op_empty')
    case 'present':
      return t('filter.op_present')
    default:
      return OP_SYMBOL[mode] ?? mode
  }
}

/** A number mode's name in the switch (`greater than`); the chip shows its symbol. */
export function numberModeName(mode: Mode): string {
  const names: Partial<Record<Mode, () => string>> = {
    eq: () => t('filter.op_eq'), ne: () => t('filter.op_ne'), gt: () => t('filter.op_greater'), gte: () => t('filter.op_at_least'),
    lt: () => t('filter.op_less'), lte: () => t('filter.op_at_most'), between: () => t('filter.op_between'),
  }
  return names[mode]?.() ?? modeWord(mode)
}

// ── Number shorthand ───────────────────────────────────────────────────────────────────────────

export const OP_SYMBOL: Partial<Record<string, string>> = { eq: '=', ne: '≠', gt: '>', gte: '≥', lt: '<', lte: '≤' }
const TYPED_OP: Record<string, string> = { '>=': 'gte', '≥': 'gte', '<=': 'lte', '≤': 'lte', '!=': 'ne', '≠': 'ne', '>': 'gt', '<': 'lt', '=': 'eq' }
const ASCII_OP: Partial<Record<string, string>> = { ne: '!=', gt: '>', gte: '>=', lt: '<', lte: '<=' }
const NUMBER = '-?\\d+(?:[.,]\\d+)?'
const SINGLE = new RegExp(`^(>=|≥|<=|≤|!=|≠|>|<|=)?\\s*(${NUMBER})$`)
const RANGE = new RegExp(`^(${NUMBER})\\s*\\.\\.\\s*(${NUMBER})$`)

export type Parsed = { conditions: { op: string; value: string }[]; error?: undefined } | { error: string; conditions?: undefined }

/**
 * Reads a number filter typed as shorthand: `5`, `>1`, `>=1` (or `≥1`), `<5`, `<=5`, `!=5`, or
 * `1..5` (both ends included). A Unicode minus and a decimal comma read as `-` and `.`. An empty text
 * is no filter. Errors: a decimal on a whole-number field, a range whose ends are reversed, an
 * operator the field doesn't take, or text that isn't shorthand at all.
 *
 * `minor` is the currency of a field that counts its smallest unit: the numbers are amounts in the
 * major one (`>=50` is `gte` 5000), and one that can't be read without guessing, a comma among
 * them, is an error.
 */
export function parseNumber(text: string, { integer = false, allowed = KIND_OPS.number, label = '', minor = null }: { integer?: boolean; allowed?: readonly string[]; label?: string; minor?: string | null } = {}): Parsed {
  const source = text.replace(/−/g, '-').trim()
  if (!source) return { conditions: [] }
  const range = RANGE.exec(source)
  const single = range ? null : SINGLE.exec(source)
  if (!range && !single) return { error: t('filter.shorthand_help') }
  const typed = range ? [range[1], range[2]] : [single![2]]
  const amounts = minor ? typed.map((amount) => minorUnits(amount, minor)) : []
  if (amounts.includes(null)) return { error: t('form.enter_amount', { example: exampleAmount(minor!) }) }
  const numbers = minor ? (amounts as string[]) : typed.map((number) => number.replace(',', '.'))
  if (integer && numbers.some((number) => number.includes('.'))) return { error: t('filter.whole_numbers') }
  if (range) {
    if (exceeds(numbers[0], numbers[1])) return { error: t('filter.range_reversed') }
    if (!allowed.includes('gte') || !allowed.includes('lte')) return { error: t('filter.op_unavailable', { op: t('filter.op_between'), label }) }
    return { conditions: [{ op: 'gte', value: numbers[0] }, { op: 'lte', value: numbers[1] }] }
  }
  const op = TYPED_OP[single![1] ?? '=']
  if (!allowed.includes(op)) return { error: t('filter.op_unavailable', { op: OP_SYMBOL[op]!, label }) }
  return { conditions: [{ op, value: numbers[0] }] }
}

/** A stored amount as it is typed, or `value` as it is when `field` isn't one (or holds other text). */
const typedNumber = (value: string, minor: string | null) => (minor && /^[+-]?\d+$/.test(value) ? majorText(value.replace(PLUS, ''), minor) : value)

/** A number filter's conditions as the shorthand that reads back to them (`''` when they don't). */
export function numberText(conditions: Condition[], minor: string | null = null): string {
  const gte = conditions.find((condition) => condition.op === 'gte')
  const lte = conditions.find((condition) => condition.op === 'lte')
  if (conditions.length === 2 && gte && lte) return `${typedNumber(gte.value, minor)}..${typedNumber(lte.value, minor)}`
  if (conditions.length !== 1) return ''
  const [only] = conditions
  if (only.op === 'eq') return typedNumber(only.value, minor)
  const symbol = ASCII_OP[only.op]
  return symbol ? `${symbol}${typedNumber(only.value, minor)}` : ''
}

/** The words a parsed number filter will read as (`Quantity > 1`). */
export function numberPreview(label: string, conditions: { op: string; value: string }[], minor: string | null = null): string {
  const shown = (value: string) => (minor ? moneyText(value, minor) : value)
  if (conditions.length === 2) return t('filter.chip_between', { label, from: shown(conditions[0].value), to: shown(conditions[1].value) })
  if (conditions.length !== 1) return ''
  return t('filter.chip', { label, conditions: t('filter.condition', { op: OP_SYMBOL[conditions[0].op] ?? conditions[0].op, value: shown(conditions[0].value) }) })
}

// ── Text shorthand ─────────────────────────────────────────────────────────────────────────────

/**
 * A text filter as typed: `"quoted"` is an exact match (`eq`), anything else uses `mode`
 * (`contains` unless the field only compares exactly). Empty text is no filter.
 */
export function parseText(text: string, mode: Mode, allowed: readonly string[]): { op: string; value: string }[] {
  const source = text.trim()
  if (!source) return []
  const quoted = /^["“”«](.*)["“”»]$/s.exec(source)
  if (quoted && allowed.includes('eq')) return [{ op: 'eq', value: quoted[1] }]
  const op = allowed.includes(mode) ? mode : allowed.includes('contains') ? 'contains' : 'eq'
  return [{ op, value: source }]
}

// ── Relative dates ─────────────────────────────────────────────────────────────────────────────

/** The presets a date filter offers first, as `within` tokens. */
export const PRESETS = ['today', 'yesterday', '7d', '30d', '90d', 'mtd', 'last_month', 'ytd'] as const

/** A `within` token's name: "Today", "Last 7 days" (any `Nd`), "Month to date"… */
export function presetLabel(token: string): string {
  switch (token) {
    case 'today':
      return t('filter.preset_today')
    case 'yesterday':
      return t('filter.preset_yesterday')
    case 'mtd':
      return t('filter.preset_mtd')
    case 'qtd':
      return t('filter.preset_qtd')
    case 'ytd':
      return t('filter.preset_ytd')
    case 'last_month':
      return t('filter.preset_last_month')
  }
  const days = /^([1-9]\d{0,2})d$/.exec(token)
  return days ? t('filter.preset_days', { count: Number(days[1]) }) : token
}

export function formatDay(day: string): string {
  return startOfDay(day).toLocaleDateString(activeLocale(), { dateStyle: 'medium' })
}

/** A date filter read back: its mode, its period or days, or `null` when it isn't one this reads. */
export interface DateValue {
  mode: Mode
  token?: string
  from?: string
  to?: string
}

export function readDate(field: JsonSchema, conditions: Condition[]): DateValue | null {
  if (conditions.length === 0) return null
  const empty = conditions.find((condition) => condition.op === 'null')
  if (empty) return { mode: empty.value === 'true' ? 'empty' : 'present' }
  if (conditions.length === 1 && conditions[0].op === 'within') return { mode: 'within', token: conditions[0].value }
  const kind = kindOf(field)
  if (kind === 'day') {
    const days = readDays(dayKind(field), conditions)
    if (days) return { mode: days.op, from: days.from, to: days.to }
    return conditions.every((condition) => ['gt', 'gte', 'lt', 'lte'].includes(condition.op)) ? { mode: 'exact' } : null
  }
  const byOp = (op: string) => conditions.find((condition) => condition.op === op)?.value
  if (conditions.length === 1) {
    const [only] = conditions
    if (only.op === 'eq') return { mode: 'on', from: only.value }
    if (only.op === 'lt') return { mode: 'before', from: only.value }
    if (only.op === 'gt') return { mode: 'after', from: only.value }
  }
  if (conditions.length === 2 && byOp('gte') && byOp('lte')) return { mode: 'between', from: byOp('gte'), to: byOp('lte') }
  return null
}

/** The conditions of a day form (`on`, `before`, `after`, `between`) on a date, time or instant field. */
export function dateConditions(field: JsonSchema, mode: Mode, from: string, to?: string): Condition[] {
  const name = nameOf(field)
  if (kindOf(field) === 'day') return dayConditions(name, dayKind(field), mode as DayOp, from, to)
  switch (mode) {
    case 'on':
      return [{ field: name, op: 'eq', value: from }]
    case 'before':
      return [{ field: name, op: 'lt', value: from }]
    case 'after':
      return [{ field: name, op: 'gt', value: from }]
    default:
      return [{ field: name, op: 'gte', value: from }, { field: name, op: 'lte', value: to ?? from }]
  }
}

// ── Words ──────────────────────────────────────────────────────────────────────────────────────

/** A field value's words: an enum's label, Yes / No, a relation's title, an amount, a quoted text. */
function valueText(field: JsonSchema, kind: Kind, value: string, labels?: Labels, slug?: string): string {
  if (kind === 'enum') return optionLabel(field, value)
  if (kind === 'bool') return booleanLabel(field, value === 'true')
  if (kind === 'relation' || kind === 'many') return relationLabel(slug, nameOf(field), value, labels)
  if (kind === 'text') return t('filter.quoted', { value })
  if (kind === 'date') return /^\d{4}-\d{2}-\d{2}$/.test(value) ? formatDay(value) : value
  const minor = kind === 'number' ? minorCurrency(field) : null
  return minor ? moneyText(value, minor) : value
}

/** A boolean's label for `value`: its titled branch, else Yes / No. */
export function booleanLabel(schema: JsonSchema, value: boolean): string {
  return schema.oneOf?.find((branch) => branch.const === value)?.title ?? (value ? t('record.yes') : t('record.no'))
}

// The titles of relation values picked in a panel, kept for the chip until the list's own labels
// for them arrive with the next reply.
const pickedTitles = new Map<string, string>()

export function rememberTitle(slug: string, field: string, value: string, title: string) {
  pickedTitles.set(`${slug}␟${field}␟${value}`, title)
}

export function relationLabel(slug: string | undefined, field: string, value: string, labels?: Labels): string {
  const known = labels?.[field]?.[value]
  if (known !== undefined && known !== null) return display(known)
  return pickedTitles.get(`${slug ?? ''}␟${field}␟${value}`) ?? `#${value}`
}

/** A chip's parts: its label, its mode and the words of each value. */
export interface ChipParts {
  label: string
  mode: Mode | null
  /** The operator's words (`is any of`), or `''` when the values say it all. */
  op: string
  values: string[]
  /** The whole filter as one sentence, for a tooltip and assistive technology. */
  summary: string
}

/** A field filter's chip. */
export function fieldChip(field: JsonSchema, conditions: Condition[], labels?: Labels, slug?: string): ChipParts {
  const label = labelOf(field)
  const kind = kindOf(field)
  const summary = summarize(field, conditions, labels, slug)
  const empty = conditions.find((condition) => condition.op === 'null')
  if (empty) {
    const mode: Mode = empty.value === 'true' ? 'empty' : 'present'
    return { label, mode, op: modeWord(mode), values: [], summary }
  }
  const shown = (value: string) => valueText(field, kind, value, labels, slug)
  if (kind === 'date' || kind === 'day' || kind === 'time') {
    const date = readDate(field, conditions)
    if (date?.mode === 'within') return { label, mode: 'within', op: modeWord('within'), values: [presetLabel(date.token!)], summary }
    if (date && date.mode !== 'exact' && date.from) {
      const day = (text: string) => (kind === 'time' ? text : formatDay(text))
      const values = date.mode === 'between' ? [`${day(date.from)} – ${day(date.to ?? date.from)}`] : [day(date.from)]
      return { label, mode: date.mode, op: modeWord(date.mode), values, summary }
    }
  }
  if (kind === 'number' || kind === 'date' || kind === 'day' || kind === 'time') {
    const gte = conditions.find((condition) => condition.op === 'gte')
    const lte = conditions.find((condition) => condition.op === 'lte')
    if (conditions.length === 2 && gte && lte) return { label, mode: 'between', op: modeWord('between'), values: [`${shown(gte.value)} – ${shown(lte.value)}`], summary }
    if (conditions.length === 1 && OP_SYMBOL[conditions[0].op]) {
      const mode = (kind === 'number' ? conditions[0].op : 'exact') as Mode
      return { label, mode, op: OP_SYMBOL[conditions[0].op]!, values: [shown(conditions[0].value)], summary }
    }
    if (kind !== 'number') return { label, mode: 'exact', op: '', values: [summary.slice(label.length).trim()], summary }
  }
  if (conditions.length === 1) {
    const [only] = conditions
    const listed = only.op === 'in' || kind === 'many'
    const values = listed ? splitList(only.value).map(shown) : [shown(only.value)]
    if (kind === 'enum' || kind === 'relation') {
      const mode: Mode = only.op === 'ne' ? 'ne' : 'in'
      return { label, mode, op: modeWord(mode, values.length), values, summary }
    }
    const mode = (only.op === 'in' ? 'eq' : only.op) as Mode
    return { label, mode, op: modeWord(mode, values.length), values, summary }
  }
  return { label, mode: null, op: '', values: [summary.slice(label.length).trim()], summary }
}

/** A named filter's chip: the toggle's label, or its label and values. */
export function namedChip(filter: NamedFilter, value: string, slug?: string): ChipParts {
  if (isToggle(filter)) return { label: filter.label, mode: null, op: '', values: [], summary: filter.label }
  const values = namedValues(filter, value, slug)
  return { label: filter.label, mode: null, op: '', values, summary: t('filter.named_chip', { label: filter.label, values: values.join(t('filter.list_separator')) }) }
}

/** A named filter's value(s) in words: a provider's label once its options are cached, a choice's title. */
export function namedValues(filter: NamedFilter, value: string, slug?: string): string[] {
  const schema = filter.input_schema
  const offered = filter.options === 'dynamic' && slug ? peek<{ data: Choice[] }>(filterOptionsKey(slug, filter.name))?.data : undefined
  const shown = (item: string) => {
    const choice = offered?.find((option) => String(option.value) === item)
    if (choice) return choice.label
    if (schema.type === 'boolean') return booleanLabel(schema, item === 'true' || item === '1')
    const items = schema.items
    if (schema.enum || schema.oneOf) return optionLabel(schema, item)
    if (items && (items.enum || items.oneOf)) return optionLabel(items, item)
    return item
  }
  return (schema.type === 'array' ? splitList(value) : [value]).map(shown)
}

/** A named filter's chip text: "Low stock", or "Color: green". */
export function namedSummary(filter: NamedFilter, value: string, resource?: string): string {
  return namedChip(filter, value, resource).summary
}

/** Up to two values, then `+n`: "Pending, Paid +1". */
export function shortValues(values: string[]): string {
  const head = values.slice(0, 2).join(t('filter.list_separator'))
  return values.length > 2 ? `${head} ${t('filter.more_values', { count: values.length - 2 })}` : head
}

/** A chip's word for an operator (`is any of`); the symbols are the same in every language. */
function opWord(op: string): string {
  const words: Record<string, () => string> = {
    eq: () => t('filter.op_eq'), ne: () => t('filter.op_ne'), contains: () => t('filter.op_contains'),
    in: () => t('filter.op_in'), has: () => t('filter.op_has'), has_none: () => t('filter.op_has_none'), within: () => t('filter.op_within'),
  }
  return words[op]?.() ?? OP_SYMBOL[op] ?? op
}

/** A filter's text, such as `Status is any of Draft, In review` or `Published on 2 Dec 2026`. */
export function summarize(field: JsonSchema, conditions: Condition[], labels?: Labels, slug?: string): string {
  const label = labelOf(field)
  const empty = conditions.find((condition) => condition.op === 'null')
  if (empty) return t(empty.value === 'true' ? 'filter.chip_empty' : 'filter.chip_present', { label })
  const kind = kindOf(field)
  const shown = (value: string) => {
    if (kind === 'date' || kind === 'day') return value
    return valueText(field, kind, value, labels, slug)
  }
  if (kind === 'day') {
    const days = readDays(dayKind(field), conditions)
    if (days) {
      const day = formatDay(days.from)
      if (days.op === 'between') return t('filter.chip_days', { label, from: day, to: formatDay(days.to!) })
      return t(days.op === 'on' ? 'filter.chip_on' : days.op === 'before' ? 'filter.chip_before' : 'filter.chip_after', { label, day })
    }
  }
  const gte = conditions.find((condition) => condition.op === 'gte')
  const lte = conditions.find((condition) => condition.op === 'lte')
  if (gte && lte && conditions.length === 2) return t('filter.chip_between', { label, from: shown(gte.value), to: shown(lte.value) })
  const parts = conditions.map((condition) => {
    if (condition.op === 'within') return t('filter.condition', { op: opWord('within'), value: presetLabel(condition.value) })
    const listed = condition.op === 'in' || kind === 'many'
    const values = listed ? splitList(condition.value) : [condition.value]
    // `in` with one value reads "is", as its chip does.
    const op = condition.op === 'in' && values.length === 1 ? 'eq' : condition.op
    return t('filter.condition', { op: opWord(op), value: values.map(shown).join(t('filter.list_separator')) })
  })
  return t('filter.chip', { label, conditions: parts.join(t('filter.and')) })
}

// ── Switching a filter's operator ──────────────────────────────────────────────────────────────

/** The values a field filter holds, whatever its operator (`in`'s list, `eq`'s one). */
export function valuesOf(conditions: Condition[]): string[] {
  const listed = conditions.find((condition) => ['in', 'eq', 'ne', 'has', 'has_none'].includes(condition.op))
  if (!listed) return []
  return listed.op === 'in' || listed.op === 'has' || listed.op === 'has_none' ? splitList(listed.value) : [listed.value]
}

/**
 * A field filter switched to `mode`, keeping what it can of its value; `null` when the new mode
 * needs a value the filter doesn't have (the panel opens in that mode instead).
 */
export function switchMode(field: JsonSchema, conditions: Condition[], mode: Mode): Condition[] | null {
  const name = nameOf(field)
  if (mode === 'empty' || mode === 'present') return [{ field: name, op: 'null', value: mode === 'empty' ? 'true' : 'false' }]
  const kind = kindOf(field)
  const values = valuesOf(conditions)
  const ops = allowedOps(field)
  switch (kind) {
    case 'enum':
    case 'relation':
      if (!values.length) return null
      if (mode === 'ne') return values.length === 1 ? [{ field: name, op: 'ne', value: values[0] }] : null
      return [inCondition(name, values, ops)]
    case 'many':
      return values.length ? [{ field: name, op: mode, value: joinList(values) }] : null
    case 'bool':
    case 'uuid':
    case 'text': {
      const text = conditions.find((condition) => condition.op !== 'null')?.value
      if (text === undefined || (kind === 'text' && !['contains', 'eq'].includes(mode))) return null
      return [{ field: name, op: kind === 'text' ? mode : 'eq', value: text }]
    }
    case 'number': {
      const gte = conditions.find((condition) => condition.op === 'gte')
      const single = conditions.length === 1 && conditions[0].op !== 'null' ? conditions[0].value : gte?.value
      if (single === undefined) return null
      if (mode === 'between') return [{ field: name, op: 'gte', value: single }, { field: name, op: 'lte', value: conditions.find((condition) => condition.op === 'lte')?.value ?? single }]
      return [{ field: name, op: mode, value: single }]
    }
    default: {
      const date = readDate(field, conditions)
      if (!date?.from || !['on', 'before', 'after', 'between'].includes(mode)) return null
      return dateConditions(field, mode, date.from, mode === 'between' ? date.to ?? date.from : undefined)
    }
  }
}

/** `in` with `values` (or `eq` with one value on a field that doesn't take `in`). */
export function inCondition(name: string, values: string[], ops: readonly string[]): Condition {
  return values.length === 1 && !ops.includes('in') ? { field: name, op: 'eq', value: values[0] } : { field: name, op: 'in', value: joinList(values) }
}

/** `conditions` with `field`'s replaced by `next`, in the place the field's first one held. */
export function replaceField(conditions: Condition[], field: string, next: Condition[]): Condition[] {
  const at = conditions.findIndex((condition) => condition.field === field)
  const rest = conditions.filter((condition) => condition.field !== field)
  if (at < 0) return [...rest, ...next]
  const before = conditions.slice(0, at).filter((condition) => condition.field !== field).length
  return [...rest.slice(0, before), ...next, ...rest.slice(before)]
}

// ── Matching typed text ────────────────────────────────────────────────────────────────────────

/** `text` folded for matching: no accents, lower case. */
export function fold(text: string): string {
  return text.normalize('NFD').replace(/\p{M}/gu, '').toLocaleLowerCase(activeLocale())
}

/** `text`'s words, folded. */
export function wordsOf(text: string): string[] {
  return fold(text).split(/[^\p{L}\p{N}]+/u).filter(Boolean)
}

/** Whether every query word starts a word of `words`. */
export function matchesWords(query: readonly string[], words: readonly string[]): boolean {
  return query.length > 0 && query.every((word) => words.some((candidate) => candidate.startsWith(word)))
}

// ── The resource's filters ─────────────────────────────────────────────────────────────────────

/** A filter the list offers: a filterable field, or a named filter. */
export type FilterTarget = { type: 'field'; name: string; label: string; field: JsonSchema } | { type: 'named'; name: string; label: string; filter: NamedFilter }

/** The list's filters: its filterable fields, then its named filters. */
export function filterTargets(resource: ResourceSchema): FilterTarget[] {
  const fields = resource.fields.filter((field) => field['x-admin']?.filterable && field['x-admin']?.name && allowedOps(field).length > 0)
  return [
    ...fields.map((field): FilterTarget => ({ type: 'field', name: nameOf(field), label: labelOf(field), field })),
    ...(resource.filters ?? []).map((filter): FilterTarget => ({ type: 'named', name: filter.name, label: filter.label, filter })),
  ]
}

/** The pinned filters, at most three, without names this viewer can't filter by. */
export function pinnedTargets(resource: ResourceSchema, targets: FilterTarget[]): FilterTarget[] {
  const pinned: FilterTarget[] = []
  for (const name of resource.quick_filters ?? []) {
    const found = targets.find((candidate) => candidate.name === name)
    if (found && !pinned.includes(found)) pinned.push(found)
    if (pinned.length === 3) break
  }
  return pinned
}

/** The choices a named filter offers without asking the server: its enum or titled values. */
export function staticChoices(filter: NamedFilter): { value: string; label: string }[] {
  const schema = filter.input_schema
  const source = schema.type === 'array' ? schema.items : schema
  if (!source || (!source.enum && !source.oneOf)) return []
  return optionsOf(source).map((option) => ({ value: String(option.value), label: option.label }))
}

if (__BACKROOM_TEST__ && typeof window !== 'undefined') {
  ;(window as unknown as { __backroomFilters?: object }).__backroomFilters = { parseNumber, parseText, presetLabel, numberText, numberPreview, matchesWords, wordsOf, replaceField, modesOf, switchMode, shortValues }
}
