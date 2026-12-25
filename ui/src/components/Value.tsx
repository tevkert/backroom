import { Check, Copy, ExternalLink, FileText, ImageOff, Lock, Minus, X } from 'lucide-react'
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { bootstrap, ExactInteger, withIdentity } from '../api/client'
import type { FileValue, JsonSchema, Num, ResourceSchema, WireLink } from '../api/types'
import { ShapeValue, shapeOf } from '../forms/Shapes'
import { type Reorder, REORDER_ITEM } from '../forms/Reorder'
import { renderMarkdown } from '../lib/markdown'
import { display, formatCivilDateTime, formatCivilTime, formatCurrency, formatDateTime, humanLabel, isHexColor, optionLabel, relativeTime, safeImageUrl, safeUrl, toneFor, type Tone } from '../lib/utils'
import { formatValue, toNumber } from './charts/format'
import { moneyText } from '../lib/money'
import { civilDate, isDay } from '../lib/listState'
import { Link } from '../router'
import { PeekButton } from './RecordPeek'
import { Badge, type MenuItem } from './ui'
import { activeLocale, t, T } from '../i18n'

function primaryType(schema: JsonSchema): string | undefined {
  return Array.isArray(schema.type) ? schema.type.find((type) => type !== 'null') : schema.type
}

const tones: Tone[] = ['neutral', 'positive', 'warning', 'critical', 'info']

function declaredTone(schema: JsonSchema, value: unknown): Tone | undefined {
  const hint = schema['x-admin']?.display
  if (hint?.type !== 'badge') return undefined
  const tone = hint.tones.find(([candidate]) => candidate === value)?.[1]
  return tone && tones.includes(tone as Tone) ? (tone as Tone) : undefined
}

/** The tone a choice's badge (or its dot) takes: the field's declared one, else the word's own. */
export function badgeTone(schema: JsonSchema, value: unknown): Tone {
  return declaredTone(schema, value) ?? toneFor(value)
}

/** A record value as a chart number: exact digits (an `ExactInteger`, a decimal string) stay exact. */
function numOf(value: unknown): Num | null {
  if (value instanceof ExactInteger) return value
  if (typeof value === 'number' || typeof value === 'string') return value
  return null
}

/** `text` cut to `max` characters with "…" (`null`: as is). */
function cut(text: string, max: number | undefined): string {
  if (!max) return text
  const chars = [...text]
  return chars.length > max ? `${chars.slice(0, max).join('')}…` : text
}

/** A civil day relative to today ("yesterday", "in 3 days"), in the viewer's language. */
function relativeDay(value: string): string {
  const [year, month, day] = value.split('-').map(Number)
  const now = new Date()
  const today = Date.UTC(now.getFullYear(), now.getMonth(), now.getDate())
  const days = Math.round((Date.UTC(year, month - 1, day) - today) / 86_400_000)
  return new Intl.RelativeTimeFormat(activeLocale(), { numeric: 'auto' }).format(days, 'day')
}

/** Copies the plain value; a field's `.copyable()`. */
function CopyValue({ text, label }: { text: string; label: string }) {
  const [copied, setCopied] = useState(false)
  useEffect(() => {
    if (!copied) return
    const timer = setTimeout(() => setCopied(false), 1500)
    return () => clearTimeout(timer)
  }, [copied])
  const copy = (event: { stopPropagation(): void }) => {
    event.stopPropagation()
    void navigator.clipboard?.writeText(text).then(() => setCopied(true), () => undefined)
  }
  const name = copied ? t('key_value.copied') : t('key_value.copy', { label })
  return (
    <button type="button" data-copy onClick={copy} aria-label={name} title={name} className="inline-flex size-5 shrink-0 items-center justify-center rounded text-muted-foreground hover:bg-muted hover:text-foreground">
      {copied ? <Check className="size-3 text-positive" /> : <Copy className="size-3" />}
    </button>
  )
}

/** The plain text a copy button copies: exact digits, the stored string, JSON for structures. */
function plainOf(value: unknown): string {
  if (value instanceof ExactInteger) return value.digits
  return typeof value === 'object' && value !== null ? JSON.stringify(value) : display(value)
}

/**
 * Whether a value lines up as a number (right-aligned, tabular). A number with named choices
 * (`0` is "Low") shows its name, so it reads, and lines up, as words.
 */
