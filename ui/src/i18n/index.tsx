// The SPA's text. backroom's own English lives in `crates/backroom/lang/panel/en.json` (the
// crate embeds the same file); a registered language's catalog arrives from the server before the
// first render (`main.tsx`), and switching languages reloads the page, so the catalog is fixed for
// a page load and needs no React state.
import { Fragment, type ReactNode } from 'react'
import en from '../../../crates/backroom/lang/panel/en.json'

export type Category = 'zero' | 'one' | 'two' | 'few' | 'many' | 'other'
/** A plural object: forms by `Intl.PluralRules` category or for one number (`=0`), `other` always present. */
export type Forms = Partial<Record<Category | `=${number}`, string>> & { other: string }
type Entry = string | Forms
/** An `app` entry: the translation, or a resource label with its count forms. */
type AppEntry = string | { label?: string; count?: Forms }

/** A catalog file. */
export interface Catalog {
  locale: string
  name: string
  lowercase_labels?: boolean
  strings?: Record<string, Entry>
  app?: Record<string, AppEntry>
}

/** An app text inside a sentence: translated through `app`, and lowercased (`lower`) when the
 * template's catalog allows it. With `plural`, the two labels are picked by the `count` param. */
export interface AppParam {
  app: string
  plural?: string
  lower?: boolean
}

export type Param = string | number | null | undefined | AppParam
export type Params = Record<string, Param>

const ENGLISH = en as Catalog
let active: Catalog | null = null

/** `map[key]` when it is `map`'s own member: a catalog or params object never reaches `Object.prototype` (`{__proto__}`, `constructor`). */
function own<V>(map: Record<string, V> | undefined | null, key: string): V | undefined {
  return map && Object.hasOwn(map, key) ? map[key] : undefined
}

/** Sets the active catalog (`main.tsx`, once, before the first render); `null` is English. */
export function setCatalog(catalog: Catalog | null) {
  active = catalog && catalog.locale !== 'en' ? catalog : null
}

/** The active locale. */
export const activeLocale = (): string => active?.locale ?? 'en'

const pluralRules = new Map<string, Intl.PluralRules>()
/** `count`'s category under `locale`'s rules. */
function category(locale: string, count: number): Category {
  let rules = pluralRules.get(locale)
  if (!rules) {
    rules = new Intl.PluralRules(locale)
    pluralRules.set(locale, rules)
  }
  return rules.select(count) as Category
}

/** The form of `entry` for `count`: that very number's (`=0`), else its category's, else `other` (as without a count). */
function form(entry: Entry, locale: string, count: unknown): string {
  if (typeof entry === 'string') return entry
  const chosen = typeof count === 'number' ? (own(entry, `=${count}`) ?? own(entry, category(locale, count))) : undefined
  return typeof chosen === 'string' ? chosen : typeof entry.other === 'string' ? entry.other : ''
}

const numberFormats = new Map<string, Intl.NumberFormat>()
function formatNumber(locale: string, value: number): string {
  let format = numberFormats.get(locale)
  if (!format) {
    // Every digit the value has: a rule's limit (`0.0001`) isn't rounded away.
    format = new Intl.NumberFormat(locale, { maximumSignificantDigits: 21 })
    numberFormats.set(locale, format)
  }
  return format.format(value)
}

const isAppParam = (value: unknown): value is AppParam => typeof value === 'object' && value !== null && typeof (value as AppParam).app === 'string'

/** One param's text inside a template of `catalog` (`undefined`: the placeholder stays literal). */
function paramText(value: unknown, catalog: Catalog, count: unknown): string | undefined {
  if (value === undefined || value === null) return undefined
  if (typeof value === 'number') return formatNumber(catalog.locale, value)
  if (typeof value === 'string') return value
  if (isAppParam(value)) {
    const text = value.plural !== undefined && typeof count === 'number' ? appText({ label: value.app, plural: value.plural }, { count }) : appText(value.app)
    return value.lower && catalog.lowercase_labels !== false ? text.toLocaleLowerCase(catalog.locale) : text
  }
  return String(value)
}

