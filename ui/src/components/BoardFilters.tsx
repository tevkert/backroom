import { ChevronDown, RotateCcw } from 'lucide-react'
import { type ReactNode, useEffect, useMemo, useRef, useState } from 'react'
import type { BoardFilterDef } from '../api/types'
import { boardOptionsKey, boardOptionsUrl, SEARCH_ABOVE, useProvided, useSearch } from '../lib/provided'
import { type BoardValues, DATE_PRESETS, defaultText, effective, explicitRange, own, readFilters, values as copy, withFilters } from '../lib/boardFilters'
import { cn, formatDays } from '../lib/utils'
import { navigate, useLocation, useQuery } from '../router'
import { rangeLabel } from './charts/format'
import { Button, Checkbox, Input, Popover } from './ui'
import { activeLocale, t } from '../i18n'
import { target } from '../lib/landmarks'

type BoardOption = { value: string; label: string }
/** A select whose options are known (a provider's, once loaded). */
type ResolvedFilter = Omit<BoardFilterDef, 'options'> & { options: BoardOption[] }

/**
 * The board's filter values from the page's query string. Values the manifest refuses are
 * dropped, and the URL is rewritten without them; `set` pushes a history entry, or with `replace`
 * rewrites the current one.
 */
export function useBoardFilters(filters: readonly BoardFilterDef[]): { values: BoardValues; set: (values: BoardValues, options?: { replace?: boolean }) => void } {
  const path = useLocation()
  const search = useQuery()
  const { values, dropped } = useMemo(() => readFilters(search, filters), [search, filters])
  useEffect(() => {
    if (dropped) navigate(`${path}${withFilters(search, values)}`, { replace: true })
  }, [dropped, path, search, values])
  return { values, set: (next, options) => navigate(`${path}${withFilters(search, next)}`, { replace: options?.replace ?? false }) }
}

/** `text` with its first letter capitalised, as a control's option reads. */
const capital = (text: string) => text.charAt(0).toLocaleUpperCase(activeLocale()) + text.slice(1)

/** A dates value's words: a preset's name, or its days. */
function datesLabel(text: string): string {
  if (text === '') return t('board.any_time')
  const days = explicitRange(text)
  return days ? formatDays(days.start, days.end) : capital(rangeLabel(text))
}

const control = 'h-8 shrink-0 rounded-md border border-input bg-surface text-sm shadow-xs outline-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/20'

/** A compact native select with the filter's label as its accessible name. */
function CompactSelect({ label, value, onChange, children, width, busy }: { label: string; value: string; onChange: (value: string) => void; children: ReactNode; width: string; busy?: boolean }) {
  return (
    <span className={cn('relative shrink-0 max-sm:w-full', width)}>
      <select aria-label={label} aria-busy={busy || undefined} value={value} onChange={(event) => onChange(event.target.value)} className={cn(control, 'w-full appearance-none truncate pr-7 pl-2.5')}>
        {children}
      </select>
      <ChevronDown className="pointer-events-none absolute top-1/2 right-2 size-4 -translate-y-1/2 text-muted-foreground" />
    </span>
  )
}

const CUSTOM = '\u0000custom'

/** A dates filter: presets and "Custom…", whose two dates apply when its popover closes. */
function DatesFilter({ filter, value, onChange }: { filter: BoardFilterDef; value: string; onChange: (value: string) => void }) {
  const [open, setOpen] = useState(false)
  const anchor = useRef<HTMLSpanElement>(null)
  const current = explicitRange(value)
  const [from, setFrom] = useState(current?.start ?? '')
  const [to, setTo] = useState(current?.end ?? '')
  const draft = from && to ? explicitRange(`${from}..${to}`) : null
  const presets: string[] = [...DATE_PRESETS]
  const fallback = defaultText(filter)
  if (fallback && !presets.includes(fallback)) presets.push(fallback)
  if (value && !current && !presets.includes(value)) presets.push(value)
  const close = () => {
    setOpen(false)
    // Closing it unchanged pushes no history entry.
    if (draft && `${draft.start}..${draft.end}` !== value) onChange(`${draft.start}..${draft.end}`)
  }
  const choose = (next: string) => {
    if (next !== CUSTOM) return onChange(next)
    setFrom(current?.start ?? '')
    setTo(current?.end ?? '')
    setOpen(true)
  }
  return (
    <span ref={anchor} className="inline-flex shrink-0 max-sm:w-full">
      <CompactSelect label={filter.label} value={value} onChange={choose} width="w-40">
        {presets.map((preset) => <option key={preset} value={preset}>{datesLabel(preset)}</option>)}
        {current && <option value={value}>{datesLabel(value)}</option>}
        <option value="">{t('board.any_time')}</option>
        <option value={CUSTOM}>{t('board.custom')}</option>
      </CompactSelect>
      {open && anchor.current && (
        <Popover anchor={anchor.current} label={t('board.custom_range', { label: filter.label })} onClose={close} className="w-[21rem] max-w-[calc(100vw-1rem)] p-3">
          <div className="grid grid-cols-1 gap-2 min-[340px]:grid-cols-2">
            <label className="grid min-w-0 gap-1 text-xs text-muted-foreground">{t('board.from')}<Input type="date" value={from} max={to || undefined} onChange={(event) => setFrom(event.target.value)} className="h-8 min-w-0 px-2" /></label>
            <label className="grid min-w-0 gap-1 text-xs text-muted-foreground">{t('board.to')}<Input type="date" value={to} min={from || undefined} onChange={(event) => setTo(event.target.value)} className="h-8 min-w-0 px-2" /></label>
          </div>
          {from && to && !draft && <p role="alert" className="mt-2 text-xs text-critical">{t('board.custom_invalid')}</p>}
          <div className="mt-2 flex justify-end">
            <Button size="sm" disabled={Boolean(from && to && !draft)} onClick={close}>{t('board.apply')}</Button>
          </div>
        </Popover>
      )}
    </span>
  )
}