export function numeric(schema?: JsonSchema): boolean {
  const kind = schema?.['x-admin']?.kind
  return (kind === 'integer' || kind === 'float' || kind === 'decimal') && !namesChoices(schema)
}

/** Whether a field names its values (`oneOf` branches with a title). */
export function namesChoices(schema?: JsonSchema): boolean {
  return Boolean(schema?.oneOf?.some((branch) => branch.const !== undefined && branch.const !== null && branch.title))
}

/** `schema` for a `value` that stands alone, as an answer somebody gave: an unnamed boolean reads "Yes" or "No", where a dash would read as no answer. */
export const inWords = (value: unknown, schema?: JsonSchema): JsonSchema | undefined =>
  typeof value === 'boolean' && !namesChoices(schema) ? { ...schema, oneOf: [{ const: true, title: t('record.yes') }, { const: false, title: t('record.no') }] } : schema

const stop = (event: { stopPropagation(): void }) => event.stopPropagation()

/** A title field's link, beside the title (which links to the record itself): an icon. */
export function LinkIcon({ link }: { link?: WireLink }) {
  if (!link || (link.external && !safeUrl(link.href))) return null
  const icon = <ExternalLink className="size-3.5" />
  const style = 'ml-1.5 inline-flex align-middle text-muted-foreground hover:text-brand'
  if (link.spa) return <Link to={link.spa} className={style} aria-label={t('record.open_link')} onClick={stop}>{icon}</Link>
  return <a href={link.href} target={link.external ? '_blank' : undefined} rel={link.external ? 'noopener noreferrer' : undefined} className={style} aria-label={t('record.open_link')} onClick={stop}>{icon}</a>
}

// ── File values ──────────────────────────────────────────────────────────────────────────────

/**
 * Where a file value is served from: a record (`/resources/{slug}/records/{id}`, with `trashed` for a
 * trashed one) or a page section (`/pages/{page}/sections/{section}`), which has no record id.
 */
export interface FileSource {
  base: string
  trashed?: boolean
}

/** The URL of `field`'s file in `source`: `?v=` changes with the file; `download` asks for an attachment. */
export function fileUrl(source: FileSource, field: string, version: string | null, download = false): string {
  const params = new URLSearchParams()
  if (version) params.set('v', version)
  if (download) params.set('download', '1')
  if (source.trashed) params.set('trashed', 'with')
  // A URL the browser loads itself carries the identity it was built for.
  return withIdentity(`${bootstrap.apiBase}${source.base}/files/${encodeURIComponent(field)}?${params}`)
}

/** A size in bytes, for people. */
export function formatBytes(size: number | null | undefined): string {
  if (size === null || size === undefined) return ''
  const tenths = (value: number) => new Intl.NumberFormat(activeLocale(), { minimumFractionDigits: 1, maximumFractionDigits: 1 }).format(value)
  if (size < 1024) return t('file.size_bytes', { size })
  return size < 1024 * 1024 ? t('file.size_kb', { size: tenths(size / 1024) }) : t('file.size_mb', { size: tenths(size / 1024 / 1024) })
}

/** An image in a fixed `size` box; a failed load shows the file icon in the same box. */
export function FileThumb({ src, alt, size, contain }: { src: string | null; alt: string; size: number; contain?: boolean }) {
  const [failed, setFailed] = useState<string | null>(null)
  const box = { width: size, height: size }
  if (!src || failed === src) {
    return <span data-file-thumb style={box} className="inline-flex shrink-0 items-center justify-center rounded bg-muted text-muted-foreground"><FileText className="size-4" /></span>
  }
  return <img data-file-thumb src={src} width={size} height={size} style={box} loading="lazy" decoding="async" alt={alt} onError={() => setFailed(src)} className={`shrink-0 rounded bg-muted ${contain ? 'object-contain' : 'object-cover'}`} />
}

/**
 * A file field's value in its three shapes: the read object (a thumbnail or the icon
 * and name; on Details a 160 px box with the name, the size and Download), `{ upload }` ("New
 * file"), and a raw string from a row an older release stored: the field's label, never the string.
 */
