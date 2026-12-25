import { CornerDownLeft, FileText, Plus, Search } from 'lucide-react'
import { type KeyboardEvent, type ReactNode, useEffect, useId, useMemo, useRef, useState } from 'react'
import { api, bootstrap } from '../api/client'
import type { Manifest, SearchHit } from '../api/types'
import { cn, dashboardTitle, display, hasTokensPage, homePath, humanize, optionLabel, shortcutLabel } from '../lib/utils'
import { navigate } from '../router'
import { ClearButton, Dialog } from './ui'
import { useMedia } from '../lib/hooks'
import { readsAudit } from '../lib/audit'
import { t } from '../i18n'
import { newRecordTitle } from '../i18n/manifest'
import { spaPath } from '../api/paths'

interface Entry {
  key: string
  group: string
  label: string
  detail?: string
  to: string
  icon: 'page' | 'new' | 'record'
}

const webBase = bootstrap.webPath === '/' ? '' : bootstrap.webPath

/**
 * `text` with each case-insensitive occurrence of `needle` marked, so the eye finds why a row
 * matched. A query of several words marks each word where it occurs on its own.
 */
export function Highlight({ text, needle }: { text: string; needle: string }) {
  const whole = needle.trim().toLowerCase()
  if (whole.length < 1) return <>{text}</>
  const terms = [whole, ...whole.split(/\s+/).filter((term) => term.length > 1 && term !== whole)]
  const lower = text.toLowerCase()
  // The marked spans, the whole query first, then each word where nothing is marked yet.
  const spans: [number, number][] = []
  for (const term of terms) {
    for (let at = lower.indexOf(term); at !== -1; at = lower.indexOf(term, at + term.length)) {
      if (!spans.some(([start, end]) => at < end && at + term.length > start)) spans.push([at, at + term.length])
    }
  }
  if (!spans.length) return <>{text}</>
  spans.sort((a, b) => a[0] - b[0])
  const parts: ReactNode[] = []
  let from = 0
  for (const [start, end] of spans) {
    if (start > from) parts.push(text.slice(from, start))
    parts.push(<mark key={start} data-match className="rounded-[3px] bg-brand-soft px-px font-semibold text-foreground">{text.slice(start, end)}</mark>)
    from = end
  }
  parts.push(text.slice(from))
  return <>{parts}</>
}

/**
 * `text` shortened to about `max` characters around the first place `needle` occurs (or from its
 * start), cut only between words, with "…" where it was cut: a long note shows the words that
 * matched, and never stops halfway through one.
 */
export function snippet(text: string, needle: string, max = 90): string {
  if (text.length <= max) return text
  const term = needle.trim().toLowerCase()
  const at = term ? text.toLowerCase().indexOf(term) : -1
  let start = at < 0 ? 0 : Math.max(0, at - Math.floor((max - term.length) / 2))
  let end = Math.min(text.length, start + max)
  if (end === text.length) start = Math.max(0, end - max)
  // Move each cut to the nearest space inside the window, so no word is split.
  if (start > 0) {
    const space = text.indexOf(' ', start)
    if (space !== -1 && (at < 0 || space < at)) start = space + 1
  }
  if (end < text.length) {
    const space = text.lastIndexOf(' ', end)
    if (space > start && (at < 0 || space >= at + term.length)) end = space
  }
  return `${start > 0 ? '…' : ''}${text.slice(start, end).trim()}${end < text.length ? '…' : ''}`
}

/** The pages the actor may open and "New …" for resources it may create in (no network). */
function staticEntries(manifest: Manifest, approvals: boolean): Entry[] {
  const actor = manifest.actor
  const pages: Entry[] = [
    { key: 'page:/', group: t('shell.palette_go_to'), label: dashboardTitle(manifest), to: '/', icon: 'page' },
    // Only where the sidebar shows Approvals.
    ...(approvals ? [{ key: 'page:/approvals', group: t('shell.palette_go_to'), label: t('shell.approvals'), to: '/approvals', icon: 'page' } as Entry] : []),
    ...manifest.resources.map((resource): Entry => ({
      key: `page:${resource.slug}`,
      group: t('shell.palette_go_to'),
      label: resource.plural_label,
      to: homePath(resource),
      icon: 'page',
    })),
  ]
  // Pages, as navigation entries.
  for (const page of manifest.pages ?? []) pages.push({ key: `page:/pages/${page.id}`, group: t('shell.palette_go_to'), label: page.title, to: `/pages/${encodeURIComponent(page.id)}`, icon: 'page' })
  if (readsAudit(actor)) pages.push({ key: 'page:/audit', group: t('shell.palette_go_to'), label: t('shell.audit_log'), to: '/audit', icon: 'page' })
  if (hasTokensPage(manifest)) pages.push({ key: 'page:/tokens', group: t('shell.palette_go_to'), label: t('shell.tokens'), to: '/tokens', icon: 'page' })
  const creates = manifest.resources
    .filter((resource) => resource.abilities.create)
    .map((resource): Entry => ({
      key: `new:${resource.slug}`,
      group: t('shell.palette_create'),
      label: newRecordTitle(resource),
      to: spaPath.create(resource.slug),
      icon: 'new',
    }))
  return [...pages, ...creates]
}

