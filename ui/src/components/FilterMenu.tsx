// The "+ Filter" menu (also `F`): one search over the list's filters and their values. Matching at
// its root is synchronous and offline: field and filter names first, then values the manifest
// already lists (enum options, a named filter's static choices, Yes / No, date presets), then, from
// two characters, a search of each relation on the server, which runs only once one is chosen.
// Picking one value goes back to the root with the search cleared, so the next filter is more
// typing ("add another"); Escape or a click outside closes the menu and keeps what was applied.
import { ChevronLeft, Search } from 'lucide-react'
import { type KeyboardEvent, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from 'react'
import type { Labels, ResourceSchema } from '../api/types'
import type { FilterHistory } from '../lib/filterHistory'
import {
  booleanLabel, dateModes, fieldChip, type FilterTarget, inCondition, allowedOps, isToggle, kindOf, matchesWords, namedChip, PRESETS, presetLabel, shortValues, staticChoices, valuesOf, wordsOf,
} from '../lib/filters'
import { type Condition, joinList, splitList } from '../lib/listState'
import { cn, optionsOf } from '../lib/utils'
import { FilterPanel, type PanelHost } from './FilterPanel'
import { Button, ClearButton, Dialog, Popover, type PopoverClose } from './ui'
import { t } from '../i18n'

/** At most this many value rows per filter, and in all. */
const PER_FILTER = 8
const VALUES = 20
/** At most this many "Search … for …" rows, once the search has two characters. */
const RELATIONS = 4

type Row =
  | { type: 'target'; target: FilterTarget }
  | { type: 'value'; target: FilterTarget; value: string; text: string; apply: (current: Condition[]) => Condition[] }
  | { type: 'relation'; target: FilterTarget; term: string }

/** A value's change to a filter: one more value of a list (`in`), or the value itself. */
function valueRows(target: FilterTarget): { value: string; apply: (current: Condition[]) => Condition[] }[] {
  const name = target.name
  if (target.type === 'named') {
    const filter = target.filter
    if (isToggle(filter)) return []
    const schema = filter.input_schema
    const set = (value: string) => () => [{ field: name, op: '', value }]
    if (schema.type === 'boolean') return [true, false].map((value) => ({ value: booleanLabel(schema, value), apply: set(String(value)) }))
    const list = schema.type === 'array'
    return staticChoices(filter).map((choice) => ({
      value: choice.label,
      apply: list
        ? (current: Condition[]) => {
            const had = current[0]?.value ? splitList(current[0].value) : []
            return [{ field: name, op: '', value: joinList(had.includes(choice.value) ? had : [...had, choice.value]) }]
          }
        : set(choice.value),
    }))
  }
  const field = target.field
  const kind = kindOf(field)
  const ops = allowedOps(field)
  if (kind === 'enum' && (ops.includes('in') || ops.includes('eq'))) {
    return optionsOf(field).map((option) => ({
      value: option.label,
      apply: (current: Condition[]) => {
        const had = current.some((condition) => condition.op === 'in' || condition.op === 'eq') ? valuesOf(current) : []
        const value = String(option.value)
        return [inCondition(name, had.includes(value) ? had : [...had, value], ops)]
      },
    }))
  }
  if (kind === 'bool' && ops.includes('eq')) return [true, false].map((value) => ({ value: booleanLabel(field, value), apply: () => [{ field: name, op: 'eq', value: String(value) }] }))
  if ((kind === 'date' || kind === 'day') && dateModes(field).includes('within')) {
    return PRESETS.map((token) => ({ value: presetLabel(token), apply: () => [{ field: name, op: 'within', value: token }] }))
  }
  return []
}

/** Operators the values alone don't say (`is not Pending`); `is`, `is any of` and `within` go without saying. */
const PLAIN = new Set(['in', 'eq', 'has', 'within'])

/** What an active filter is set to, short, for its row in the menu (`Pending`, `Last 7 days`). */
export function activeSummary(target: FilterTarget, conditions: Condition[], labels?: Labels, slug?: string): string {
  if (!conditions.length) return ''
  const parts = target.type === 'field' ? fieldChip(target.field, conditions, labels, slug) : namedChip(target.filter, conditions[0]?.value ?? '', slug)
  const values = shortValues(parts.values)
  if (!values) return parts.op
  return parts.op && parts.mode && !PLAIN.has(parts.mode) ? `${parts.op} ${values}` : values
}

/** The menu's rows for `query`: every filter while it is empty. */
export function menuRows(targets: FilterTarget[], query: string, first: string[]): Row[] {
  const words = wordsOf(query)
  if (!words.length) return targets.map((target) => ({ type: 'target', target }))
  const rows: Row[] = targets.filter((target) => matchesWords(words, wordsOf(target.label))).map((target) => ({ type: 'target', target }))
  // Pinned filters and the one the list sorts by offer their values first ("Placed on: Last 7 days").
  const order = [...targets].sort((a, b) => Number(!first.includes(a.name)) - Number(!first.includes(b.name)))
  let values = 0
  for (const target of order) {
    let mine = 0
    const label = wordsOf(target.label)
    for (const row of valueRows(target)) {
      if (values === VALUES || mine === PER_FILTER) break
      const own = wordsOf(row.value)
      // Every word matches the filter's name or the value, and at least one the value itself.
      if (!matchesWords(words, [...label, ...own]) || !words.some((word) => own.some((candidate) => candidate.startsWith(word)))) continue
      rows.push({ type: 'value', target, value: row.value, text: `${target.label}: ${row.value}`, apply: row.apply })
      mine++
      values++
    }
  }
  if (query.trim().length >= 2) {
    const relations = targets.filter((target) => target.type === 'field' && (kindOf(target.field) === 'relation' || kindOf(target.field) === 'many')).slice(0, RELATIONS)
    for (const target of relations) rows.push({ type: 'relation', target, term: query.trim() })
  }
  return rows
}

export function FilterMenu({ resource, targets, first, history, labels, anchor, phone, total, onClose, onLastChip, onClear }: {
  resource: ResourceSchema
  targets: FilterTarget[]
  /** The filters whose values come first (the pinned ones, the sorted date). */
  first: string[]
  history: FilterHistory
  labels?: Labels
  anchor: HTMLElement
  phone: boolean
  total: number | null
  onClose: (reason: PopoverClose | 'done') => void
  /** Backspace in the empty search at the root: the menu closes and the last chip takes focus. */
  onLastChip: () => void
  /** Clear all, from the phone sheet's footer (with the same Undo as the toolbar's Clear). */
  onClear: () => void
}) {
  const [level, setLevel] = useState<{ target: FilterTarget; term?: string } | null>(null)
  const [search, setSearch] = useState('')
  const [active, setActive] = useState(0)
  const input = useRef<HTMLInputElement>(null)
  const listId = useId()
  const alive = useRef(true)
  const flush = useRef<(() => void) | null>(null)
  const rows = useMemo(() => (level ? [] : menuRows(targets, search, first)), [level, targets, search, first])
  const current = history.conditions()
  const count = new Set(current.map((condition) => condition.field)).size

  const body = useRef<HTMLDivElement>(null)
  // The list's bottom fades while more rows follow below what it shows.
  const scroller = useRef<HTMLDivElement>(null)
  const [more, setMore] = useState(false)
  useLayoutEffect(() => {
    const element = scroller.current
    if (!element) return
    const measure = () => setMore(element.scrollTop + element.clientHeight < element.scrollHeight - 1)
    measure()
    element.addEventListener('scroll', measure, { passive: true })
    return () => element.removeEventListener('scroll', measure)
  }, [rows, level])
  // The row the arrows reach stays in view.
  useEffect(() => {
    const row = scroller.current?.querySelector<HTMLElement>('[data-active]')
    row?.scrollIntoView?.({ block: 'nearest' })
  }, [active, rows])
  useEffect(() => {
    // Back at the root the search takes focus again; inside a filter, its panel's first control.
    if (!level) return input.current?.focus()
    const box = body.current
    const first = box?.querySelector<HTMLElement>('[data-autofocus]') ?? box?.querySelector<HTMLElement>('input:not([type=checkbox]):not([type=radio]), select') ?? box?.querySelector<HTMLElement>('input, button')
    first?.focus()
  }, [level])
  useEffect(() => () => history.end(), [history])

  const root = () => {
    flush.current?.()
    history.end()
    setLevel(null)
    setSearch('')
    setActive(0)
  }
  const enter = (target: FilterTarget, term?: string) => {
    history.begin(target.name)
    setLevel({ target, term })
  }
  const own = (name: string) => history.conditions().filter((condition) => condition.field === name)
  const choose = (row: Row | undefined) => {
    if (!row) return
    if (row.type === 'relation') return enter(row.target, row.term)
    if (row.type === 'value') {
      history.change(row.target.name, row.apply(own(row.target.name)))
      setSearch('')
      setActive(0)
      input.current?.focus()
      return
    }
    const target = row.target
    if (target.type === 'named' && isToggle(target.filter)) {
      const all = history.conditions()
      const on = all.some((condition) => condition.field === target.name)
      history.discrete(on ? all.filter((condition) => condition.field !== target.name) : [...all, { field: target.name, op: '', value: 'true' }])
      setSearch('')
      input.current?.focus()
      return
    }
    enter(target)
  }
  const close = (reason: PopoverClose | 'done') => {
    if (reason === 'escape') alive.current = false
    else flush.current?.()
    alive.current = false
    onClose(reason)
  }
  const onSearchKey = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault()
      if (rows.length) setActive((at) => (at + (event.key === 'ArrowDown' ? 1 : -1) + rows.length) % rows.length)
    } else if (event.key === 'Enter') {
      event.preventDefault()
      choose(rows[Math.min(active, rows.length - 1)])
    } else if (event.key === 'Backspace' && search === '') {
      event.preventDefault()
      close('done')
      onLastChip()
    }
  }

  const host: PanelHost = { done: root, back: root, alive, flush, phone }
  const searchBox = (
    <div className="relative">
      <Search aria-hidden className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground" />
      <input
        ref={input}
        type="text"
        role="combobox"
        data-autofocus
        aria-label={t('filter.search_filters')}
        aria-expanded
        aria-controls={listId}
        aria-autocomplete="list"
        aria-activedescendant={rows.length ? `${listId}-${Math.min(active, rows.length - 1)}` : undefined}
        placeholder={t('filter.search_placeholder')}
        autoComplete="off"
        value={search}
        onChange={(event) => {
          setSearch(event.target.value)
          setActive(0)
        }}
        onKeyDown={onSearchKey}
        className="h-8 w-full rounded-md border border-input bg-surface pr-8 pl-8 text-sm outline-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/20"
      />
      {search !== '' && <ClearButton input={input} onClear={() => {
        setSearch('')
        setActive(0)
      }} />}
    </div>
  )
  const back = level && (
    <div className="flex items-center gap-1">
      <button type="button" aria-label={t('filter.back')} onClick={root} className="inline-flex size-7 items-center justify-center rounded-md text-muted-foreground outline-none hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"><ChevronLeft className="size-4" /></button>
      <span className="truncate text-sm font-medium">{level.target.label}</span>
    </div>
  )
  const list = (
    <div ref={scroller} role="menu" id={listId} aria-label={t('filter.add')} data-fade-end={(!phone && more) || undefined} className={cn('-mx-1 mt-1', !phone && 'menu-scroll max-h-80 overflow-y-auto')}>
      {rows.length === 0 && <p className="px-2 py-1.5 text-sm text-muted-foreground">{t('filter.no_matches')}</p>}
      {rows.map((row, index) => {
        const toggle = row.type === 'target' && row.target.type === 'named' && isToggle(row.target.filter)
        const on = toggle && current.some((condition) => condition.field === row.target.name)
        // A filter that is already set says so, and to what.
        const summary = row.type === 'target' && !toggle ? activeSummary(row.target, current.filter((condition) => condition.field === row.target.name), labels, resource.slug) : ''
        return (
          <button
            key={`${row.type}:${row.target.name}:${row.type === 'value' ? row.value : ''}`}
            id={`${listId}-${index}`}
            type="button"
            role={toggle ? 'menuitemcheckbox' : 'menuitem'}
            aria-checked={toggle ? on : undefined}
            tabIndex={-1}
            data-active={index === active || undefined}
            // Focus stays in the search box: the next filter is just more typing.
            onMouseDown={(event) => event.preventDefault()}
            onMouseMove={() => index !== active && setActive(index)}
            onClick={() => choose(row)}
            className={cn('flex w-full items-center gap-2 rounded-md px-2 text-left text-sm outline-none', phone ? 'min-h-11' : 'min-h-8', index === active && 'bg-muted')}
          >
            {row.type === 'target' && <span data-row-label className="min-w-0 flex-1 truncate">{row.target.label}</span>}
            {row.type === 'target' && toggle && on && <span aria-hidden className="text-brand">✓</span>}
            {summary && (
              <span data-active-filter className="flex max-w-[55%] min-w-0 shrink-0 items-center gap-1.5 text-xs text-muted-foreground">
                <span className="truncate">{summary}</span>
              </span>
            )}
            {row.type === 'value' && (
              <span className="min-w-0 flex-1 truncate"><span className="text-muted-foreground">{row.target.label}: </span>{row.value}</span>
            )}
            {row.type === 'relation' && <span className="min-w-0 flex-1 truncate text-muted-foreground">{t('filter.search_relation', { relation: row.target.label, query: row.term })}</span>}
          </button>
        )
      })}
    </div>
  )
  const panel = level && (
    <div ref={body}>
    <FilterPanel
      key={`${level.target.name}:${level.term ?? ''}`}
      resource={resource}
      target={level.target}
      conditions={current.filter((condition) => condition.field === level.target.name)}
      update={(change) => {
        const next = change(own(level.target.name))
        if (next) history.change(level.target.name, next)
      }}
      labels={labels}
      host={host}
      term={level.term}
    />
    </div>
  )

  if (phone) {
    return (
      <Dialog
        open
        placement="bottom"
        full
        title={t('filter.filters')}
        onClose={() => close('outside')}
        toolbar={level ? back : searchBox}
        footer={
          <>
            {count > 0 && <Button variant="ghost" className="mr-auto" onClick={() => {
              close('done')
              onClear()
            }}>{t('filter.clear_all', { count })}</Button>}
            <Button onClick={() => close('done')}>{total !== null ? t('filter.done_results', { count: total }) : t('filter.done')}</Button>
          </>
        }
      >
        {level ? panel : list}
      </Dialog>
    )
  }
  return (
    <Popover anchor={anchor} label={t('filter.add')} onClose={close} className="w-80 p-2">
      {level ? (
        <div className="space-y-2">
          {back}
          {panel}
        </div>
      ) : (
        <>
          {searchBox}
          {list}
        </>
      )}
    </Popover>
  )
}