/** A usable template: a string, or a plural object with its `other` form. */
const isEntry = (value: unknown): value is Entry => typeof value === 'string' || (typeof value === 'object' && value !== null && typeof (value as Forms).other === 'string')

/** `text`'s pieces: literal runs and `{name}` placeholders; `{{` and `}}` are literal braces. */
function pieces(text: string): Array<{ literal: string } | { name: string }> {
  const out: Array<{ literal: string } | { name: string }> = []
  let literal = ''
  for (let index = 0; index < text.length; index++) {
    const char = text[index]
    if ((char === '{' || char === '}') && text[index + 1] === char) {
      literal += char
      index++
      continue
    }
    if (char === '{') {
      const end = text.indexOf('}', index)
      const name = end > index ? text.slice(index + 1, end) : ''
      if (/^[A-Za-z0-9_]+$/.test(name)) {
        if (literal) out.push({ literal })
        literal = ''
        out.push({ name })
        index = end
        continue
      }
    }
    literal += char
  }
  if (literal) out.push({ literal })
  return out
}

/** The template for `key`: the active catalog's, else English's (its own catalog decides plurals and lowercasing). */
function template(key: string): { entry: Entry; catalog: Catalog } | null {
  const translated = own(active?.strings, key)
  if (isEntry(translated)) return { entry: translated, catalog: active! }
  const english = own(ENGLISH.strings, key)
  return isEntry(english) ? { entry: english, catalog: ENGLISH } : null
}

/** `entry` filled with `params` under `catalog`, as text. */
function fill(entry: Entry, catalog: Catalog, params: Record<string, unknown> = {}): string {
  return pieces(form(entry, catalog.locale, own(params, 'count')))
    .map((piece) => ('literal' in piece ? piece.literal : (paramText(own(params, piece.name), catalog, own(params, 'count')) ?? `{${piece.name}}`)))
    .join('')
}

/** backroom's text for `key` in the active language (English when the catalog lacks it). */
export function t(key: string, params?: Params): string {
  const found = template(key)
  if (!found) {
    if (__BACKROOM_TEST__) console.error(`i18n: no English for \`${key}\``)
    return key
  }
  return fill(found.entry, found.catalog, params)
}

/** `t` for markup: a value may be an element (a link, a strong name), placed where its placeholder is. */
export function T({ k, values = {} }: { k: string; values?: Record<string, Param | ReactNode> }) {
  const found = template(k)
  if (!found) return <>{k}</>
  const { entry, catalog } = found
  return (
    <>
      {pieces(form(entry, catalog.locale, own(values, 'count'))).map((piece, index) => {
        if ('literal' in piece) return <Fragment key={index}>{piece.literal}</Fragment>
        const value = own(values, piece.name)
        const node = typeof value === 'object' && value !== null && !isAppParam(value) ? (value as ReactNode) : (paramText(value, catalog, own(values, 'count')) ?? `{${piece.name}}`)
        return <Fragment key={index}>{node}</Fragment>
      })}
    </>
  )
}

/** The `app` entry's text (its `label` for a resource label), when the active catalog has one. */
function appEntry(english: string): string | undefined {
  const entry = own(active?.app, english)
  if (typeof entry === 'string') return entry
  return entry && typeof entry === 'object' && typeof entry.label === 'string' ? entry.label : undefined
}

/**
 * The app's own text in the active language: `app[english]`, else the English. With both
 * labels and a count, the label for that count: the count forms of the plural's entry, then the
 * singular's; else the translated label (singular for 1), then the other; else the English.
 */
export function appText(english: string): string
export function appText(labels: { label: string; plural: string }, opts: { count: number }): string
export function appText(english: string | { label: string; plural: string }, opts?: { count: number }): string {
  if (typeof english === 'string') return appEntry(english) ?? english
  const { label, plural } = english
  const count = opts?.count ?? 0
  const one = count === 1
  if (active) {
    for (const key of [plural, label]) {
      const entry = own(active.app, key)
      if (entry && typeof entry === 'object' && entry.count && typeof entry.count === 'object') return form(entry.count, active.locale, count)
    }
    const translated = one ? (appEntry(label) ?? appEntry(plural)) : (appEntry(plural) ?? appEntry(label))
    if (translated !== undefined) return translated
  }
  return one ? label : plural
}