/** A key in the palette's hints. */
function Key({ children }: { children: ReactNode }) {
  return <kbd className="inline-flex h-5 min-w-5 items-center justify-center rounded border bg-muted px-1 font-sans text-[11px] leading-none font-medium text-foreground">{children}</kbd>
}

/** ⌘K: pages, "New …", and records across every resource the actor can search. */
export function CommandPalette({ manifest, approvals = true, onClose }: { manifest: Manifest; /** Offer Approvals. */ approvals?: boolean; onClose: () => void }) {
  const [query, setQuery] = useState('')
  const [found, setFound] = useState<{ query: string; hits: SearchHit[] }>({ query: '', hits: [] })
  const [active, setActive] = useState(0)
  const keyboard = useMedia('(min-width: 40rem)', true)
  const latest = useRef(0)
  const listId = useId()
  const optionId = (index: number) => `${listId}-option-${index}`

  useEffect(() => {
    const term = query.trim()
    const request = ++latest.current
    if (term.length < 2) return
    const timer = setTimeout(() => {
      api.get<{ data: SearchHit[] }>(`/search?q=${encodeURIComponent(term)}`).then(
        (response) => request === latest.current && setFound({ query: term, hits: response.data }),
        () => request === latest.current && setFound({ query: term, hits: [] }),
      )
    }, 150)
    return () => clearTimeout(timer)
  }, [query])

  const entries = useMemo(() => {
    const needle = query.trim().toLowerCase()
    const hits = found.query === query.trim() ? found.hits : []
    const records: Entry[] = hits.map((hit) => {
      const resource = manifest.resources.find((candidate) => candidate.slug === hit.resource)
      const subtitleField = resource?.fields.find((field) => field['x-admin']?.name === resource.subtitle_field)
      const subtitle = subtitleField?.enum ? optionLabel(subtitleField, hit.subtitle) : display(hit.subtitle)
      return {
        key: `record:${hit.resource}:${display(hit.id)}`,
        group: resource?.plural_label ?? humanize(hit.resource),
        label: display(hit.title),
        detail: hit.subtitle === null || hit.subtitle === undefined ? `#${display(hit.id)}` : `${subtitle} · #${display(hit.id)}`,
        to: spaPath.record(hit.resource, display(hit.id)),
        icon: 'record',
      }
    })
    const others = staticEntries(manifest, approvals).filter((entry) => !needle || entry.label.toLowerCase().includes(needle))
    return [...records, ...others]
  }, [found, manifest, query, approvals])

  useEffect(() => setActive(0), [entries])
  // The active option stays in view as the arrows move it.
  const list = useRef<HTMLDivElement>(null)
  const input = useRef<HTMLInputElement>(null)
  useEffect(() => {
    list.current?.querySelector(`[id="${optionId(active)}"]`)?.scrollIntoView?.({ block: 'nearest' })
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active])

  const open = (entry: Entry, newTab: boolean) => {
    if (newTab) {
      window.open(webBase + entry.to, '_blank', 'noopener')
      return
    }
    onClose()
    navigate(entry.to)
  }

  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === 'ArrowDown') {
      event.preventDefault()
      setActive((index) => Math.min(entries.length - 1, index + 1))
    } else if (event.key === 'ArrowUp') {
      event.preventDefault()
      setActive((index) => Math.max(0, index - 1))
    } else if (event.key === 'Enter' && entries[active]) {
      event.preventDefault()
      open(entries[active], event.metaKey || event.ctrlKey)
    }
  }

  // The options in their groups, each group named by its heading.
  const groups: { name: string; entries: { entry: Entry; index: number }[] }[] = []
  entries.forEach((entry, index) => {
    const group = groups.at(-1)?.name === entry.group ? groups.at(-1)! : (groups.push({ name: entry.group, entries: [] }), groups.at(-1)!)
    group.entries.push({ entry, index })
  })
  return (
    <Dialog
      open
      onClose={onClose}
      title={t('shell.search')}
      size="md"
      placement="top"
      // The keys, for a keyboard (a phone has none).
      footer={keyboard && (
        <div data-palette-keys className="flex w-full items-center gap-4 text-xs text-muted-foreground">
          <span className="inline-flex items-center gap-1.5"><span className="inline-flex gap-0.5"><Key>↑</Key><Key>↓</Key></span>{t('shell.palette_navigate')}</span>
          <span className="inline-flex items-center gap-1.5"><Key>↵</Key>{t('shell.palette_open')}</span>
          <span className="inline-flex items-center gap-1.5"><Key>{shortcutLabel('↵')}</Key>{t('shell.palette_new_tab')}</span>
          <span className="ml-auto inline-flex items-center gap-1.5"><Key>{t('shell.key_escape')}</Key>{t('shell.palette_close')}</span>
        </div>
      )}
    >
      <div className="-mx-1 space-y-2 pt-1">
        <div className="relative">
          <Search aria-hidden="true" className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground" />
          <input
            role="combobox"
            aria-expanded="true"
            aria-controls={listId}
            aria-activedescendant={entries[active] ? optionId(active) : undefined}
            aria-label={t('shell.palette_search')}
            ref={input}
            className="h-10 w-full rounded-md border bg-surface pr-10 pl-9 text-sm outline-none focus:ring-2 focus:ring-ring"
            placeholder={t('shell.palette_placeholder')}
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={onKeyDown}
          />
          {query !== '' && <ClearButton input={input} onClear={() => setQuery('')} className="right-2" />}
        </div>
        {/* The results keep one height whatever their count, so the hints below never move as you type. */}
        <div className="relative h-80">
          <div id={listId} ref={list} role="listbox" aria-label={t('shell.palette_results')} className="h-full overflow-y-auto">
            {groups.map((group, at) => (
              <div key={`${group.name}:${at}`} role="group" aria-labelledby={`${listId}-group-${at}`}>
                <div id={`${listId}-group-${at}`} role="presentation" className="px-2 pt-2 pb-1 text-[11px] font-semibold tracking-wider text-muted-foreground uppercase">{group.name}</div>
                {group.entries.map(({ entry, index }) => {
                  const Icon = entry.icon === 'new' ? Plus : entry.icon === 'record' ? FileText : CornerDownLeft
                  return (
                    <div
                      key={entry.key}
                      id={optionId(index)}
                      role="option"
                      aria-selected={index === active}
                      className={cn('flex cursor-pointer items-center gap-2.5 rounded-md px-2 py-1.5 text-sm', index === active && 'bg-muted')}
                      onMouseEnter={() => setActive(index)}
                      onClick={(event) => open(entry, event.metaKey || event.ctrlKey)}
                    >
                      <Icon aria-hidden="true" className="size-4 shrink-0 text-muted-foreground" />
                      {/* A record's label is the part of its title around the match, on up to two
                          lines; it gives way before its short detail (a state and the record's number),
                          which shows the match too when that is where it was. */}
                      {entry.icon === 'record'
                        ? <span className="line-clamp-2 min-w-0 flex-1 break-words"><Highlight text={snippet(entry.label, query)} needle={query} /></span>
                        : <span className="min-w-0 flex-1 truncate"><Highlight text={entry.label} needle={query} /></span>}
                      {entry.detail && <span className="ml-auto shrink-0 text-xs whitespace-nowrap text-muted-foreground"><Highlight text={entry.detail} needle={query} /></span>}
                    </div>
                  )
                })}
              </div>
            ))}
          </div>
          {entries.length === 0 && <p className="absolute inset-x-0 top-0 px-2 py-6 text-center text-sm text-muted-foreground">{t('shell.palette_nothing')}</p>}
        </div>
        <p aria-live="polite" aria-atomic="true" className="sr-only">{entries.length ? t('shell.palette_count', { count: entries.length }) : t('shell.palette_nothing')}</p>
      </div>
    </Dialog>
  )
}
