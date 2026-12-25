import type { JsonSchema, Num } from '../api/types'
import { digitsOf, formatValue, minorDigits, shiftDecimal, sumExact } from '../components/charts/format'

// Amounts a field stores in its currency's smallest unit (`.currency_minor_units(..)`), which people
// read and type in the major one: 19950 is 199.50. The point moves in the digits, never in a float,
// so an amount of any size stays exact.

/** The currency of a field that counts its smallest unit, else `null`. */
export function minorCurrency(field: JsonSchema | undefined): string | null {
  const display = field?.['x-admin']?.display
  return display?.type === 'currency' && display.minor_units ? display.code : null
}

/** A stored integer's text may carry a plus sign (`?filter[total][gte]=+5000`), as the server reads it. */
export const PLUS = /^\+(?=\d)/

/** `digits` of the smallest unit as a plain amount with all its fraction digits (`19950` → `199.50`). */
export function majorText(digits: string, code: string): string {
  const places = minorDigits(code)
  const [whole, fraction = ''] = shiftDecimal(digits, places).split('.')
  return places ? `${whole}.${fraction.padEnd(places, '0')}` : whole
}

/**
 * The smallest units in a typed amount, or `null` when it can't be read without guessing: a comma
 * (a decimal point to some, a thousands separator to others), any other separator, or more fraction
 * digits than the currency has.
 */
export function minorUnits(text: string, code: string): string | null {
  const places = minorDigits(code)
  const found = /^(-?)(\d*)(?:\.(\d*))?$/.exec(text.trim())
  if (!found) return null
  const [, sign, whole, fraction] = found
  if (!whole && !fraction) return null
  if (fraction !== undefined && (places === 0 || fraction.length > places)) return null
  const units = BigInt(whole + (fraction ?? '').padEnd(places, '0'))
  return units === 0n ? '0' : `${sign}${units}`
}

/** A valid amount to show beside a refused one (`1234.50`, `1234`). */
export const exampleAmount = (code: string) => majorText(`1234${'50'.padEnd(minorDigits(code), '0').slice(0, minorDigits(code))}`, code)

/** `value` smallest units as money (`€199.50`), or its own text when it isn't a number. */
export function moneyText(given: Num, code: string): string {
  const value = typeof given === 'string' ? given.replace(PLUS, '') : given
  if (digitsOf(value) === null && typeof value !== 'number') return String(value)
  try {
    return formatValue(value, { type: 'currency', code, minor_units: true })
  } catch {
    return `${digitsOf(value) ?? value} ${code}`
  }
}

/** Whether decimal text `a` is more than `b`, exactly. */
export function exceeds(a: string, b: string): boolean {
  const difference = sumExact([a, b.startsWith('-') ? b.slice(1) : `-${b}`])
  return difference !== null && difference !== '0' && !difference.startsWith('-')
}
