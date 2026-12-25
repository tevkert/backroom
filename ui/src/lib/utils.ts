import { type ClassValue, clsx } from 'clsx'
import { twMerge } from 'tailwind-merge'
import { activeLocale, appText, formatters, t } from '../i18n'
import { spaPath } from '../api/paths'
import { ExactInteger, exactJson } from '../api/exact'

export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs))
}

export function display(value: unknown): string {
  if (value === null || value === undefined) return '—'
  // Its digits: `JSON.stringify` would round it on a runtime without `JSON.rawJSON`.
  if (value instanceof ExactInteger) return value.digits
  if (typeof value === 'object') return exactJson(value)
  return String(value)
}

/** An enum value's label from the schema's titled `oneOf`, else the humanized value. */
export function optionLabel(schema: { oneOf?: { const?: unknown; title?: string }[] } | undefined, value: unknown): string {
  // Compared as JSON, so an integer beyond 2^53 (an `ExactInteger`) finds its own choice. A filter's
  // value comes from the URL as text: `"2"` names the integer choice `2`.
  const key = exactJson(value)
  const branch =
    schema?.oneOf?.find((candidate) => candidate.const !== undefined && exactJson(candidate.const) === key) ??
    (typeof value === 'string' ? schema?.oneOf?.find((candidate) => (typeof candidate.const === 'number' || candidate.const instanceof ExactInteger) && String(candidate.const) === value) : undefined)
  return appText(branch?.title ?? humanize(String(value)))
}

/** The values of an enum schema with their labels and descriptions (the `null` branch skipped). */
export function optionsOf(schema: { enum?: unknown[]; oneOf?: { const?: unknown; title?: string; description?: string; type?: string }[] } | undefined): { value: unknown; label: string; description?: string }[] {
  const values = schema?.enum ?? schema?.oneOf?.filter((branch) => branch.type !== 'null').map((branch) => branch.const) ?? []
  return values
    .filter((value) => value !== null)
    .map((value) => {
      const key = exactJson(value)
      const branch = schema?.oneOf?.find((candidate) => candidate.const !== undefined && exactJson(candidate.const) === key)
      return { value, label: appText(branch?.title ?? humanize(String(value))), description: branch?.description && appText(branch.description) }
    })
}

/** Whether `value` is a color as a color field stores it: `#` and six hex digits. */
export function isHexColor(value: unknown): value is string {
  return typeof value === 'string' && /^#[0-9a-fA-F]{6}$/.test(value)
}

/** `1234` → `1,234`; past the cap, `10,000+`. */
export function formatCount(total: number, exact = true): string {
  return `${formatters().count.format(total)}${exact ? '' : '+'}`
}

/** A compact count for a badge: `1,234`, or `10k+` past an inexact cap. */
export function compactCount(total: number, exact = true): string {
  if (exact) return formatters().count.format(total)
  return total >= 1000 ? t('list.thousands_more', { count: Math.floor(total / 1000) }) : `${formatters().count.format(total)}+`
}

/** A resource's home link: its list with the viewer's default view and filters (`home`). */
export function homePath(resource: { slug: string; home?: string }): string {
  return spaPath.list(resource.slug, resource.home ?? '')
}

/** `published_at` → `Published at`. */
export function humanize(name: string): string {
  const spaced = name.replace(/[_-]+/g, ' ').replace(/([a-z])([A-Z])/g, '$1 $2').trim()
  return spaced.charAt(0).toUpperCase() + spaced.slice(1)
}

/** A label made from a name (`published_at` → `Published at`), as app text: a catalog may translate it. */
export const humanLabel = (name: string): string => appText(humanize(name))

/** Whether `text` is over `max` characters as the server counts: whole characters, without the space around them. */
export const tooLong = (text: string, max: number): boolean => [...text.trim()].length > max

/** An action's label when the manifest doesn't list it: the built-ins' own labels, else the name humanized. */
export function actionLabel(name: string): string {
  if (name === '@restore') return t('action.restore')
  if (name === '@delete') return t('list.delete')
  if (name === '@force_delete') return t('action.force_delete')
  if (name === '@import_check') return t('action.import')
  if (name === '@import') return t('action.import_commit')
  // `@attach.<rel>` / `@detach.<rel>`.
  const relation = /^@(at|de)tach\.(.+)/.exec(name)
  if (relation) return t(relation[1] === 'at' ? 'action.attach_to' : 'action.detach_from', { relation: { app: humanize(relation[2]) } })
  return appText(humanize(name))
}

export type Tone = 'neutral' | 'positive' | 'warning' | 'critical' | 'info'

const toneWords: Record<Exclude<Tone, 'neutral'>, string[]> = {
  positive: ['ok', 'active', 'published', 'executed', 'completed', 'approved', 'succeeded', 'done', 'success', 'enabled', 'paid', 'live'],
  warning: ['in_review', 'review', 'warning', 'stale', 'draft_review'],
  critical: ['failed', 'timed_out', 'error', 'denied', 'rejected', 'critical', 'destructive', 'revoked', 'disabled', 'blocked'],
  info: ['pending', 'queued', 'pending_approval', 'waiting', 'running', 'executing', 'scheduled', 'info', 'read_only'],
}