function FileShown({ value, schema, full, source }: { value: unknown; schema: JsonSchema; full: boolean; source?: FileSource }) {
  const label = schema.title ?? t('record.file')
  if (typeof value !== 'object' || value === null) return <span>{label}</span>
  if ('upload' in value) return <span>{t('form.new_file')}</span>
  const file = value as FileValue
  const name = file.name ?? label
  const field = schema['x-admin']?.name ?? ''
  const image = Boolean(schema['x-admin']?.file?.image)
  const src = image ? withIdentity(file.url) ?? (source ? fileUrl(source, field, file.version) : null) : null
  if (!full) {
    return image ? <FileThumb src={src} alt={name} size={32} /> : <span className="inline-flex items-center gap-1.5"><FileText className="size-4 shrink-0 text-muted-foreground" /><span className="truncate">{name}</span></span>
  }
  return (
    <div data-file-value className="flex items-center gap-3">
      {image && <FileThumb src={src} alt={name} size={160} contain />}
      <div className="min-w-0">
        <div className="truncate">{name}</div>
        <div className="text-xs text-muted-foreground">{formatBytes(file.size)}</div>
        {source && <a href={fileUrl(source, field, file.version, true)} className="text-xs font-medium text-brand hover:underline" onClick={stop}>{t('record.download')}</a>}
      </div>
    </div>
  )
}

/**
 * A record's links of `placement` as menu items, in the manifest's order: each reads the
 * reply's `links[key]["@name"]`, and a link the reply doesn't carry (`None` for this viewer) is left out.
 */
export function linkItems(resource: ResourceSchema, links: Record<string, WireLink> | undefined, placement: 'row' | 'detail'): (MenuItem & { primary: boolean; name: string })[] {
  return (resource.record_links ?? []).flatMap((declared) => {
    const link = links?.[`@${declared.name}`]
    if (!declared.placement.includes(placement) || !link || (link.external && !safeUrl(link.href))) return []
    return [{ label: declared.label, icon: <ExternalLink />, href: link.href, external: link.external, spa: link.spa, primary: declared.primary, name: declared.name }]
  })
}

/**
 * A field value, rendered for its schema: enums as badges, booleans as icons, times as relative,
 * display hints (email, URL, currency, code), and relations by their label (linked when `href`).
 * A field `link` wraps it: external in a new tab, an SPA route in the app, a path as is.
 */
export function Value(props: ValueProps) {
  const { value, schema } = props
  const hints = schema?.['x-admin']?.hints
  const body = <ValueBody {...props} />
  const empty = value === null || value === undefined || value === ''
  // A copy button beside a value (not beside a file, a toggle or nothing).
  if (!hints?.copyable || empty || schema?.['x-admin']?.kind === 'file' || schema?.['x-admin']?.toggle) return body
  return (
    <span className="inline-flex min-w-0 items-center gap-1">
      {body}
      <CopyValue text={plainOf(value)} label={schema?.title ?? humanLabel(schema?.['x-admin']?.name ?? '')} />
    </span>
  )
}

interface ValueProps {
  value: unknown
  schema?: JsonSchema
  full?: boolean
  label?: unknown
  href?: string
  /** A one-hop via field's target record; the value keeps its own display inside the link. */
  via?: string
  link?: WireLink
  /** Where a file field's value is served from. */
  file?: FileSource
  /**
   * What stands for the value's own rendering (a display element). The field link still wraps it
   * (or its text: a link label, an email or a URL shows as text in a link), and the copy button
   * still sits beside it.
   */
  body?: ReactNode
}

/** A value's `body` inside the field's link, when it has a usable one. */
function LinkedBody({ value, schema, label, link, body }: Pick<ValueProps, 'value' | 'schema' | 'label' | 'link' | 'body'>) {
  if (!link || (link.external && !safeUrl(link.href))) return <>{body}</>
  const hints = schema?.['x-admin']?.hints
  const kind = schema?.['x-admin']?.display?.type
  const asText = (label ?? null) !== null || kind === 'email' || kind === 'url' || hints?.link_label
  const raw = display(label ?? value)
  const text = asText ? (hints?.link_label ?? cut(raw, hints?.truncate)) : body
  // As in a link without a display element: the link label, or a cut text, keeps the whole value as its title.
  const title = !asText ? undefined : hints?.link_label || (hints?.truncate && [...raw].length > hints.truncate) ? raw : undefined
  const style = 'text-brand hover:underline'
  if (link.spa) return <Link to={link.spa} className={style} title={title} onClick={stop}>{text}</Link>
  return link.external ? (
    <a href={link.href} target="_blank" rel="noopener noreferrer" className={style} title={title} onClick={stop}>{text}<ExternalLink className="ml-1 inline size-3 align-baseline" /></a>
  ) : <a href={link.href} className={style} title={title} onClick={stop}>{text}</a>
}

