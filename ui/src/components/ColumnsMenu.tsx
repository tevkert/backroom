import { Columns3 } from 'lucide-react'
import { useEffect, useId, useRef, useState } from 'react'
import { Button, Checkbox, popoverRoom } from './ui'
import { t } from '../i18n'
import { panelId, panelKey } from '../api/client'
import { cn } from '../lib/utils'

/** A viewer's column choice for one resource: columns turned on and off against the defaults. */
export interface ColumnChoice {
  on: string[]
  off: string[]
}

const storageKey = (actorId: string, slug: string, view?: string) => panelKey(`columns:${actorId}:${slug}${view ? `:view:${view}` : ""}`)

/** The key saved choices had before panels: `main` still reads it, until a new choice is saved. */
const legacyKey = (actorId: string, slug: string) => `backroom:columns:${actorId}:${slug}`

/** The stored choice (read synchronously, before the first render); `null` when absent or unavailable. */
export function readColumns(actorId: string, slug: string, view?: string): ColumnChoice | null {
  try {
    const stored = localStorage.getItem(storageKey(actorId, slug, view)) ?? (!view && panelId() === 'main' ? localStorage.getItem(legacyKey(actorId, slug)) : null)
    const parsed = JSON.parse(stored ?? 'null')
    if (parsed && Array.isArray(parsed.on) && Array.isArray(parsed.off)) return { on: parsed.on, off: parsed.off }
  } catch {
    // Storage is a convenience: the defaults still apply.
  }
  return null
}

/** Stores (or, for `null`, forgets) the choice. */
export function writeColumns(actorId: string, slug: string, choice: ColumnChoice | null, view?: string): void {
  try {
    if (choice) localStorage.setItem(storageKey(actorId, slug, view), JSON.stringify(choice))
    else localStorage.removeItem(storageKey(actorId, slug, view))
    if (!view && panelId() === 'main') localStorage.removeItem(legacyKey(actorId, slug))
  } catch {
    // Storage is a convenience.
  }
}

/** Whether `name` is shown: the viewer's choice, else the server default. Columns added later follow their default. */
export function columnShown(name: string, shownByDefault: boolean, choice: ColumnChoice | null): boolean {
  if (choice?.on.includes(name)) return true
  if (choice?.off.includes(name)) return false
  return shownByDefault
}

/**
 * The Columns popover: a non-modal dialog holding a group of checkboxes (the shown and optional
 * columns the viewer can read) and "Reset". The title is always on. Escape closes it and gives
 * focus back to its button. Two columns with one label are told apart by their field names. A
 * ticked column the list sets aside at this width (`narrowed`) says so under its name, so a tick
 * with no column in sight isn't a puzzle; ticking or unticking any column shows every ticked one.
 */
export function ColumnsMenu({ columns, title, choice, narrowed, onChange }: {
  columns: { name: string; label: string; shownByDefault: boolean }[]
  title: { name: string; label: string } | null
  choice: ColumnChoice | null
  narrowed?: ReadonlySet<string>
  onChange: (choice: ColumnChoice | null) => void
}) {
  const [open, setOpen] = useState(false)
  // Measured from the button when it opens: the panel opens up when there's more room there, and
  // its list scrolls so Reset always stays inside the window.
  const [place, setPlace] = useState<{ above: boolean; room: number }>({ above: false, room: 384 })
  const root = useRef<HTMLDivElement>(null)
  const button = useRef<HTMLButtonElement>(null)
  const panel = useRef<HTMLDivElement>(null)
  const panelId = useId()
  useEffect(() => {
    if (!open) return
    const close = (event: MouseEvent) => {
      if (!root.current?.contains(event.target as Node)) setOpen(false)
    }
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return
      if (panel.current?.contains(document.activeElement)) button.current?.focus()
      setOpen(false)
    }
    document.addEventListener('mousedown', close)
    document.addEventListener('keydown', onKey)
    panel.current?.querySelector<HTMLElement>('input:not(:disabled)')?.focus()
    return () => {
      document.removeEventListener('mousedown', close)
      document.removeEventListener('keydown', onKey)
    }
  }, [open])
  const toggle = (name: string, shownByDefault: boolean, on: boolean) => {
    const current = choice ?? { on: [], off: [] }
    const next = {
      on: current.on.filter((entry) => entry !== name),
      off: current.off.filter((entry) => entry !== name),
    }
    if (on !== shownByDefault) (on ? next.on : next.off).push(name)
    onChange(next.on.length || next.off.length ? next : null)
  }
  const all = [...(title ? [title.label] : []), ...columns.map((column) => column.label)]
  const labelOf = (column: { name: string; label: string }) => (all.filter((label) => label === column.label).length > 1 ? `${column.label} (${column.name})` : column.label)
  return (
    // As high as the search beside it, so a row aligned to its top centres the smaller button.
    <div ref={root} className="relative flex h-8 items-center">
      {/* Matches the search, Group by and All/Deleted controls beside it at h-8. */}
      <Button ref={button} variant="outline" size="sm" aria-label={t('list.columns')} title={t('list.columns')} className="h-8 @max-5xl:w-8 @max-5xl:px-0" aria-haspopup="dialog" aria-expanded={open} aria-controls={open ? panelId : undefined} onClick={() => {
        const rect = button.current?.getBoundingClientRect()
        if (!open && rect) setPlace(popoverRoom(rect))
        setOpen((value) => !value)
      }}>
        <Columns3 /><span className="sr-only @5xl:not-sr-only">{t('list.columns')}</span>
      </Button>
      {open && (
        <div ref={panel} id={panelId} role="dialog" aria-label={t('list.columns')} data-columns-menu data-side={place.above ? 'above' : 'below'} style={{ maxHeight: place.room }} className={cn('absolute right-0 z-30 flex w-64 flex-col rounded-lg border bg-surface p-1.5 text-sm shadow-lg animate-[fade-in_100ms_ease-out]', place.above ? 'bottom-full mb-1' : 'top-full mt-1')}>
          <div role="group" aria-label={t('list.columns')} className="max-h-96 min-h-0 flex-1 overflow-y-auto overscroll-contain">
            {title && (
              <label className="flex items-center gap-2 rounded-md px-2 py-1.5 text-muted-foreground">
                <Checkbox checked disabled aria-label={title.label} />
                <span className="min-w-0 truncate">{title.label}</span>
              </label>
            )}
            {columns.map((column) => {
              const on = columnShown(column.name, column.shownByDefault, choice)
              const aside = on && Boolean(narrowed?.has(column.name))
              const note = `${panelId}-${column.name}-narrowed`
              return (
                <label key={column.name} className="flex items-center gap-2 rounded-md px-2 py-1.5 hover:bg-muted">
                  <Checkbox checked={on} aria-label={labelOf(column)} aria-describedby={aside ? note : undefined} onChange={(event) => toggle(column.name, column.shownByDefault, event.target.checked)} />
                  <span className="flex min-w-0 flex-col">
                    <span className="min-w-0 truncate">{labelOf(column)}</span>
                    {aside && <span id={note} data-narrowed className="truncate text-xs text-muted-foreground">{t('list.hidden_at_width')}</span>}
                  </span>
                </label>
              )
            })}
          </div>
          <div className="mt-1 shrink-0 border-t pt-1">
            <Button variant="ghost" size="sm" className="w-full justify-start" disabled={!choice} onClick={() => onChange(null)}>{t('list.reset')}</Button>
          </div>
        </div>
      )}
    </div>
  )
}