/** A badge tone for a status-like value: known words get a tone, anything else is neutral. */
export function toneFor(value: unknown): Tone {
  const word = String(value).toLowerCase()
  for (const [tone, words] of Object.entries(toneWords) as [Exclude<Tone, 'neutral'>, string[]][]) {
    if (words.includes(word)) return tone
  }
  return 'neutral'
}

const units: [Intl.RelativeTimeFormatUnit, number][] = [
  ['year', 31_536_000],
  ['month', 2_592_000],
  ['week', 604_800],
  ['day', 86_400],
  ['hour', 3_600],
  ['minute', 60],
  ['second', 1],
]

/** `3 minutes ago`, `in 2 hours`; `short`: `3 min. ago`, `in 2 hr.` (for a line with little room). */
export function relativeTime(value: string | number | Date, style: 'long' | 'short' = 'long'): string {
  const date = new Date(value)
  if (Number.isNaN(date.getTime())) return String(value)
  const seconds = Math.round((date.getTime() - Date.now()) / 1000)
  if (Math.abs(seconds) < 45) return t('time.just_now')
  const format = style === 'short' ? formatters().relativeShort : formatters().relative
  for (const [unit, size] of units) {
    if (Math.abs(seconds) >= size) return format.format(Math.round(seconds / size), unit)
  }
  return t('time.just_now')
}

/** A length of time in words (`1 hour`, `30 seconds`, `2 days`): the largest unit that divides it, else (or when `exact` is off) the nearest whole one. */
export function durationText(seconds: number, exact = true): string {
  const sizes: [string, number][] = [['day', 86_400], ['hour', 3_600], ['minute', 60], ['second', 1]]
  const whole = sizes.find(([, size]) => seconds >= size && seconds % size === 0)
  const [unit, size] = exact && whole ? whole : seconds < 60 ? sizes[3] : (sizes.find(([, candidate]) => seconds >= candidate && candidate > 1) ?? sizes[2])
  return new Intl.NumberFormat(activeLocale(), { style: 'unit', unit, unitDisplay: 'long' }).format(Math.round(seconds / size))
}

/** `Editor or Admin`: alternatives as the active language lists them. */
export const orList = (items: string[]) => new Intl.ListFormat(activeLocale(), { type: 'disjunction' }).format(items)

/** A role as people read it (`Support lead`), through the catalog. */
export const roleLabel = (role: string) => appText(humanize(role))

export function formatDateTime(value: string | number | Date): string {
  const date = new Date(value)
  if (Number.isNaN(date.getTime())) return String(value)
  return date.toLocaleString(activeLocale(), { dateStyle: 'medium', timeStyle: 'short' })
}

const civilTimePattern = /^(\d{2}):(\d{2})(?::(\d{2})(\.\d+)?)?$/
const civilDateTimePattern = /^(\d{4})-(\d{2})-(\d{2})[T ](\d{2}:\d{2}(?::\d{2}(?:\.\d+)?)?)$/

/**
 * A wall-clock reading (no zone) as the viewer's locale writes it, never shifted: the parts are
 * formatted in UTC, where they mean exactly what they say. A fraction of a second is kept as
 * written. `null` when the text isn't one, including an impossible date such as February 31.
 */
function formatCivil(year: number, month: number, day: number, time: string, withDate: boolean): string | null {
  const match = civilTimePattern.exec(time)
  if (!match) return null
  const [hours, minutes, seconds] = [Number(match[1]), Number(match[2]), Number(match[3] ?? 0)]
  if (hours > 23 || minutes > 59 || seconds > 59) return null
  const fraction = match[4] ?? ''
  const instant = new Date(Date.UTC(2000, 0, 1, hours, minutes, seconds))
  instant.setUTCFullYear(year, month - 1, day)
  if (instant.getUTCFullYear() !== year || instant.getUTCMonth() !== month - 1 || instant.getUTCDate() !== day) return null
  if (!fraction) {
    const timeStyle = seconds ? 'medium' : 'short'
    return instant.toLocaleString(activeLocale(), withDate ? { timeZone: 'UTC', dateStyle: 'medium', timeStyle } : { timeZone: 'UTC', timeStyle })
  }
  // `Intl` has no style with a free-length fraction: format the seconds, then put the fraction
  // right after them.
  const parts = new Intl.DateTimeFormat(activeLocale(), {
    timeZone: 'UTC',
    ...(withDate ? { year: 'numeric', month: 'short', day: 'numeric' } : {}),
    hour: 'numeric',
    minute: '2-digit',
    second: '2-digit',
  }).formatToParts(instant)
  return parts.map((part) => (part.type === 'second' ? `${part.value}${fraction}` : part.value)).join('')
}