/**
 * A multiple select: a fixed-width button that opens checkboxes. Each check applies at once, as
 * a list's filters do; the first change while the popover is open pushes a history entry and the
 * next ones rewrite it, so Back undoes the whole visit. Above 20 options the popover has a search
 * box, and a single select with that many opens the same popover, where a pick applies
 * and closes.
 */
function MultiFilter({ filter, value, onChange, busy }: { filter: ResolvedFilter; value: string; onChange: (value: string, options?: { replace?: boolean }) => void; busy?: boolean }) {
  const [open, setOpen] = useState(false)
  // What is checked while the popover is open (the URL catches up as each check applies).
  const [picked, setPicked] = useState<string[]>([])
  // Whether this visit has already pushed its history entry.
  const pushed = useRef(false)
  const anchor = useRef<HTMLButtonElement>(null)
  const chosen = value ? value.split(',') : []
  const search = useSearch(filter.options, open ? picked : chosen)
  const names = chosen.map((choice) => filter.options.find((option) => option.value === choice)?.label ?? choice)
  const show = () => {
    setPicked(chosen)
    pushed.current = false
    setOpen(true)
  }
  const close = () => {
    setOpen(false)
    search.setTerm('')
  }
  const toggle = (option: string) => {
    if (!filter.multiple) {
      close()
      // The popover is gone: keyboard focus goes back to its button, not to the page.
      anchor.current?.focus()
      if (option !== value) onChange(option)
      return
    }
    const next = picked.includes(option) ? picked.filter((item) => item !== option) : [...picked, option]
    setPicked(next)
    const text = filter.options.map((candidate) => candidate.value).filter((candidate) => next.includes(candidate)).join(',')
    if (text === value) return
    onChange(text, { replace: pushed.current })
    pushed.current = true
  }
  return (
    <>
      <button
        ref={anchor}
        type="button"
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-busy={busy || undefined}
        title={names.length ? t('board.summary', { label: filter.label, values: names.join(', ') }) : undefined}
        onClick={() => (open ? close() : show())}
        className={cn(control, 'inline-flex w-48 items-center gap-1.5 px-2.5 text-left max-sm:w-full')}
      >
        <span className="min-w-0 flex-1 truncate">
          <span className="text-muted-foreground">{filter.label}: </span>
          {names.length ? names.join(', ') : t('board.all')}
        </span>
        {names.length > 1 && <span className="shrink-0 rounded bg-muted px-1 text-xs tabular-nums text-muted-foreground">{names.length}</span>}
        <ChevronDown className="size-4 shrink-0 text-muted-foreground" />
      </button>
      {open && anchor.current && (
        <Popover anchor={anchor.current} label={filter.label} onClose={close} className="w-64 p-3">
          {search.searchable && <Input aria-label={t('shell.search_ellipsis')} placeholder={t('shell.search_ellipsis')} value={search.term} onChange={(event) => search.setTerm(event.target.value)} onClear={() => search.setTerm('')} className="h-8 px-2" />}
          <div className={cn('card-scroll -mx-1 max-h-64', search.searchable && 'mt-2')}>
            {!filter.multiple && (
              <button type="button" className="flex h-8 w-full items-center rounded-md px-1 text-left hover:bg-muted" onClick={() => toggle('')}>{t('board.all')}</button>
            )}
            {(search.shown as BoardOption[]).map((option) =>
              filter.multiple ? (
                <label key={option.value} className="flex h-8 items-center gap-2 rounded-md px-1 hover:bg-muted">
                  <Checkbox checked={picked.includes(option.value)} onChange={() => toggle(option.value)} />
                  <span className="truncate">{option.label}</span>
                </label>
              ) : (
                <button key={option.value} type="button" aria-pressed={option.value === value} className={cn('flex h-8 w-full items-center rounded-md px-1 text-left hover:bg-muted', option.value === value && 'font-medium')} onClick={() => toggle(option.value)}>
                  <span className="truncate">{option.label}</span>
                </button>
              ),
            )}
          </div>
        </Popover>
      )}
    </>
  )
}