/**
 * An image at a URL: a preview on the record, a thumbnail elsewhere. One that fails to load shows
 * an image-off mark in the same place (with the URL on the record), never the browser's broken
 * image with its address wrapped across it.
 */
function ImageUrl({ url, full }: { url: string; full: boolean }) {
  const src = withIdentity(url)
  const [failed, setFailed] = useState<string | null>(null)
  if (failed === src) {
    return full ? (
      <span data-image-failed title={url} className="inline-flex max-w-full items-center gap-1.5 text-muted-foreground"><ImageOff aria-hidden className="size-4 shrink-0" /><span className="min-w-0 truncate">{url}</span></span>
    ) : (
      <span data-image-failed role="img" aria-label={url} title={url} className="inline-flex size-8 shrink-0 items-center justify-center rounded bg-muted text-muted-foreground"><ImageOff aria-hidden className="size-4" /></span>
    )
  }
  return full ? (
    <img data-image-url src={src} alt={url} loading="lazy" decoding="async" referrerPolicy="no-referrer" onError={() => setFailed(src)} className="max-h-80 max-w-[320px] rounded border bg-muted object-contain" />
  ) : (
    <img data-image-url src={src} alt={url} width={32} height={32} loading="lazy" decoding="async" referrerPolicy="no-referrer" onError={() => setFailed(src)} className="size-8 shrink-0 rounded bg-muted object-cover" />
  )
}

/**
 * A text `.truncate(n)` cuts, on the record: cut as everywhere, with "Show more" to read it whole
 * there (a title alone reaches neither a keyboard nor a touch screen).
 */
function CutText({ text, limit }: { text: string; limit: number }) {
  const [open, setOpen] = useState(false)
  return (
    <span data-cut-text className="whitespace-pre-wrap break-words">
      <span title={open ? undefined : text}>{open ? text : cut(text, limit)}</span>{' '}
      <button type="button" aria-expanded={open} onClick={(event) => { event.stopPropagation(); setOpen(!open) }} className="rounded text-xs font-medium whitespace-nowrap text-brand hover:underline focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none">
        {open ? t('record.show_less') : t('record.show_more')}
      </button>
    </span>
  )
}

