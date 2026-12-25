import { ArrowUpRight, Eye, SearchX } from 'lucide-react'
import { useEffect, useMemo, useRef, useSyncExternalStore } from 'react'
import type { RecordResponse, ResourceSchema } from '../api/types'
import { t } from '../i18n'
import { useData } from '../lib/data'
import { recordKey, recordUrl } from '../lib/keys'
import { useResource } from '../lib/resources'
import { visible } from '../forms/when'
import { Link, useLocation } from '../router'
import { cn, display } from '../lib/utils'
import { buttonVariants, Dialog, EmptyState, Skeleton } from './ui'
import { Chips, Value } from './Value'
import { apiPath, spaPath } from '../api/paths'
import { displayBody, useDisplays } from '../extensions/display'

const stop = (event: { stopPropagation(): void }) => event.stopPropagation()

/** The record a peek sheet shows: one at a time, held outside any cell (a list re-rendering its rows never closes it). */
interface Peek {
  slug: string
  id: string
  title: string
}

let shown: Peek | null = null
const listeners = new Set<() => void>()
/** What to call when a peek `openPeek` opened stops showing. */
const closers = new WeakMap<Peek, () => void>()
const setPeek = (next: Peek | null) => {
  const previous = shown
  shown = next
  if (previous && previous !== next) {
    closers.get(previous)?.()
    closers.delete(previous)
  }
  for (const listener of listeners) listener()
}
const subscribe = (listener: () => void) => {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

/**
 * A small button beside a belongs-to link (lists, records, related tabs), shown on
 * hover and keyboard focus. It opens the peek sheet (`PeekHost`). A target the manifest doesn't
 * list gets no button (its link isn't there either).
 */
export function PeekButton({ slug, id, title }: { slug: string; id: string; title: string }) {
  const target = useResource(slug)
  // Only a record the viewer may open (`Get`): the link is only there then too.
  if (!target || !target.abilities.get) return null
  return (
    <button
      type="button"
      data-peek
      aria-label={t('record.peek', { title })}
      title={t('record.peek', { title })}
      className="ml-1 inline-flex size-5 items-center justify-center rounded align-middle text-muted-foreground opacity-0 outline-none group-hover/peek:opacity-100 [@media(hover:none)]:opacity-100 hover:bg-muted hover:text-foreground focus-visible:opacity-100 focus-visible:ring-2 focus-visible:ring-ring"
      onClick={(event) => {
        // Never the row's click (a clickable row opens its record).
        stop(event)
        setPeek({ slug, id, title })
      }}
    >
      <Eye className="size-3.5" />
    </button>
  )
}

/**
 * Opens the peek sheet on `slug`'s record `id`. `closed` settles when that sheet stops
 * showing (closed, a navigation, a new peek); `close()` closes it if it still shows.
 */
export function openPeek(slug: string, id: string, title: string): { closed: Promise<void>; close(): void } {
  const peek: Peek = { slug, id, title }
  const closed = new Promise<void>((resolve) => closers.set(peek, resolve))
  setPeek(peek)
  return { closed, close: () => shown === peek && setPeek(null) }
}

/**
 * The peek sheet, mounted once beside the shell: a read-only sheet with the target's
 * detail fields, read with an ordinary `GET /resources/{target}/{id}` through the cache (no
 * actions, tabs or edit button). A navigation closes it.
 */
export function PeekHost() {
  const peek = useSyncExternalStore(subscribe, () => shown)
  const path = useLocation()
  const opened = useRef(path)
  useEffect(() => {
    if (peek && opened.current !== path) setPeek(null)
    opened.current = path
  }, [path, peek])
  const target = useResource(peek?.slug)
  return (
    <Dialog open={Boolean(peek && target)} onClose={() => setPeek(null)} size="sheet" title={peek?.title ?? ''}>
      {peek && target && <PeekBody key={`${peek.slug}:${peek.id}`} target={target} id={peek.id} />}
    </Dialog>
  )
}

function PeekBody({ target, id }: { target: ResourceSchema; id: string }) {
  const { data, error } = useData<RecordResponse>(recordKey(target.slug, id), recordUrl(target.slug, id))
  // The record page's detail fields: not hidden, readable, not a tab, and shown by their condition
  // (a hidden field's tag arms no undefined-tag warning). Before the early returns, so the hooks
  // run in the same order on every render.
  const fields = useMemo(
    () => (data ? target.fields.filter((field) => !field['x-admin']?.hide_on_detail && !field['x-admin']?.write_only && field['x-admin']?.many?.mode !== 'tab' && visible(field, target.fields, data.data)) : []),
    [target, data],
  )
  const displayOf = useDisplays(fields)
  if (error && !data) return <EmptyState icon={<SearchX />} title={t('record.peek_unavailable')} description={t('record.peek_unavailable_help')} />
  if (!data) return <Skeleton className="h-64 rounded-lg" />
  const links = data.links?.[display(data.data[target.id_field])] ?? {}
  const file = { base: apiPath.record(target.slug, id) }
  // Filled fields first, empty ones after them (in their own order), so the sheet leads with facts.
  const empty = (field: (typeof fields)[number]) => {
    const value = data.data[field['x-admin']!.name!]
    return value === null || value === undefined || value === '' || (Array.isArray(value) && value.length === 0)
  }
  const ordered = [...fields.filter((field) => !empty(field)), ...fields.filter(empty)]
  return (
    <>
    {/* The way on to the whole record: its page has the actions, tabs and history the sheet leaves out. */}
    <div className="mb-4 flex justify-end">
      <Link to={spaPath.record(target.slug, id)} data-peek-open className={buttonVariants({ variant: 'outline', size: 'sm' })}>
        {t('record.open_record')}<ArrowUpRight aria-hidden />
      </Link>
    </div>
    <dl data-peek-sheet className="grid gap-x-6 gap-y-4 sm:grid-cols-2">
      {ordered.map((field) => {
        const name = field['x-admin']!.name!
        const value = data.data[name]
        const label = field['x-admin']?.relation && value !== null && value !== undefined ? data.labels?.[name]?.[display(value)] : undefined
        const many = field['x-admin']?.relation_kind === 'many'
        const body = many ? undefined : displayBody(displayOf(field), data.data, field, { resource: target.slug, recordId: id, placement: 'peek' })
        return (
          <div key={name} className={cn('min-w-0', (many || field['x-admin']?.kind === 'text') && 'sm:col-span-2')}>
            <dt className="text-xs font-medium text-muted-foreground">{field.title}</dt>
            <dd className="mt-1 text-sm">
              {many ? <Chips keys={value} labels={data.labels?.[name] as Record<string, unknown> | undefined} truncated={data.truncated?.includes(name)} /> : <Value value={value} schema={field} full label={label} link={links[name]} file={file} body={body} />}
            </dd>
          </div>
        )
      })}
    </dl>
    </>
  )
}
