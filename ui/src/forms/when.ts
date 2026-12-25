import type { JsonSchema } from '../api/types'

/** A condition in its wire form (`x-admin.visible_when`). */
export interface Clause {
  op: string
  col?: string
  val?: unknown
  vals?: unknown[]
  is_null?: boolean
  items?: Clause[]
}

/** A controller's domain: the fixture's `controllers` entries have the same shape. */
export interface Domain {
  kind: string
  values?: unknown[]
  int_range?: { min: number; max: number } | null
}

/** A field's domain from its manifest schema (an integer `.choices` is an enum of numbers). */
export function domainOf(schema: JsonSchema): Domain {
  if (schema.enum) return { kind: 'enum', values: schema.enum.filter((value) => value !== null) }
  const type = [schema.type].flat().find((candidate) => candidate !== 'null')
  if (type === 'string' && schema.format && ['date', 'date-time', 'date-time-local'].includes(schema.format)) return { kind: schema.format }
  return type === 'boolean' ? { kind: 'bool' } : type === 'integer' ? { kind: 'integer', int_range: schema['x-admin']?.int_range } : { kind: 'other' }
}

const INVALID = Symbol()
const SET = Symbol()

// Compare wall clocks on a neutral timeline. Only instants carry a UTC offset.
// Keep subsecond digits out of Date, which would discard the last six.
function dateValue(kind: string, value: unknown): bigint {
  const match = typeof value === 'string' && /^(\d{4}-\d\d-\d\d)(?:T([01]\d|2[0-3]):([0-5]\d)(?::([0-5]\d)(?:\.(\d{1,9}))?)?(Z|[+-](?:[01]\d|2[0-3]):[0-5]\d)?)?$/.exec(value)
  if (!match || match[0] !== value) throw INVALID
  const [, date, hour, minute, second = '00', fraction = '', zone] = match
  if ((kind === 'date') === Boolean(hour) || (kind === 'date-time') !== Boolean(zone)) throw INVALID
  const day = new Date(date + 'T00:00:00Z')
  if (!Number.isFinite(+day) || day.toISOString().slice(0, 10) !== date) throw INVALID
  const millis = hour ? Date.parse(date + 'T' + hour + ':' + minute + ':' + second + (zone || 'Z')) : +day
  if (!Number.isFinite(millis)) throw INVALID
  return BigInt(millis) * 1000000n + BigInt(fraction.padEnd(9, '0'))
}

/** The shared `decode`: `null` for empty (`null`, missing, `""`); throws `INVALID` outside the domain. */
function decode(domain: Domain | undefined, value: unknown): unknown {
  if (!domain) throw INVALID
  if (value === undefined || value === null || value === '') return null
  const { kind, int_range: range } = domain
  if (kind === 'date' || kind === 'date-time' || kind === 'date-time-local') return dateValue(kind, value)
  if (kind === 'bool' ? typeof value === 'boolean' : kind === 'enum' ? (typeof value === 'string' || typeof value === 'number') && domain.values!.includes(value) : kind === 'integer' ? Boolean(range) && Number.isSafeInteger(value) && (value as number) >= range!.min && (value as number) <= range!.max : true) {
    return kind === 'bool' || kind === 'enum' || kind === 'integer' ? value : SET
  }
  throw INVALID
}

function evaluate(clause: Clause, domain: (name: string) => Domain | undefined, row: Record<string, unknown>): boolean {
  if (clause.items) {
    // Every item is evaluated, so an invalid operand anywhere is reported (as in the kernel).
    const results = clause.items.map((item) => evaluate(item, domain, row))
    return clause.op === 'and' ? results.every(Boolean) : results.some(Boolean)
  }
  const controller = domain(clause.col!)
  // Presence reads emptiness only, never the range decoder: any controller can be tested for it.
  if (clause.op === 'is_null') {
    if (!controller) throw INVALID
    const raw = row[clause.col!]
    return (raw === undefined || raw === null || raw === '') === clause.is_null
  }
  const value = decode(controller, row[clause.col!])
  if (typeof value === 'bigint') {
    const bound = decode(controller, clause.val)
    if (typeof bound !== 'bigint') throw INVALID
    switch (clause.op) {
      case 'lt': return value < bound
      case 'lte': return value <= bound
      case 'gt': return value > bound
      case 'gte': return value >= bound
    }
  }
  const literal = (raw: unknown) => {
    try {
      return decode(controller, raw)
    } catch {
      return undefined
    }
  }
  const hit = (clause.op === 'in' ? clause.vals! : [clause.val]).some((raw) => value !== null && literal(raw) === value)
  return value !== null && (clause.op === 'ne' ? !hit : hit)
}

/** Whether `clause` holds on `row`, or `'invalid'` when an operand is outside its domain. */
export function holds(clause: Clause, domain: (name: string) => Domain | undefined, row: Record<string, unknown>): boolean | 'invalid' {
  try {
    return evaluate(clause, domain, row)
  } catch (error) {
    if (error === INVALID) return 'invalid'
    throw error
  }
}

/** `clause` on `row`, its controllers looked up among `fields` by `x-admin.name`. */
export function condition(clause: Clause, fields: JsonSchema[], row: Record<string, unknown>): boolean | 'invalid' {
  return holds(clause, (name) => {
    const field = fields.find((candidate) => candidate['x-admin']?.name === name)
    return field && domainOf(field)
  }, row)
}

/** Whether a field with `x-admin.visible_when` shows on `row`: an invalid operand shows it (the server decides). */
export function visible(schema: JsonSchema, fields: JsonSchema[], row: Record<string, unknown>): boolean {
  const clause = schema['x-admin']?.visible_when
  return !clause || condition(clause, fields, row) !== false
}

// The jsdom tests read the parity fixture through the same evaluator (the test build only).
if (__BACKROOM_TEST__ && typeof window !== 'undefined') (window as unknown as { __backroomWhen?: object }).__backroomWhen = { holds }