/** Inside a link (`linked`), a value draws no anchor of its own: Markdown shows as its text. */
function ValueBody({ value, schema, full = false, label, href, via, link, file, body, linked = false }: ValueProps & { linked?: boolean }) {
  if (body !== undefined) return <LinkedBody value={value} schema={schema} label={label} link={link} body={body} />
  // A toggle is "Yes · since …" or "No"; on an index row, a check mark with the date as its title.
  if (schema?.['x-admin']?.toggle) {
    const on = value !== null && value !== undefined && value !== ''
    const plain = { ...schema, 'x-admin': { ...schema['x-admin'], toggle: false } }
    if (full) return <span>{on ? <T k="record.yes_since" values={{ when: <Value value={value} schema={plain} full /> }} /> : t('record.no')}</span>
    return on ? <span title={display(value)}><Check className="size-4 text-positive" aria-label={t('record.yes')} /></span> : <Minus className="size-4 text-muted-foreground/60" aria-label={t('record.no')} />
  }
  if (value === null || value === undefined || value === '') {
    // `.empty_label(..)`: the field's own word for nothing ("Unassigned"), else a dash.
    const empty = schema?.['x-admin']?.hints?.empty_label
    return empty ? <span data-empty-label className="text-muted-foreground">{empty}</span> : <span className="text-muted-foreground/60">—</span>
  }
  if (schema?.['x-admin']?.kind === 'file') return <FileShown value={value} schema={schema} full={full} source={file} />
  const hints = schema?.['x-admin']?.hints
  const kind = schema?.['x-admin']?.display?.type
  // A cut text keeps the whole value as its title.
  const cutTitle = (text: string) => (hints?.truncate && [...text].length > hints.truncate ? text : undefined)
  // No anchor inside a link: relations, emails and URLs show as text, or as the field's
  // link label. Anything else keeps its display (a badge, an image, a number) inside the link.
  const inLink = (relation: unknown): { text: ReactNode; title?: string } => {
    if ((relation ?? null) !== null || kind === 'email' || kind === 'url' || hints?.link_label) {
      const raw = display(relation ?? value)
      return { text: hints?.link_label ?? cut(raw, hints?.truncate), title: hints?.link_label ? raw : cutTitle(raw) }
    }
    return { text: <ValueBody value={value} schema={schema} full={full} linked /> }
  }
  if (link && (!link.external || safeUrl(link.href))) {
    const { text, title } = inLink(label)
    const style = 'text-brand hover:underline'
    if (link.spa) return <Link to={link.spa} className={style} title={title} onClick={stop}>{text}</Link>
    return link.external ? (
      <a href={link.href} target="_blank" rel="noopener noreferrer" className={style} title={title} onClick={stop}>{text}<ExternalLink className="ml-1 inline size-3 align-baseline" /></a>
    ) : <a href={link.href} className={style} title={title} onClick={stop}>{text}</a>
  }
  if (via) {
    const { text, title } = inLink(undefined)
    return <Link to={via} className="text-brand hover:underline" title={title} onClick={stop}>{text}</Link>
  }
  if (label !== undefined && label !== null) {
    const text = display(label)
    if (!href) return <span>{text}</span>
    const link = <Link to={href} className="text-brand hover:underline" onClick={stop}>{text}</Link>
    // A belongs-to link peeks at its record.
    const target = schema?.['x-admin']?.relation?.target_resource
    if (!target || linked) return link
    return <span className="group/peek inline">{link}<PeekButton slug={target} id={display(value)} title={text} /></span>
  }
  const type = schema ? primaryType(schema) : undefined
  const hint = schema?.['x-admin']?.display
  // Markdown on the record (an aside's values included), as the text elsewhere: inside a
  // link (no anchors in an anchor) or when `.truncate(n)` cuts it.
  if (hint?.type === 'markdown' && full && !linked && typeof value === 'string' && !cutTitle(value)) {
    return <div data-markdown className="space-y-2">{renderMarkdown(value)}</div>
  }
  if (schema?.enum) {
    const option = optionLabel(schema, value)
    return <Badge tone={badgeTone(schema, value)} dot title={cutTitle(option)}>{cut(option, hints?.truncate)}</Badge>
  }
  // A string with a badge: its tone, or neutral.
  if (hint?.type === 'badge' && typeof value === 'string') {
    return <Badge tone={declaredTone(schema!, value) ?? 'neutral'} dot title={value}>{cut(value, hints?.truncate)}</Badge>
  }
  // An image only at a safe URL (no referrer, lazy), else the text. A URL into the
  // panel's own API carries the identity marker, as every API request does.
  if (hint?.type === 'image_url' && typeof value === 'string' && safeImageUrl(value)) return <ImageUrl url={value} full={full} />
  // A color: its swatch beside the code, only for a well-formed one (older data shows as text).
  if (hint?.type === 'color' && isHexColor(value)) {
    return (
      <span className="inline-flex items-center gap-1.5">
        <span data-swatch aria-hidden className="inline-block size-3 shrink-0 rounded-sm border border-foreground/20" style={{ backgroundColor: value }} />
        <span className="font-mono">{value}</span>
      </span>
    )
  }
  // Bytes, short numbers and a bar, from the exact value.
  if ((hint?.type === 'bytes' || hint?.type === 'compact') && numOf(value) !== null) {
    const num = numOf(value)!
    return <span className="tabular-nums" title={plainOf(value)}>{formatValue(num, { type: hint.type })}</span>
  }
  if (hint?.type === 'progress' && numOf(value) !== null) {
    const num = numOf(value)!
    const ratio = Math.min(1, Math.max(0, (toNumber(num) ?? 0) / hint.max))
    const text = formatValue(num, { type: 'number' })
    return (
      <span data-progress className="inline-flex min-w-0 items-center gap-2" title={`${text} / ${formatValue(hint.max, { type: 'number' })}`}>
        <span
          role="progressbar"
          aria-label={schema?.title ?? humanLabel(schema?.['x-admin']?.name ?? '')}
          aria-valuenow={Math.max(0, Math.min(hint.max, toNumber(num) ?? 0))}
          aria-valuemin={0}
          aria-valuemax={hint.max}
          aria-valuetext={`${text} / ${formatValue(hint.max, { type: 'number' })}`}
          className="h-1.5 w-16 shrink-0 overflow-hidden rounded-full bg-muted"
        >
          <span className="block h-full rounded-full bg-brand" style={{ width: `${Math.round(ratio * 1000) / 10}%` }} />
        </span>
        {/* The figure has a fixed slot as wide as the largest it can be, so every bar in a column
            starts at the same x whether its figure is "0" or "104". */}
        <span data-progress-figure className="inline-block shrink-0 text-right tabular-nums" style={{ minWidth: `${formatValue(hint.max, { type: 'number' }).length}ch` }}>{text}</span>
      </span>
    )
  }
  if (hint?.type === 'relative' && typeof value === 'string') {
    if (schema?.format === 'date' && isDay(value)) {
      const [year, month, day] = value.split('-').map(Number)
      return <time dateTime={value} title={civilDate(year, month - 1, day).toLocaleDateString(activeLocale(), { dateStyle: 'medium' })} className="whitespace-nowrap">{relativeDay(value)}</time>
    }
    const title = schema?.format === 'date-time-local' ? formatCivilDateTime(value) : formatDateTime(value)
    return <time dateTime={value} title={title} className="whitespace-nowrap">{relativeTime(value)}</time>
  }
  if (type === 'boolean' || typeof value === 'boolean') {
    // A boolean's `.labels(..)` and `.badge(..)` show words; without either, a check mark or a dash.
    const labelled = schema?.oneOf?.some((branch) => branch.const === value && branch.title)
    if (hint?.type === 'badge' || labelled) {
      const text = labelled ? optionLabel(schema, value) : t(value ? 'record.yes' : 'record.no')
      if (hint?.type === 'badge') return <Badge tone={declaredTone(schema!, value) ?? 'neutral'} dot>{text}</Badge>
      return <span>{text}</span>
    }
    return value ? <Check className="size-4 text-positive" aria-label={t('record.yes')} /> : <Minus className="size-4 text-muted-foreground/60" aria-label={t('record.no')} />
  }
  if (hint?.type === 'currency') return <span className="tabular-nums">{hint.minor_units ? moneyText(value as Num, hint.code) : formatCurrency(value instanceof ExactInteger ? value.digits : value, hint.code)}</span>
  if (hint?.type === 'email' && typeof value === 'string') {
    return <a href={`mailto:${value}`} className="text-brand hover:underline" title={cutTitle(value)} onClick={stop}>{cut(value, hints?.truncate)}</a>
  }
  if (hint?.type === 'url' && typeof value === 'string' && safeUrl(value)) {
    return <a href={value} target="_blank" rel="noopener noreferrer" className="text-brand hover:underline" title={hints?.link_label ? value : cutTitle(value)} onClick={stop}>{hints?.link_label ?? cut(value, hints?.truncate)}</a>
  }
  if (schema?.format === 'date' && typeof value === 'string' && isDay(value)) {
    const [year, month, day] = value.split('-').map(Number)
    return <time dateTime={value} title={value} className="whitespace-nowrap">{civilDate(year, month - 1, day).toLocaleDateString(activeLocale(), { dateStyle: 'medium' })}</time>
  }
  // A wall-clock `DateTime` / `Time` has no zone: shown as written, in the viewer's format.
  if (schema?.format === 'date-time-local' && typeof value === 'string') {
    return <time dateTime={value} title={value} className="whitespace-nowrap">{formatCivilDateTime(value)}</time>
  }
  if (schema?.format === 'time' && typeof value === 'string') {
    return <time dateTime={value} title={value} data-numeric className="whitespace-nowrap">{formatCivilTime(value)}</time>
  }
  if (schema?.format === 'date-time' && typeof value === 'string') {
    return <time dateTime={value} title={formatDateTime(value)} className="whitespace-nowrap">{full ? formatDateTime(value) : relativeTime(value)}</time>
  }
  if (value instanceof ExactInteger) return <span className="tabular-nums">{value.digits}</span>
  if (schema && shapeOf(schema)) return <ShapeValue schema={schema} value={value} full={full} />
  // A `.code()` JSON column shows its JSON as code (with its language and cut).
  if (typeof value === 'object' && hint?.type !== 'code') {
    if (Array.isArray(value) && value.every((item) => typeof item !== 'object')) {
      return <span className="flex flex-wrap gap-1">{value.map((item, index) => <Badge key={index}>{String(item)}</Badge>)}</span>
    }
    return full ? (
      <pre className="max-h-80 overflow-auto rounded-lg bg-muted p-3 font-mono text-xs leading-relaxed">{JSON.stringify(value, null, 2)}</pre>
    ) : (
      <code className="font-mono text-xs text-muted-foreground">{display(value).slice(0, 80)}</code>
    )
  }
  const text = typeof value === 'object' ? JSON.stringify(value, null, full ? 2 : undefined) : display(value)
  // `.truncate(n)` cuts the text everywhere, the full value as the title.
  const truncate = hints?.truncate
  const title = truncate && [...text].length > truncate ? text : undefined
  if (hint?.type === 'code') {
    const lang = hints?.code_lang
    const shown = truncate ? cut(text, truncate) : full ? text : text.slice(0, 80)
    if (full && lang) {
      return (
        <span data-code-lang={lang} className="block">
          <span className="mb-1 block text-[10px] font-medium uppercase tracking-wide text-muted-foreground">{lang}</span>
          <code data-lang={lang} title={title} className="block whitespace-pre-wrap font-mono text-xs">{shown}</code>
        </span>
      )
    }
    return <code data-lang={lang} title={title} className={full ? 'block whitespace-pre-wrap font-mono text-xs' : 'font-mono text-xs'}>{shown}</code>
  }
  if (numeric(schema)) return <span className="tabular-nums">{text}</span>
  if (truncate && full && title && !linked) return <CutText text={text} limit={truncate} />
  if (truncate) return <span title={title} className={full ? 'whitespace-pre-wrap break-words' : undefined}>{cut(text, truncate)}</span>
  if (!full && schema?.['x-admin']?.kind === 'text' && text.length > 80) return <span title={text}>{text.slice(0, 80)}…</span>
  return <span className={full ? 'whitespace-pre-wrap break-words' : undefined}>{text}</span>
}