/** A select filter: checkboxes for a multiple one, a searchable popover above 20, else a native select. */
function SelectFilter({ filter, value, onChange, busy }: { filter: ResolvedFilter; value: string; onChange: (value: string, options?: { replace?: boolean }) => void; busy?: boolean }) {
  if (filter.multiple || filter.options.length > SEARCH_ABOVE) return <MultiFilter filter={filter} value={value} onChange={onChange} busy={busy} />
  return (
    <CompactSelect label={filter.label} value={value} onChange={onChange} width="w-40" busy={busy}>
      <option value="">{t('board.all')}</option>
      {filter.options.map((option) => <option key={option.value} value={option.value}>{option.label}</option>)}
      {value && !filter.options.some((option) => option.value === value) && <option value={value}>{value}</option>}
    </CompactSelect>
  )
}

/** A select whose options a provider offers, read through the cache when it shows. */
function ProvidedFilter({ page, filter, value, explicit, onChange }: { page?: string; filter: BoardFilterDef; value: string; explicit: boolean; onChange: (value: string, options?: { replace?: boolean }) => void }) {
  const { choices, error } = useProvided(boardOptionsKey(page, filter.name), boardOptionsUrl(page, filter.name))
  const options = useMemo(() => (choices ?? []).map((choice) => ({ value: String(choice.value), label: choice.label })), [choices])
  // The default applies as the server applies it: the values the provider offers, in its order. A
  // value the query sets stays as it is, for the server to judge.
  if (!explicit && choices) {
    const given = value ? value.split(',') : []
    value = options.filter((option) => given.includes(option.value)).map((option) => option.value).join(',')
  }
  return (
    <>
      <SelectFilter filter={{ ...filter, options }} value={value} onChange={onChange} busy={!choices && !error} />
      {error && <span role="alert" className="shrink-0 text-xs text-critical">{t('form.choices_failed')}</span>}
    </>
  )
}

/**
 * The board's filter bar: one fixed row under the page header that scrolls sideways on a
 * narrow screen; Reset keeps its space at the trailing edge and shows once a filter differs from
 * its default.
 */
export function BoardFilterBar({ filters, values, onChange, page }: { filters: readonly BoardFilterDef[]; values: BoardValues; onChange: (values: BoardValues, options?: { replace?: boolean }) => void; /** A page's board (its filters' options route); the dashboard's without. */ page?: string }) {
  if (filters.length === 0) return null
  const set = (filter: BoardFilterDef, text: string, options?: { replace?: boolean }) => {
    const next = copy(values)
    if (text === defaultText(filter)) delete next[filter.name]
    else next[filter.name] = text
    onChange(next, options)
  }
  const changed = Object.keys(values).length > 0
  return (
    <div role="group" aria-label={t('board.filters')} data-board-filters {...target('filters')} className="mb-4 flex h-9 min-w-0 items-center gap-2 overflow-x-auto overflow-y-hidden max-sm:h-auto max-sm:flex-wrap max-sm:overflow-visible">
      {filters.map((filter) => {
        const value = effective(filter, values)
        if (filter.kind === 'dates') return <DatesFilter key={filter.name} filter={filter} value={value} onChange={(text) => set(filter, text)} />
        if (filter.options === 'dynamic') return <ProvidedFilter key={filter.name} page={page} filter={filter} value={value} explicit={own(values, filter.name) !== undefined} onChange={(text, options) => set(filter, text, options)} />
        return <SelectFilter key={filter.name} filter={{ ...filter, options: filter.options }} value={value} onChange={(text, options) => set(filter, text, options)} />
      })}
      <Button
        variant="ghost"
        size="sm"
        // Unchanged, it holds its place beside the filters on a wide row; on a phone, where the
        // filters stack, an invisible button would be a blank line of its own, so it isn't there.
        className={cn('ml-auto shrink-0', !changed && 'invisible max-sm:hidden')}
        aria-hidden={!changed || undefined}
        tabIndex={changed ? undefined : -1}
        onClick={() => onChange(copy())}
      >
        <RotateCcw />{t('board.reset')}
      </Button>
    </div>
  )
}
