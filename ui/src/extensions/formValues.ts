// What a form element may store in a field, and how its text parses: the same values the field's
// native control stores. Shared by the SPA's form binding and the kit's `fakeForm`, so an element
// tested against the harness meets the rules backroom applies. It imports nothing, so the harness
// bundles it without the SPA.

/** The parts of a field's schema the rules read. */
export interface ValueSchema {
  type?: string | string[]
  enum?: unknown[]
  format?: string
  'x-admin'?: {
    kind?: string
    relation?: unknown
    options?: unknown
    toggle?: unknown
    [key: string]: unknown
  } | null
}

/** How the form holds a member: the native control that would edit it. */
export type MemberKind = 'text' | 'integer' | 'float' | 'decimal' | 'bool' | 'enum' | 'date' | 'time' | 'date_time' | 'timestamp' | 'relation' | 'provider'

/** What the field's native control can't do, beyond its schema. */
export interface ValueContext {
  /** A belongs-to with a write purpose: its picker can't be emptied. */
  picker?: boolean
  /** The empty control shows a placeholder (a server default, a `slug_from` source). */
  placeholder?: boolean
  /** An integer's exact digits as the form holds them: a safe one as a `number`. */
  exact: (digits: string) => unknown
}

/** A value to store (`undefined` clears), or text to keep as a draft, or why neither. */
export type Checked = { ok: true; value: unknown } | { ok: true; draft: string } | { ok: false; code: 'invalid_value' | 'lossy' }

const types = (schema: ValueSchema): string[] => (Array.isArray(schema.type) ? schema.type : schema.type ? [schema.type] : [])

/** Whether the field's schema allows `null`. */
export const nullable = (schema: ValueSchema): boolean => types(schema).includes('null') || (schema.enum?.includes(null) ?? false)

const primary = (schema: ValueSchema): string => types(schema).find((type) => type !== 'null') ?? 'string'

/** The member's kind, in the order the native form picks its control. */
export function memberKind(schema: ValueSchema): MemberKind {
  const hints = schema['x-admin'] ?? {}
  if (hints.kind === 'date_time' || schema.format === 'date-time-local') return 'date_time'
  if (hints.kind === 'decimal') return 'decimal'
  if (hints.kind === 'time') return 'time'
  if (hints.options === 'dynamic') return 'provider'
  if (hints.relation) return 'relation'
  if (schema.enum) return 'enum'
  const type = primary(schema)
  if (type === 'boolean') return 'bool'
  if (type === 'integer') return 'integer'
  if (type === 'number') return 'float'
  if (schema.format === 'date-time') return 'timestamp'
  if (schema.format === 'date') return 'date'
  if (schema.format === 'time') return 'time'
  return 'text'
}

/** A canonical key for a scalar: an exact integer by its digits, so `{ digits }`, `bigint` and a safe number compare. */
export function scalarKey(value: unknown): string {
  if (typeof value === 'bigint') return value.toString()
  if (typeof value === 'number') return Number.isInteger(value) ? String(value) : JSON.stringify(value)
  if (value !== null && typeof value === 'object' && typeof (value as { digits?: unknown }).digits === 'string') return (value as { digits: string }).digits
  return JSON.stringify(value) ?? 'undefined'
}

const INTEGER = /^-?\d+$/
/** `-0012` → `-12`, `-0` → `0`. */
const digitsOf = (text: string): string => {
  const trimmed = text.replace(/^(-?)0+(?=\d)/, '$1')
  return trimmed === '-0' ? '0' : trimmed
}