/**
 * A many field's keys as one line of chips (each the label from the sidecar, else the
 * key), "+N" past `max`, and "and more" when the server cut the value at `max_items`. One line,
 * `overflow: hidden`, so an index row keeps its height. A `locked` chip (the editor's other visible
 * keys) shows a lock and says why; with `onRemove` (the editor) every other chip has a remove
 * button, and every chip shows (wrapping, no "+N": the value is already bounded by `max_items`).
 */
export function Chips({ keys, labels, truncated, max = 8, locked, onRemove, reorder, wrap = Boolean(onRemove) }: {
  keys: unknown
  labels?: Record<string, unknown>
  truncated?: boolean
  max?: number
  /** Every chip, wrapping (a detail page; an editor always wraps). */
  wrap?: boolean
  locked?: (key: string) => boolean
  /** The chip's text and its index in `keys` (an editor removes by index). */
  onRemove?: (key: string, index: number) => void
  /** A tags editor's move handles, one in each chip. */
  reorder?: Reorder
}) {
  const list = Array.isArray(keys) ? keys.map(display) : []
  const limit = wrap ? list.length : Math.min(max, list.length)
  // One line: as many whole chips as fit, then "+N" for the rest, so a chip never ends in "…"
  // unless even the first doesn't fit alone. Every chip stays rendered (the ones past the line
  // invisible and out of the flow), so a wider cell can measure them back in.
  const line = useRef<HTMLSpanElement>(null)
  const [fit, setFit] = useState(limit)
  const signature = list.slice(0, limit).join('\u0000')
  useLayoutEffect(() => {
    const element = line.current
    if (wrap || !element) return
    const measure = () => {
      const room = element.clientWidth
      if (room <= 0) return setFit(limit)
      const chips = [...element.querySelectorAll<HTMLElement>('[data-chip]')]
      const gap = 4
      const tail = [...element.querySelectorAll<HTMLElement>('[data-chip-tail]')].reduce((sum, part) => sum + part.offsetWidth + gap, 0)
      let used = 0
      let count = 0
      for (const [index, chip] of chips.entries()) {
        const next = used + (index > 0 ? gap : 0) + chip.offsetWidth
        // The "+N" needs room only when some chips stay out.
        const more = index + 1 < list.length ? Math.max(tail, 28) : tail
        if (next + more > room) break
        used = next
        count++
      }
      const shown = Math.max(1, count)
      setFit((current) => (current === shown ? current : shown))
    }
    measure()
    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(measure)
    observer.observe(element)
    return () => observer.disconnect()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [wrap, limit, signature, truncated])
  if (!list.length && !truncated) return <span className="text-muted-foreground/60">—</span>
  const more = 'shrink-0 text-xs text-muted-foreground'
  const visible = wrap ? list.length : Math.min(fit, limit)
  return (
    <span ref={line} data-chips className={`relative flex min-w-0 items-center gap-1 ${wrap ? 'flex-wrap' : 'flex-nowrap overflow-hidden whitespace-nowrap'}`}>
      {list.slice(0, limit).map((key, index) => {
        const label = labels?.[key]
        const text = label === undefined || label === null ? key : display(label)
        const lock = locked?.(key)
        const out = !wrap && index >= visible
        return (
          // Only the first chip may shrink to an ellipsis, when it alone is wider than the cell.
          <Badge
            key={`${index}:${key}`}
            data-chip
            {...reorder?.item(index)}
            aria-hidden={out || undefined}
            className={wrap ? `shrink-0 ${REORDER_ITEM}` : out ? 'invisible absolute shrink-0' : index === 0 && visible === 1 ? 'max-w-full min-w-10 shrink' : 'shrink-0'}
            title={lock ? t('record.link_locked') : wrap ? undefined : text}
          >
            {lock && <Lock className="size-3" aria-hidden />}
            {reorder?.handle(index, key)}
            <span className="min-w-0 truncate">{text}</span>
            {onRemove && !lock && <button type="button" aria-label={t('record.remove_item', { item: text })} onClick={() => onRemove(key, index)}><X className="size-3" /></button>}
          </Badge>
        )
      })}
      {!wrap && list.length > visible && <span className={more}>+{list.length - visible}</span>}
      {truncated && <span data-chip-tail className={more}>{t('record.and_more')}</span>}
    </span>
  )
}

/**
 * A value from an audit snapshot or an approval: a redacted one is a lock chip "Hidden", a missing
 * one "—", and (in audit snapshots) a write-only change "changed"; anything else as [`Value`].
 * `inert` is for a value nobody has accepted yet, as one an agent proposes: it is only read, so no
 * image loads from it and nothing in it leads anywhere or is copied.
 */
export function MaskedValue({ value, schema, full = false, audit = false, inert = false }: { value: unknown; schema?: JsonSchema; full?: boolean; audit?: boolean; inert?: boolean }) {
  if (value === REDACTED) return <Badge>{t('record.hidden')}</Badge>
  if (audit && value === '[changed]') return <Badge>{t('audit.changed_value')}</Badge>
  if (value === undefined) return <span className="text-muted-foreground">—</span>
  return <Value value={value} schema={inert && schema ? inertSchema(schema) : schema} full={full} />
}

/** What the server writes in place of a value this viewer may not read. */
export const REDACTED = '[REDACTED]'

/** The displays that only word or tint a value. Any other may load, link to or run something. */
const INERT_DISPLAYS = new Set(['badge', 'color', 'bytes', 'compact', 'progress', 'relative', 'currency', 'code'])

/** `schema` with the value's wording kept, and nothing in it that a click or a page load would follow. */
function inertSchema(schema: JsonSchema): JsonSchema {
  const { 'x-admin': admin } = schema
  if (!admin) return schema
  return {
    ...schema,
    'x-admin': {
      ...admin,
      display: admin.display && INERT_DISPLAYS.has(admin.display.type) ? admin.display : undefined,
      hints: admin.hints && { ...admin.hints, copyable: undefined, link_label: undefined, truncate: undefined },
      file: admin.file && { ...admin.file, image: false },
    },
  }
}