/** A `DateTime` (`2026-12-06T09:30:00`, no zone) as `Dec 6, 2026, 9:30 AM`, without shifting it. */
export function formatCivilDateTime(text: string): string {
  const match = civilDateTimePattern.exec(text)
  return (match && formatCivil(Number(match[1]), Number(match[2]), Number(match[3]), match[4], true)) ?? text
}

/** A `Time` (`09:30:00`) as `9:30 AM`. */
export function formatCivilTime(text: string): string {
  return formatCivil(2000, 1, 1, text, false) ?? text
}

/** Up to two initials for an actor such as `agent:moderator-agent` or `user:1`. */
export function initials(id: string): string {
  const name = id.includes(':') ? id.slice(id.indexOf(':') + 1) : id
  const parts = name.split(/[-_.\s@]+/).filter(Boolean)
  const letters = parts.length > 1 ? parts[0][0] + parts[1][0] : name.slice(0, 2)
  return letters.toUpperCase()
}

/** An amount in `code`'s major unit, with the viewer's locale (`moneyText` reads the smallest unit). */
export function formatCurrency(value: unknown, code: string): string {
  const amount = typeof value === 'number' ? value : Number(String(value))
  if (!Number.isFinite(amount)) return display(value)
  try {
    return new Intl.NumberFormat(activeLocale(), { style: 'currency', currency: code }).format(amount)
  } catch {
    return `${display(value)} ${code}`
  }
}

/** Whether `text` is an `http`/`https` URL a link may point at. */
export function safeUrl(text: string): boolean {
  try {
    const url = new URL(text)
    return url.protocol === 'http:' || url.protocol === 'https:'
  } catch {
    return false
  }
}

/**
 * Whether the SPA may load `url` as an image: `https://` with a host, or a same-origin
 * absolute path (never `//` or `/\\`), exactly as the server's `link::safe_url(.., Allowed::Https)`.
 */
export function safeImageUrl(url: string): boolean {
  if (!url || /[\s\p{Cc}]/u.test(url)) return false
  if (url.startsWith('/')) return !url.startsWith('//') && !url.startsWith('/\\')
  if (!url.startsWith('https://')) return false
  const host = url.slice('https://'.length).split(/[/?#]/)[0]
  return host !== '' && !host.includes('\\') && !host.includes('@')
}

/**
 * Civil days `start`–`end` (both inclusive, `YYYY-MM-DD`) as a short range ("Nov 1 – 30"),
 * with the year when they aren't both in the current one. Never shifted by the viewer's zone.
 */
export function formatDays(start: string, end: string): string {
  const day = (text: string) => new Date(`${text}T00:00:00Z`)
  const from = day(start)
  const to = day(end)
  if (Number.isNaN(from.getTime()) || Number.isNaN(to.getTime())) return `${start} – ${end}`
  const year = new Date().getUTCFullYear()
  const format = new Intl.DateTimeFormat(activeLocale(), {
    month: 'short',
    day: 'numeric',
    year: from.getUTCFullYear() === year && to.getUTCFullYear() === year ? undefined : 'numeric',
    timeZone: 'UTC',
  })
  return format.formatRange(from, to)
}

type TokenActor = { can_manage_tokens: boolean; personal_tokens?: unknown; oauth?: boolean; has_oauth_tokens?: boolean }

/** Who mints tokens (the New token button): token admins and people with personal tokens. */
export const mintsTokens = (actor: TokenActor): boolean => actor.can_manage_tokens || Boolean(actor.personal_tokens)

/** The home dashboard's title: the panel's own (translated with the rest of the manifest), else the locale's "Dashboard". */
export const dashboardTitle = (manifest: { dashboard?: { title?: string } | null }): string => manifest.dashboard?.title || t('shell.dashboard')

/** Who has a Tokens page: those who mint, and people who connect apps, hold a connection or have the panel's assistant. */
export const hasTokensPage = ({ actor, assistant }: { actor: TokenActor; assistant?: unknown }): boolean => mintsTokens(actor) || Boolean(actor.oauth) || Boolean(actor.has_oauth_tokens) || Boolean(assistant)

/** Whether this is an Apple device, whose shortcuts use ⌘ rather than Ctrl. */
export function isApplePlatform(): boolean {
  if (typeof navigator === 'undefined') return false
  const hinted = (navigator as Navigator & { userAgentData?: { platform?: string } }).userAgentData?.platform
  return /mac|iphone|ipad|ipod/i.test(hinted || navigator.platform || '') || (!hinted && !navigator.platform && /Macintosh|iPhone|iPad/.test(navigator.userAgent))
}

/** A Ctrl or ⌘ shortcut as this platform writes it: `⌘K` on Apple devices, `Ctrl K` elsewhere. */
export function shortcutLabel(key: string): string {
  return isApplePlatform() ? `⌘${key}` : `Ctrl ${key}`
}