/** An integer value as given to `set`: a safe number, `{ digits }` or a `bigint`. */
function integer(value: unknown, context: ValueContext): Checked {
  if (typeof value === 'number') {
    if (!Number.isInteger(value)) return { ok: false, code: 'invalid_value' }
    if (!Number.isSafeInteger(value)) return { ok: false, code: 'lossy' }
    return { ok: true, value: Object.is(value, -0) ? 0 : value }
  }
  if (typeof value === 'bigint') return { ok: true, value: context.exact(value.toString()) }
  const digits = value !== null && typeof value === 'object' ? (value as { digits?: unknown }).digits : undefined
  if (typeof digits === 'string' && INTEGER.test(digits)) return { ok: true, value: context.exact(digitsOf(digits)) }
  return { ok: false, code: 'invalid_value' }
}

/** An integer choice's digits (a safe number or an exact integer), else `null`. */
function integerChoice(choice: unknown): string | null {
  if (typeof choice === 'number') return Number.isInteger(choice) ? String(choice) : null
  const digits = choice !== null && typeof choice === 'object' ? (choice as { digits?: unknown }).digits : undefined
  return typeof digits === 'string' ? digits : null
}

/**
 * `value` as one of `choices`, which is what is stored. An integer in any exact form (a safe
 * number, a `bigint`, `{ digits }`) matches an integer choice by its digits; anything else matches
 * only itself.
 */
function choice(choices: readonly unknown[], value: unknown): Checked {
  let digits: string | null = null
  if (typeof value === 'number' && Number.isInteger(value)) {
    if (!Number.isSafeInteger(value)) return { ok: false, code: 'lossy' }
    digits = String(value)
  } else if (typeof value === 'bigint') digits = value.toString()
  else if (value !== null && typeof value === 'object') {
    const given = (value as { digits?: unknown }).digits
    if (typeof given !== 'string' || !INTEGER.test(given)) return REFUSED
    digits = digitsOf(given)
  }
  const option = choices.find((option) => option !== null && (digits === null ? option === value : integerChoice(option) === digits))
  return option === undefined ? REFUSED : { ok: true, value: option }
}

const DATE = /^(\d{4})-(\d{2})-(\d{2})$/
const TIME = /^(\d{2}):(\d{2})(?::(\d{2})(?:\.\d+)?)?$/
const STAMP = /^(\d{4}-\d{2}-\d{2})T(\d{2}:\d{2}(?::\d{2}(?:\.\d+)?)?)(Z|[+-]\d{2}:\d{2})?$/

/** A real calendar date: `2026-02-30` isn't. */
function realDate(text: string): boolean {
  const parts = DATE.exec(text)
  if (!parts) return false
  const [year, month, day] = [Number(parts[1]), Number(parts[2]), Number(parts[3])]
  // `setUTCFullYear`, not `Date.UTC`, which reads years 0–99 as 1900–1999.
  const date = new Date(0)
  date.setUTCFullYear(year, month - 1, day)
  return date.getUTCFullYear() === year && date.getUTCMonth() === month - 1 && date.getUTCDate() === day
}

/** A real clock time: `24:00` and `12:60` aren't. */
function realTime(text: string): boolean {
  const parts = TIME.exec(text)
  return Boolean(parts) && Number(parts![1]) < 24 && Number(parts![2]) < 60 && (parts![3] === undefined || Number(parts![3]) < 60)
}

/** Whether `text` is the wire form of `kind`, checked against the calendar and the clock. */
function wireForm(kind: 'date' | 'time' | 'date_time' | 'timestamp', text: string): boolean {
  if (kind === 'date') return realDate(text)
  if (kind === 'time') return realTime(text)
  const parts = STAMP.exec(text)
  if (!parts || !realDate(parts[1]) || !realTime(parts[2])) return false
  if (kind === 'date_time') return parts[3] === undefined
  const offset = parts[3]
  return offset !== undefined && (offset === 'Z' || (Number(offset.slice(1, 3)) < 24 && Number(offset.slice(4)) < 60))
}

