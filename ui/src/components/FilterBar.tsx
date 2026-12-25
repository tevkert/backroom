// The list's filters beside its search: "+ Filter" (the searchable menu, also `F`), up to three
// pinned slots (`quick_filters`), a chip for each other active filter in URL order, and Clear.
// "+ Filter" comes first, so no pill turning into a wider chip, no chip added and no Clear appearing
// ever moves it or the menu open beneath it. A pinned slot never moves or disappears: activating it
// turns its pill into its chip in place, so an open panel stays anchored where it opened. On a phone
// the slots and chips scroll sideways in one row beside a fixed "+ Filter", and panels open as
// bottom sheets.
import { ChevronDown, Plus, X } from 'lucide-react'
import { type KeyboardEvent, type ReactNode, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import type { Labels, ResourceSchema } from '../api/types'
import { useFilterHistory } from '../lib/filterHistory'
import {
  type ChipParts, fieldChip, type FilterTarget, filterTargets, isToggle, kindOf, type Mode, modesOf, namedChip, pinnedTargets, replaceField, shortValues, switchMode, valuesOf,
} from '../lib/filters'
import { usePhone, useScrollEdges } from '../lib/hooks'
import { target as landmark } from '../lib/landmarks'
import { type Condition, parseListState } from '../lib/listState'
import { cn } from '../lib/utils'
import { useToast } from './feedback'
import { FilterMenu } from './FilterMenu'
import { FilterPanel, modeName } from './FilterPanel'
import { Button, Dialog, DropdownMenu, modalOpen, Popover, type PopoverClose } from './ui'
import { t } from '../i18n'
import { keyIsTaken } from '../extensions/focus'

export { namedSummary, summarize } from '../lib/filters'

/** An open panel: its filter, the element it hangs from, and its own lifecycle refs. */
interface Open {
  target: FilterTarget
  anchor: HTMLElement
  mode?: Mode
  alive: { current: boolean }
  flush: { current: (() => void) | null }
}

export function FilterBar({ resource, query, base, keep, labels, total = null }: {
  resource: ResourceSchema
  /** The committed list query (`?q=…&filter[…]=…`). */
  query: string
  /** The list's path, which every filter change navigates to with its new query. */
  base: string
  /** Adds what the list's query leaves out to each address it navigates to (the Explore tab's pickers). */
  keep?: (search: string) => string
  labels?: Labels
  /** The rows the current filters match, when the list counts them (the phone sheet's Done says it). */
  total?: number | null
}) {
  const named = useMemo(() => new Set((resource.filters ?? []).map((filter) => filter.name)), [resource])
  const conditions = useMemo(() => parseListState(query, named).conditions, [query, named])
  const history = useFilterHistory(base, query, named, keep)
  const targets = useMemo(() => filterTargets(resource), [resource])
  const pinned = useMemo(() => pinnedTargets(resource, targets), [resource, targets])
  const pinnedNames = useMemo(() => pinned.map((target) => target.name), [pinned])
  const sorted = (resource.default_sort ?? '').replace(/^-/, '')
  const first = useMemo(() => [...pinnedNames, ...(sorted ? [sorted] : [])], [pinnedNames, sorted])
  const phone = usePhone()
  const toast = useToast()
  const [open, setOpen] = useState<Open | null>(null)
  const [menu, setMenu] = useState(false)
  const menuOpen = useRef(false)
  menuOpen.current = menu
  const bar = useRef<HTMLDivElement>(null)
  const strip = useRef<HTMLDivElement>(null)
  const addButton = useRef<HTMLButtonElement>(null)
  const edges = useScrollEdges(strip)
  // The toolbar is one tab stop: the stop last focused (else the first) takes Tab, the arrows move.
  const [focusKey, setFocusKey] = useState<string | null>(null)
  const refocus = useRef<string | null>(null)

  // Each field's conditions, in the order the URL first names them.
  const groups = useMemo(() => {
    const map = new Map<string, Condition[]>()
    for (const condition of conditions) map.set(condition.field, [...(map.get(condition.field) ?? []), condition])
    return map
  }, [conditions])
  const targetOf = (name: string) => targets.find((candidate) => candidate.name === name)

  const own = (name: string) => history.conditions().filter((condition) => condition.field === name)
  const remove = (name: string) => history.discrete(history.conditions().filter((condition) => condition.field !== name))
  const clear = () => {
    history.discrete([])
    toast({
      tone: 'neutral',
      title: t('filter.cleared'),
      untilNavigation: true,
      action: { label: t('filter.undo'), onSelect: () => window.history.back() },
    })
  }
  const toggle = (name: string) => {
    const all = history.conditions()
    history.discrete(all.some((condition) => condition.field === name) ? all.filter((condition) => condition.field !== name) : [...all, { field: name, op: '', value: 'true' }])
  }
  const openPanel = (target: FilterTarget, anchor: HTMLElement, mode?: Mode) => {
    setMenu(false)
    history.begin(target.name)
    setOpen({ target, anchor, mode, alive: { current: true }, flush: { current: null } })
  }
  const focusIn = (anchor: HTMLElement | undefined) =>
    anchor?.isConnected ? anchor.querySelector<HTMLElement>('[data-values]') ?? anchor.querySelector<HTMLElement>('[data-stop]') ?? anchor.querySelector<HTMLElement>('button') : addButton.current
  const closePanel = (reason: PopoverClose | 'done') => {
    const current = open
    if (!current) return
    if (reason !== 'escape') current.flush.current?.()
    current.alive.current = false
    history.end()
    setOpen(null)
    // A pick that finished the panel leaves focus where the panel was opened from.
    if (reason === 'done') focusIn(current.anchor)?.focus()
  }
  const switchTo = (target: FilterTarget, anchor: HTMLElement, mode: Mode) => {
    if (target.type !== 'field') return
    const next = switchMode(target.field, own(target.name), mode)
    if (next) history.discrete(replaceField(history.conditions(), target.name, next))
    else openPanel(target, anchor, mode)
  }

  // `F` opens the menu; Shift+F clears every filter (only when there is one to clear).
  const latest = useRef({ clear, open: () => setMenu(true), conditions })
  latest.current = { clear, open: () => setMenu(true), conditions }
  const filterable = targets.length > 0
  useEffect(() => {
    if (!filterable) return
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (event.metaKey || event.ctrlKey || event.altKey || event.isComposing || event.repeat) return
      // Not while typing, inside a dialog or menu, or inside an element that owns its keys.
      if (keyIsTaken(event, '[role=dialog], [role=menu], [role=listbox]') || modalOpen() || menuOpen.current) return
      // A Latin layout's own `f`; any other layout's key in the F position.
      const latin = /^[a-z]$/i.test(event.key)
      if (latin ? event.key.toLowerCase() !== 'f' : event.code !== 'KeyF') return
      if (event.shiftKey) {
        if (!latest.current.conditions.length) return
        event.preventDefault()
        latest.current.clear()
        return
      }
      event.preventDefault()
      latest.current.open()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [filterable])

  // The roving tab stop, and focus after a chip removed with Backspace or Delete.
  useLayoutEffect(() => {
    const stops = [...(bar.current?.querySelectorAll<HTMLElement>('[data-stop]') ?? [])]
    if (refocus.current) {
      const wanted = stops.find((stop) => stop.dataset.stop === refocus.current) ?? addButton.current
      refocus.current = null
      wanted?.focus()
      if (wanted?.dataset.stop) setFocusKey(wanted.dataset.stop)
    }
    const current = stops.find((stop) => stop.dataset.stop === focusKey) ?? stops[0]
    for (const stop of stops) stop.tabIndex = stop === current ? 0 : -1
  })
  const onBarKey = (event: KeyboardEvent<HTMLDivElement>) => {
    // Keys from the panels and menus portalled out of the toolbar reach it through React's tree;
    // only its own controls are its business.
    if (!bar.current?.contains(event.target as Node)) return
    const stops = [...(bar.current?.querySelectorAll<HTMLElement>('[data-stop]') ?? [])]
    const focused = document.activeElement as HTMLElement | null
    if (!focused || !bar.current?.contains(focused) || focused.tagName === 'INPUT') return
    if (event.key === 'Backspace' || event.key === 'Delete') {
      const chip = focused.closest<HTMLElement>('[data-filter]')
      const name = chip?.dataset.filter
      if (!chip || !name || !groups.has(name)) return
      event.preventDefault()
      // Focus moves to the next filter's first stop (else the one before); a pinned slot keeps it.
      const inside = stops.filter((stop) => chip.contains(stop))
      const filters = (list: HTMLElement[]) => list.filter((stop) => stop.closest('[data-filter]'))
      const later = filters(stops.slice(stops.indexOf(inside.at(-1)!) + 1))
      const earlier = filters(stops.slice(0, stops.indexOf(inside[0])))
      refocus.current = chip.hasAttribute('data-pin') ? `pin:${name}` : (later[0] ?? earlier.at(-1))?.dataset.stop ?? 'add'
      remove(name)
      return
    }
    // From a control that isn't a stop (a chip's label), the stops on either side of it.
    const at = stops.indexOf(focused)
    const following = at >= 0 ? at + 1 : stops.findIndex((stop) => focused.compareDocumentPosition(stop) & Node.DOCUMENT_POSITION_FOLLOWING)
    const preceding = at >= 0 ? at - 1 : (following < 0 ? stops.length : following) - 1
    const next = event.key === 'ArrowRight' ? stops[following] ?? stops[0]
      : event.key === 'ArrowLeft' ? stops[preceding] ?? stops.at(-1)
        : event.key === 'Home' ? stops[0]
          : event.key === 'End' ? stops.at(-1)
            : undefined
    if (!next) return
    event.preventDefault()
    next.focus()
    setFocusKey(next.dataset.stop ?? null)
  }

  if (!filterable) return null
  const count = groups.size
  const doneText = total !== null ? t('filter.done_results', { count: total }) : t('filter.done')
  const unpinned = [...groups.keys()].filter((name) => !pinnedNames.includes(name))
  const chipProps = { phone, labels, slug: resource.slug, openName: open?.target.name ?? null, onOpen: openPanel, onRemove: remove, onToggle: toggle, onSwitch: switchTo, onFocusStop: setFocusKey }
  // "+ Filter", which opens the filter menu (also `F`).
  const addFilter = (
    <Button
      ref={addButton}
      variant="outline"
      size="sm"
      data-stop="add"
      aria-label={t('filter.add')}
      aria-keyshortcuts="F"
      title={t('filter.add_shortcut')}
      aria-haspopup="dialog"
      aria-expanded={menu}
      onFocus={() => setFocusKey('add')}
      onClick={() => setMenu((was) => !was)}
      className="h-8 max-sm:order-first"
    >
      <Plus />
      {t('filter.filter')}
      {/* The count's room is kept while there is none, so the first filter doesn't push the strip beside it. */}
      {phone && <span className={cn('tabular-nums text-muted-foreground', count === 0 && 'invisible')}>({count || 1})</span>}
    </Button>
  )
  return (
    // One element for the filters, carrying the `filters` landmark. On a phone it has its row to
    // itself; wider, it takes the room between the search and Columns and wraps inside it, so
    // "+ Filter" and the pinned slots at its start never move when a chip is added.
    <div
      ref={bar}
      role="toolbar"
      aria-label={t('filter.filters')}
      onKeyDown={onBarKey}
      {...landmark('filters')}
      className="flex min-w-0 items-center gap-2 max-sm:w-full sm:flex-1 sm:basis-80 sm:flex-wrap"
    >
      {/* Below `sm` one row that scrolls sideways (its height never grows); from `sm` its chips sit
          in the toolbar's own wrapping row. */}
      <div
        ref={strip}
        data-filter-strip
        data-fade-start={edges.start || undefined}
        data-fade-end={edges.end || undefined}
        className="edge-fade flex min-w-0 flex-1 items-center gap-2 overflow-x-auto [scrollbar-width:none] sm:contents [&::-webkit-scrollbar]:hidden"
      >
        {/* Wider than a phone, "+ Filter" leads, right after the search: nothing before it changes
            width, so picking, changing or clearing a filter never moves it or its open menu. */}
        {!phone && addFilter}
        {pinned.map((target) => (
          <FilterChip key={`pin:${target.name}`} pinned target={target} name={target.name} group={groups.get(target.name) ?? []} {...chipProps} />
        ))}
        {unpinned.map((name) => (
          <FilterChip key={name} target={targetOf(name)} name={name} group={groups.get(name)!} {...chipProps} />
        ))}
      </div>
      {phone && addFilter}
      {conditions.length > 0 && (
        <Button variant="ghost" size="sm" data-stop="clear" onFocus={() => setFocusKey('clear')} onClick={clear} className="max-sm:hidden">
          {t('form.clear')}
        </Button>
      )}
      {menu && addButton.current && (
        <FilterMenu
          resource={resource}
          targets={targets}
          first={first}
          history={history}
          labels={labels}
          anchor={addButton.current}
          phone={phone}
          total={total}
          onClose={() => setMenu(false)}
          onClear={clear}
          onLastChip={() => {
            const chips = [...(strip.current?.querySelectorAll<HTMLElement>('[data-filter]') ?? [])].filter((chip) => groups.has(chip.dataset.filter ?? ''))
            const last = chips.at(-1)
            ;(last?.querySelector<HTMLElement>('[data-values]') ?? last?.querySelector<HTMLElement>('[data-stop]') ?? addButton.current)?.focus()
          }}
        />
      )}
      {open && !phone && (
        <Popover anchor={open.anchor} label={open.target.label} onClose={closePanel} focusBack={() => focusIn(open.anchor)}>
          <Panel resource={resource} open={open} history={history} labels={labels} phone={false} done={() => closePanel('done')} />
        </Popover>
      )}
      {open && phone && (
        <Dialog open placement="bottom" title={open.target.label} onClose={() => closePanel('outside')} footer={<Button className="w-full" onClick={() => closePanel('outside')}>{doneText}</Button>}>
          <Panel resource={resource} open={open} history={history} labels={labels} phone done={() => closePanel('done')} />
        </Dialog>
      )}
    </div>
  )
}

function Panel({ resource, open, history, labels, phone, done }: { resource: ResourceSchema; open: Open; history: ReturnType<typeof useFilterHistory>; labels?: Labels; phone: boolean; done: () => void }) {
  const name = open.target.name
  const conditions = history.conditions().filter((condition) => condition.field === name)
  return (
    <FilterPanel
      resource={resource}
      target={open.target}
      conditions={conditions}
      update={(change) => {
        const next = change(history.conditions().filter((condition) => condition.field === name))
        if (next) history.change(name, next)
      }}
      labels={labels}
      mode={open.mode}
      host={{ done, alive: open.alive, flush: open.flush, phone }}
    />
  )
}

const segment = 'inline-flex h-full shrink-0 items-center outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset'

/**
 * One filter in the toolbar. A pinned slot is a pill while inactive (`+ Status`, dashed) and its
 * chip once active, keeping the same element and its first button throughout. A toggle is one
 * pressable pill. A chip is `[Label][operator ▾][values][×]` (a named filter `[Label: values][×]`);
 * on a phone, `[Label: values ▾][×]`, with the operator switch in the panel's sheet.
 */
function FilterChip({ target, name, group, pinned = false, phone, labels, slug, openName, onOpen, onRemove, onToggle, onSwitch, onFocusStop }: {
  target: FilterTarget | undefined
  name: string
  group: Condition[]
  pinned?: boolean
  phone: boolean
  labels?: Labels
  slug: string
  openName: string | null
  onOpen: (target: FilterTarget, anchor: HTMLElement, mode?: Mode) => void
  onRemove: (name: string) => void
  onToggle: (name: string) => void
  onSwitch: (target: FilterTarget, anchor: HTMLElement, mode: Mode) => void
  onFocusStop: (key: string) => void
}) {
  const box = useRef<HTMLSpanElement>(null)
  const active = group.length > 0
  const stop = (key: string) => ({ 'data-stop': key, tabIndex: -1, onFocus: () => onFocusStop(key) })
  const open = () => target && box.current && onOpen(target, box.current)
  const expanded = openName === name
  const remove = (label: string) => (
    <button type="button" {...stop(`${name}:remove`)} aria-label={t('filter.remove', { label })} onClick={() => onRemove(name)} className={cn(segment, 'rounded-r-md border-l px-1.5 text-muted-foreground hover:text-foreground', phone && 'px-2.5')}>
      <X className="size-3.5" />
    </button>
  )

  // A toggle: one pressable pill when pinned; once active elsewhere, a chip that only removes.
  if (target?.type === 'named' && isToggle(target.filter)) {
    if (pinned) {
      return (
        <span ref={box} data-filter={name} data-pin={name} className="inline-flex shrink-0">
          <button
            type="button"
            {...stop(`pin:${name}`)}
            aria-pressed={active}
            title={target.filter.help ?? undefined}
            onClick={() => onToggle(name)}
            className={cn('inline-flex h-8 items-center rounded-md border px-2.5 text-sm whitespace-nowrap outline-none focus-visible:ring-2 focus-visible:ring-ring', active ? 'border-brand bg-brand-soft font-medium text-foreground' : 'border-dashed border-input text-muted-foreground hover:bg-muted hover:text-foreground')}
          >
            {target.label}
          </button>
        </span>
      )
    }
    return (
      <span ref={box} data-filter={name} data-chip={name} role="group" aria-label={target.label} title={target.filter.help ?? undefined} className="inline-flex h-8 shrink-0 items-center rounded-md border bg-muted/40 text-sm">
        <span className="px-2.5 whitespace-nowrap">{target.label}</span>
        {remove(target.label)}
      </span>
    )
  }

  const parts: ChipParts | null = !active ? null
    : target?.type === 'field' ? fieldChip(target.field, group, labels, slug)
      : target?.type === 'named' ? namedChip(target.filter, group[0]?.value ?? '', slug)
        // A filter the manifest doesn't know (an old link): its conditions as they are, removable.
        : { label: name, mode: null, op: '', values: [group.map((condition) => `${condition.op} ${condition.value}`).join(', ')], summary: `${name} ${group.map((condition) => `${condition.op} ${condition.value}`).join(', ')}` }
  const label = target?.label ?? name
  const values = parts ? shortValues(parts.values) : ''
  const full = parts?.values.join(t('filter.list_separator')) ?? ''
  const field = target?.type === 'field' ? target.field : undefined
  const modes = field && parts ? modesOf(field, field && kindOf(field) === 'enum' ? valuesOf(group).length : 1) : []
  const combined = phone || target?.type === 'named' || !target

  // The first button: the pill, then the chip's label (or its whole text where it is one button).
  const trigger: ReactNode = (
    <button
      type="button"
      data-trigger
      {...(!active || combined ? { ...stop(active ? `${name}:values` : `pin:${name}`), ...(active ? { 'data-values': true } : {}) } : { tabIndex: -1 })}
      aria-haspopup={target ? 'dialog' : undefined}
      aria-expanded={target ? expanded : undefined}
      aria-label={active && combined ? parts!.summary : undefined}
      title={active && combined ? parts!.summary : target?.type === 'named' ? target.filter.help ?? undefined : undefined}
      onClick={open}
      className={cn(
        'inline-flex h-8 min-w-0 items-center gap-1 text-sm whitespace-nowrap outline-none focus-visible:ring-2 focus-visible:ring-ring',
        !active ? 'rounded-md border border-dashed border-input px-2.5 text-muted-foreground hover:bg-muted hover:text-foreground' : cn(segment, 'rounded-l-md px-2.5', !combined && 'pr-1.5 font-medium'),
      )}
    >
      {!active ? (
        <>
          <Plus aria-hidden className="size-3.5" />
          {label}
        </>
      ) : combined ? (
        <>
          <span className="max-w-64 truncate">
            {target?.type === 'named' || !target ? `${label}: ${values}` : `${label}: ${parts!.op ? `${parts!.op} ` : ''}${values}`}
          </span>
          {phone && <ChevronDown aria-hidden className="size-3.5 shrink-0 text-muted-foreground" />}
        </>
      ) : (
        label
      )}
    </button>
  )

  return (
    <span
      ref={box}
      data-filter={name}
      {...(pinned ? { 'data-pin': name } : { 'data-chip': name })}
      role={active ? 'group' : undefined}
      aria-label={active ? parts!.summary : undefined}
      className={cn('inline-flex h-8 max-w-full shrink-0 items-center text-sm', active && 'rounded-md border bg-muted/40')}
    >
      {trigger}
      {active && !combined && field && (
        modes.length >= 2 && parts!.mode ? (
          <DropdownMenu
            label={t('filter.op_menu', { label })}
            align="start"
            trigger={
              <button type="button" {...stop(`${name}:op`)} aria-label={`${parts!.op} — ${t('filter.op_menu', { label })}`} className={cn(segment, 'gap-0.5 px-1.5 text-muted-foreground hover:text-foreground')}>
                {parts!.op}
                <ChevronDown aria-hidden className="size-3" />
              </button>
            }
            items={modes.map((mode) => ({
              label: modeName(field, mode, valuesOf(group).length),
              active: mode === parts!.mode,
              onSelect: () => box.current && onSwitch(target!, box.current, mode),
            }))}
          />
        ) : parts!.op ? (
          <span className="px-1.5 whitespace-nowrap text-muted-foreground">{parts!.op}</span>
        ) : null
      )}
      {active && !combined && (
        <button type="button" {...stop(`${name}:values`)} data-values title={full} aria-label={full} onClick={open} className={cn(segment, 'max-w-64 px-1.5')}>
          <span className="truncate">{values}</span>
        </button>
      )}
      {active && remove(label)}
    </span>
  )
}

