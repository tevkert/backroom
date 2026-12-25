// Integers beyond 2^53 kept exact: the class the readers produce, and the writer that sends them
// back as the same JSON numbers. It imports nothing, so any module may use it.

type Reviver = (key: string, value: unknown, context?: { source?: string }) => unknown

/** `JSON.rawJSON`, read when used: a runtime may lack it, and a test removes it after the bundle loads. */
const rawJson = () => (JSON as unknown as { rawJSON?: (text: string) => unknown }).rawJSON

/** An integer beyond 2^53 (such as a 64-bit key), kept as its exact digits; it serializes back as the same JSON number. */
export class ExactInteger {
  readonly digits: string

  constructor(digits: string) {
    this.digits = digits
  }

  toString(): string {
    return this.digits
  }

  toJSON(): unknown {
    const raw = rawJson()
    return raw ? raw(this.digits) : Number(this.digits)
  }
}

/**
 * `JSON.stringify(value)` with every [`ExactInteger`] written as its exact digits, on any runtime.
 * With `JSON.rawJSON` it is `JSON.stringify`; without it, a writer that does what `JSON.stringify`
 * does for everything else. Every request body and every comparison of form values goes through it,
 * so `…992` and `…993` never write or compare alike.
 */
export function exactJson(value: unknown): string {
  return (rawJson() ? JSON.stringify(value) : writeJson(value, '')) as string
}

function writeJson(given: unknown, key: string): string | undefined {
  let value = given
  if (value instanceof ExactInteger) return value.digits
  if (((typeof value === 'object' && value !== null) || typeof value === 'bigint') && typeof (value as { toJSON?: unknown }).toJSON === 'function') {
    value = (value as { toJSON: (key: string) => unknown }).toJSON(key)
    if (value instanceof ExactInteger) return value.digits
  }
  if (value instanceof Number || value instanceof String || value instanceof Boolean) value = value.valueOf()
  switch (typeof value) {
    case 'string':
      return JSON.stringify(value)
    case 'number':
      return Number.isFinite(value) ? JSON.stringify(value) : 'null'
    case 'boolean':
      return value ? 'true' : 'false'
    case 'bigint':
      throw new TypeError('Do not know how to serialize a BigInt')
    case 'undefined':
    case 'function':
    case 'symbol':
      return undefined
  }
  if (value === null) return 'null'
  // `Array.from` visits holes too: a sparse array writes `null` there, as `JSON.stringify` does.
  if (Array.isArray(value)) return `[${Array.from(value, (item, index) => writeJson(item, String(index)) ?? 'null').join(',')}]`
  const parts: string[] = []
  for (const name of Object.keys(value as object)) {
    const text = writeJson((value as Record<string, unknown>)[name], name)
    if (text !== undefined) parts.push(`${JSON.stringify(name)}:${text}`)
  }
  return `{${parts.join(',')}}`
}

/** `text` as a number, or an [`ExactInteger`] when it is an integer `Number` can't hold exactly. */
export function integerOrNumber(text: string): number | ExactInteger {
  const number = Number(text)
  return /^-?\d+$/.test(text) && !Number.isSafeInteger(number) ? new ExactInteger(text.replace(/^(-?)0+(?=\d)/, '$1')) : number
}

/** `JSON.parse` that keeps integers beyond 2^53 exact. */
export function parseExact(text: string): any {
  let retry = false
  const revive: Reviver = (_key, value, context) => {
    if (typeof value === 'number' && Math.abs(value) > Number.MAX_SAFE_INTEGER) {
      if (context?.source) return integerOrNumber(context.source)
      retry = true
    }
    return value
  }
  const value = JSON.parse(text, revive)
  return retry ? readJson(text) : value
}

// The first parse has validated the text. Leave keys alone and prefix every
// string value with a space so no user string can impersonate a number.
// Quoting the numeric tokens lets even an old reviver see their exact digits.
export function readJson(text: string): unknown {
  const tagged = text.replace(/(?:"(?:[^"\\]|\\.)*"|-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?)(?:\s*:)?/g, (token) =>
    token.endsWith(':') ? token : token.startsWith('"') ? '" ' + token.slice(1) : '"' + token + '"',
  )
  return JSON.parse(tagged, (_key, value) => typeof value !== 'string' ? value : value.startsWith(' ') ? value.slice(1) : integerOrNumber(value))
}