/** The value emptying the native control stores; `null` refusal when it can't be emptied. */
export function cleared(schema: ValueSchema, context: Omit<ValueContext, 'exact'> = {}): { value: unknown } | null {
  const kind = memberKind(schema)
  const canBeNull = nullable(schema)
  if (kind === 'text') return { value: canBeNull ? null : '' }
  if (kind === 'bool') return canBeNull ? { value: null } : null
  if (kind === 'relation' && context.picker) return null
  if (kind === 'relation' || kind === 'provider') return { value: canBeNull && !context.placeholder ? null : undefined }
  return { value: canBeNull ? null : undefined }
}

const REFUSED: Checked = { ok: false, code: 'invalid_value' }
const clear = (schema: ValueSchema, context: ValueContext): Checked => {
  const empty = cleared(schema, context)
  return empty ? { ok: true, value: empty.value } : REFUSED
}

/** Checks a value given to `set`: what to store, or why not. */
export function checkSet(schema: ValueSchema, value: unknown, context: ValueContext): Checked {
  const kind = memberKind(schema)
  if (value === undefined) return clear(schema, context)
  if (value === null) return nullable(schema) && !(kind === 'relation' && context.picker) ? { ok: true, value: null } : REFUSED
  switch (kind) {
    case 'text':
      return typeof value === 'string' ? { ok: true, value } : REFUSED
    case 'integer':
      return integer(value, context)
    case 'float':
      return typeof value === 'number' && Number.isFinite(value) ? { ok: true, value } : REFUSED
    case 'decimal':
      if (value === '') return clear(schema, context)
      return typeof value === 'string' && /^-?\d+(\.\d+)?$/.test(value) ? { ok: true, value } : REFUSED
    case 'bool':
      return typeof value === 'boolean' ? { ok: true, value } : REFUSED
    case 'enum':
      return choice(schema.enum!, value)
    case 'date':
    case 'time':
    case 'date_time':
    case 'timestamp':
      if (value === '') return clear(schema, context)
      return typeof value === 'string' && wireForm(kind, value) ? { ok: true, value } : REFUSED
    case 'relation':
      if (typeof value === 'string') return value === '' ? REFUSED : { ok: true, value }
      return integer(value, context)
    case 'provider': {
      const type = primary(schema)
      if (type === 'integer') return integer(value, context)
      if (type === 'number') return typeof value === 'number' && Number.isFinite(value) ? { ok: true, value } : REFUSED
      if (type === 'boolean') return typeof value === 'boolean' ? { ok: true, value } : REFUSED
      return typeof value === 'string' && value !== '' ? { ok: true, value } : REFUSED
    }
  }
}

const FLOAT = /^-?(\d+\.?\d*|\.\d+)([eE][-+]?\d+)?$/

/** Parses text given to `setDraft`: a value to store, text to keep as a draft, or why neither. */
export function parseDraft(schema: ValueSchema, text: string, context: ValueContext): Checked {
  if (typeof text !== 'string') return REFUSED
  const kind = memberKind(schema)
  if (kind === 'bool' || kind === 'enum' || kind === 'relation' || kind === 'provider') return REFUSED
  if (kind === 'text') return text === '' ? clear(schema, context) : { ok: true, value: text }
  const trimmed = text.trim()
  if (trimmed === '') return clear(schema, context)
  switch (kind) {
    case 'integer':
      return INTEGER.test(trimmed) ? { ok: true, value: context.exact(digitsOf(trimmed)) } : { ok: true, draft: text }
    case 'float':
      return FLOAT.test(trimmed) && Number.isFinite(Number(trimmed)) ? { ok: true, value: Number(trimmed) } : { ok: true, draft: text }
    case 'decimal':
      return /^-?\d+(\.\d+)?$/.test(trimmed) ? { ok: true, value: trimmed } : { ok: true, draft: text }
    default: {
      const value = kind === 'date_time' ? trimmed.replace(/^(\d{4}-\d{2}-\d{2}) +(?=\d)/, '$1T') : trimmed
      return wireForm(kind, value) ? { ok: true, value } : { ok: true, draft: text }
    }
  }
}