/** A server message's key and params, as the envelope sends them. */
export interface MessageKey {
  key: string
  params?: Record<string, unknown>
}

/**
 * A server message in the active language: the catalog's `strings[key]` when it is keyed
 * and translated, else the English the server sent. An unkeyed message is app text: `app[message]`,
 * else as sent. Never `en.json` (the server's English comes from the server), never a raw key.
 */
export function serverText(message: string, key?: string | null, params?: Record<string, unknown> | null): string {
  if (!key) return appEntry(message) ?? message
  const translated = own(active?.strings, key)
  return isEntry(translated) && active ? fill(translated, active, params ?? {}) : message
}

/** A kernel sentence stored as clauses (run notices): the translated clauses joined as the
 * English joins them, when the catalog has every one; else the English. */
export function serverClauses(message: string, clauses?: MessageKey[] | null): string {
  if (!active || !clauses?.length) return serverText(message)
  if (!clauses.every((clause) => isEntry(own(active!.strings, clause.key)))) return message
  return clauses.map((clause) => serverText('', clause.key, clause.params)).join('')
}

/** The registered languages (the bootstrap's `locales`), set with the catalog. */
let registered: Array<{ locale: string; name: string }> = []
export function setLocales(locales: Array<{ locale: string; name: string }> | undefined) {
  registered = locales ?? []
}

/** The active language: its tag and name, the registered list, and whether labels may be lowercased. */
export function useLocale() {
  return {
    locale: activeLocale(),
    name: active?.name ?? ENGLISH.name,
    locales: registered,
    lowercaseLabels: (active ?? ENGLISH).lowercase_labels !== false,
  }
}

let shared: { locale: string; value: ReturnType<typeof build> } | null = null
function build(locale: string) {
  return {
    locale,
    count: new Intl.NumberFormat(locale),
    compact: new Intl.NumberFormat(locale, { notation: 'compact', maximumFractionDigits: 1 }),
    relative: new Intl.RelativeTimeFormat(locale, { numeric: 'auto' }),
    relativeShort: new Intl.RelativeTimeFormat(locale, { numeric: 'auto', style: 'short' }),
  }
}
/** The shared `Intl` objects for the active locale. */
export function formatters() {
  const locale = activeLocale()
  if (shared?.locale !== locale) shared = { locale, value: build(locale) }
  return shared.value
}

/**
 * The catalog at `url`, or `null` (English) when it is slow or fails: the wait is bounded
 * at `timeout` ms, one warning is logged, and a late catalog is ignored for the page load.
 */
/** Whether every `Intl` formatter the SPA builds takes `locale`. */
function usable(locale: unknown): boolean {
  if (typeof locale !== 'string') return false
  try {
    new Intl.NumberFormat(locale)
    new Intl.PluralRules(locale)
    new Intl.DateTimeFormat(locale)
    new Intl.RelativeTimeFormat(locale)
    new Intl.ListFormat(locale)
    return true
  } catch {
    return false
  }
}

export async function loadCatalog(url: string | null | undefined, timeout = 1500): Promise<Catalog | null> {
  if (!url) return null
  let timer: ReturnType<typeof setTimeout> | undefined
  const late = new Promise<null>((resolve) => {
    timer = setTimeout(() => resolve(null), timeout)
  })
  const fetched = fetch(url, { credentials: 'same-origin' })
    .then((response) => (response.ok ? (response.json() as Promise<Catalog>) : null))
    .catch(() => null)
  const raced = await Promise.race([fetched, late])
  clearTimeout(timer)
  // A catalog whose locale `Intl` can't use would throw on the first number: English instead.
  const catalog = raced && usable(raced.locale) ? raced : null
  if (!catalog) console.warn('backroom: the language catalog did not load in time; showing English.')
  return catalog
}
