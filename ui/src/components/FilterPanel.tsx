// One value panel per kind of filter, shared by the pinned pills, the chips and the "+ Filter" menu.
// There is no Apply button: a choice applies as it is clicked, and a typed value applies on Enter,
// on blur or Tab, or when the panel closes (never on each keystroke, so typing `10` never filters by
// `1` first). Escape closes the panel and keeps what was already applied.
import { Check } from 'lucide-react'
import { type KeyboardEvent, type MutableRefObject, type ReactNode, useEffect, useId, useRef, useState } from 'react'
import { query } from '../api/client'
import type { JsonSchema, Labels, NamedFilter, ResourceSchema } from '../api/types'
import { transient } from '../lib/data'
import {
  allowedOps, booleanLabel, dateConditions, dateModes, emptiable, type FilterTarget, fold, inCondition, kindOf, labelOf, type Mode, modeWord, modesOf, nameOf, numberModeName,
  numberPreview, numberText, parseNumber, parseText, PRESETS, presetLabel, readDate, relationLabel, rememberTitle, staticChoices, switchMode, valuesOf,
} from '../lib/filters'
import { type Condition, isDay, joinList, splitList } from '../lib/listState'
import { filterOptionsKey, filterOptionsUrl, useProvided } from '../lib/provided'
import { cn, display, optionsOf } from '../lib/utils'
import { Checkbox, Input } from './ui'
import { minorCurrency } from '../lib/money'
import { t } from '../i18n'
import { apiPath } from '../api/paths'

/** Above this many choices a panel has a search box. */
const SEARCH_FROM = 8

/** What a panel needs from the surface it opened in. */
export interface PanelHost {
  /** A pick that finishes the panel (a single choice, a preset, Enter): it closes, or the menu returns to its root. */
  done: () => void
  /** Backspace where there is nothing left to delete: the menu goes back a level. */
  back?: () => void
  /** True while the panel is open: a typed value never applies once it closed with Escape. */
  alive: MutableRefObject<boolean>
  /** Set by the panel: applies what is typed and not yet applied (the surface calls it on close). */
  flush: MutableRefObject<(() => void) | null>
  /** Rows a thumb can hit (a phone's sheet). */
  phone: boolean
}

export interface PanelProps {
  resource: ResourceSchema
  target: FilterTarget
  /** The filter's conditions as shown (the committed URL's). */
  conditions: Condition[]
  /** Applies a change computed from the filter's latest conditions (`null`: no change). */
  update: (change: (current: Condition[]) => Condition[] | null) => void
  labels?: Labels
  host: PanelHost
  /** A relation search typed in the menu, carried into the panel. */
  term?: string
  /** The operator the panel opens with (a chip's switch to one that needs a new value). */
  mode?: Mode
}

const rowClass = (phone: boolean) =>
  cn('flex w-full items-center gap-2 rounded-md px-2 text-left text-sm outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset', phone ? 'min-h-11' : 'min-h-8')

/** Text the person can still delete: Backspace there edits it rather than going back a level. */
function editing(target: EventTarget | null): boolean {
  const element = target as HTMLInputElement | null
  if (!element || !('value' in element)) return false
  if (element.tagName === 'INPUT' && ['checkbox', 'radio', 'button'].includes(element.type)) return false
  return element.value !== ''
}

/** A panel's choices, in order: the rows the arrows move between. */
const ROW = '[data-panel-row]'

/**
 * The arrows over the `[data-panel-row]` rows inside the element handling the key: ↓ and ↑ step
 * (wrapping), Home and End jump, ↓ from the search box or the operator switch enters the rows and ↑
 * from the first row goes back to the search box. Enter on a checkbox row toggles it, as Space does.
 * Fields that read the arrows themselves (a date, a number) keep them. True when it took the key.
 */
export function moveAmongRows(event: KeyboardEvent<HTMLElement>): boolean {
  const panel = event.currentTarget
  const focused = document.activeElement as HTMLElement | null
  if (!focused || !panel.contains(focused)) return false
  const row = focused.matches(ROW)
  if (event.key === 'Enter' && row && focused.tagName === 'INPUT' && (focused as HTMLInputElement).type === 'checkbox') {
    focused.click()
    return true
  }
  const sideways = event.key === 'ArrowLeft' || event.key === 'ArrowRight'
  if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key) && !(sideways && row && focused.closest('[data-segmented]'))) return false
  const rows = [...panel.querySelectorAll<HTMLElement>(ROW)].filter((candidate) => !candidate.matches(':disabled'))
  if (!rows.length) return false
  const search = panel.querySelector<HTMLElement>('[data-panel-search]')
  const at = rows.indexOf(focused)
  let next: HTMLElement | undefined
  if (at < 0) {
    // Only from the search box or the operator switch; any other field keeps its keys.
    if (event.key !== 'ArrowDown' || !(focused === search || focused.closest('[data-mode-switch]'))) return false
    next = rows[0]
  } else if (event.key === 'Home') next = rows[0]
  else if (event.key === 'End') next = rows.at(-1)
  else if (event.key === 'ArrowDown' || event.key === 'ArrowRight') next = rows[at + 1] ?? rows[0]
  else next = at === 0 && search ? search : rows[at - 1] ?? rows.at(-1)
  next?.focus()
  return true
}

export function FilterPanel(props: PanelProps) {
  const { target, host } = props
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (moveAmongRows(event)) {
      event.preventDefault()
      return
    }
    if (event.key !== 'Backspace' || !host.back || editing(event.target)) return
    event.preventDefault()
    host.back()
  }
  return (
    <div data-filter-panel={target.name} onKeyDown={onKeyDown} className="space-y-2">
      {target.type === 'named' ? <NamedPanel {...props} filter={target.filter} /> : <FieldPanel {...props} field={target.field} />}
    </div>
  )
}

function FieldPanel(props: PanelProps & { field: JsonSchema }) {
  switch (kindOf(props.field)) {
    case 'enum':
      return <EnumPanel {...props} />
    case 'bool':
      return <BoolPanel {...props} />
    case 'relation':
    case 'many':
      return <RelationPanel {...props} />
    case 'number':
      return <NumberPanel {...props} />
    case 'date':
    case 'day':
    case 'time':
      return dateModes(props.field).length ? <DatePanel {...props} /> : <TextPanel {...props} />
    default:
      return <TextPanel {...props} />
  }
}

/** The operator switch: a row of small toggles, shown when there is more than one operator. */
function ModeSwitch({ modes, mode, onPick, name = modeWord }: { modes: Mode[]; mode: Mode; onPick: (mode: Mode) => void; name?: (mode: Mode) => string }) {
  const shown = modes.filter((candidate) => candidate !== 'empty' && candidate !== 'present')
  if (shown.length < 2) return null
  return (
    <div role="group" aria-label={t('filter.condition_label')} data-mode-switch className="flex flex-wrap gap-1">
      {shown.map((candidate) => (
        <button
          key={candidate}
          type="button"
          aria-pressed={candidate === mode}
          onClick={() => onPick(candidate)}
          className={cn(
            'min-h-6 rounded-md border px-2 py-0.5 text-xs outline-none focus-visible:ring-2 focus-visible:ring-ring',
            candidate === mode ? 'border-brand bg-brand-soft font-medium text-foreground' : 'border-input text-muted-foreground hover:bg-muted hover:text-foreground',
          )}
        >
          {name(candidate)}
        </button>
      ))}
    </div>
  )
}

/** "Is empty" and "Is not empty", at the bottom of a nullable field's panel. */
function EmptyRows({ field, conditions, update, host }: { field: JsonSchema; conditions: Condition[]; update: PanelProps['update']; host: PanelHost }) {
  if (!emptiable(field)) return null
  const name = nameOf(field)
  const current = conditions.find((condition) => condition.op === 'null')?.value
  const pick = (value: 'true' | 'false') => {
    update(() => [{ field: name, op: 'null', value }])
    host.done()
  }
  return (
    <div className="border-t pt-1">
      {(['true', 'false'] as const).map((value) => (
        <button key={value} type="button" data-panel-row aria-pressed={current === value} onClick={() => pick(value)} className={rowClass(host.phone)}>
          <span className="min-w-0 flex-1 truncate">{value === 'true' ? t('filter.row_empty') : t('filter.row_present')}</span>
          {current === value && <Check aria-hidden className="size-4 text-brand" />}
        </button>
      ))}
    </div>
  )
}

type Option = { value: string; label: string; description?: string }

/** A search box over a panel's choices; Backspace when it is empty goes back a level. */
function SearchBox({ value, onChange, label }: { value: string; onChange: (value: string) => void; label?: string }) {
  return (
    <Input
      type="search"
      data-autofocus
      data-panel-search
      aria-label={label ?? t('filter.search_options')}
      placeholder={t('shell.search_ellipsis')}
      value={value}
      onChange={(event) => onChange(event.target.value)}
      onClear={() => onChange('')}
      className="h-8 px-2"
    />
  )
}

/** Choices as checkboxes (several values) or single-choice rows (one value, which finishes the panel). */
function ChoiceList({ options, picked, multiple, onPick, phone, busy }: { options: Option[]; picked: string[]; multiple: boolean; onPick: (value: string, checked: boolean) => void; phone: boolean; busy?: boolean }) {
  return (
    <div role="group" aria-busy={busy || undefined} className="card-scroll -mx-1 max-h-64">
      {options.map((option) =>
        multiple ? (
          <label key={option.value} title={option.description} className={cn(rowClass(phone), 'cursor-pointer has-focus-visible:bg-muted has-focus-visible:ring-2 has-focus-visible:ring-ring has-focus-visible:ring-inset')}>
            <Checkbox data-panel-row checked={picked.includes(option.value)} onChange={(event) => onPick(option.value, event.target.checked)} />
            <span className="min-w-0 flex-1 truncate">{option.label}</span>
          </label>
        ) : (
          <button key={option.value} type="button" data-panel-row title={option.description} aria-pressed={picked.includes(option.value)} onClick={() => onPick(option.value, true)} className={rowClass(phone)}>
            <span className="min-w-0 flex-1 truncate">{option.label}</span>
            {picked.includes(option.value) && <Check aria-hidden className="size-4 text-brand" />}
          </button>
        ),
      )}
    </div>
  )
}

/** The choices whose label holds the search term, plus the ones picked, in their order. */
function searched(options: Option[], term: string, picked: string[]): Option[] {
  const needle = fold(term.trim())
  return needle ? options.filter((option) => picked.includes(option.value) || fold(option.label).includes(needle)) : options
}

/** Values in the choices' order; values the choices don't list keep their place at the end. */
function ordered(options: Option[], values: string[]): string[] {
  return [...options.map((option) => option.value).filter((value) => values.includes(value)), ...values.filter((value) => !options.some((option) => option.value === value))]
}

/** An enum field: a checklist written as `in` ("is" with one value), or one value as "is not". */
function EnumPanel({ field, conditions, update, host, mode: asked }: PanelProps & { field: JsonSchema }) {
  const name = nameOf(field)
  const ops = allowedOps(field)
  const options: Option[] = optionsOf(field).map((option) => ({ value: String(option.value), label: option.label, description: option.description }))
  const current = conditions.find((condition) => condition.op !== 'null')
  const picked = current ? valuesOf([current]) : []
  const [chosen, setMode] = useState<Mode>(asked === 'ne' ? 'ne' : 'in')
  // A value on screen says which operator it has; the switch decides only while there is none.
  const mode: Mode = current ? (current.op === 'ne' ? 'ne' : 'in') : chosen
  const [term, setTerm] = useState('')
  const single = mode === 'ne' || !ops.includes('in')
  const pick = (value: string, checked: boolean) => {
    if (single) {
      update(() => [mode === 'ne' ? { field: name, op: 'ne', value } : { field: name, op: 'eq', value }])
      host.done()
      return
    }
    update((latest) => {
      const had = latest.some((condition) => condition.op === 'in' || condition.op === 'eq') ? valuesOf(latest) : []
      const next = ordered(options, checked ? [...had.filter((item) => item !== value), value] : had.filter((item) => item !== value))
      return next.length ? [inCondition(name, next, ops)] : []
    })
  }
  const switchTo = (next: Mode) => {
    setMode(next)
    if (picked.length) update((latest) => switchMode(field, latest, next))
  }
  return (
    <>
      <ModeSwitch modes={modesOf(field, picked.length)} mode={mode} onPick={switchTo} />
      {options.length >= SEARCH_FROM && <SearchBox value={term} onChange={setTerm} />}
      <ChoiceList options={searched(options, term, picked)} picked={picked} multiple={!single} onPick={pick} phone={host.phone} />
      <EmptyRows field={field} conditions={conditions} update={update} host={host} />
    </>
  )
}

/** Yes · No · Any, as one segmented control. */
function YesNoAny({ value, yes, no, onPick, phone }: { value: string | undefined; yes: string; no: string; onPick: (value: 'true' | 'false' | null) => void; phone: boolean }) {
  const choices: [string | null, string][] = [['true', yes], ['false', no], [null, t('filter.any')]]
  return (
    <div role="group" aria-label={t('form.value')} data-segmented className="flex rounded-lg bg-muted p-0.5">
      {choices.map(([choice, text]) => {
        const on = choice === null ? value === undefined : value === choice
        return (
          <button
            key={choice ?? 'any'}
            type="button"
            aria-pressed={on}
            data-panel-row
            data-autofocus={on || undefined}
            onClick={() => onPick(choice as 'true' | 'false' | null)}
            className={cn('flex-1 rounded-md px-2 text-sm font-medium outline-none focus-visible:ring-2 focus-visible:ring-ring', phone ? 'min-h-11' : 'h-7', on ? 'bg-surface text-foreground shadow-xs' : 'text-muted-foreground hover:text-foreground')}
          >
            {text}
          </button>
        )
      })}
    </div>
  )
}

function BoolPanel({ field, conditions, update, host }: PanelProps & { field: JsonSchema }) {
  const name = nameOf(field)
  const value = conditions.find((condition) => condition.op === 'eq')?.value
  const pick = (choice: 'true' | 'false' | null) => {
    update(() => (choice === null ? [] : [{ field: name, op: 'eq', value: choice }]))
    host.done()
  }
  return (
    <>
      <YesNoAny value={value} yes={booleanLabel(field, true)} no={booleanLabel(field, false)} onPick={pick} phone={host.phone} />
      <EmptyRows field={field} conditions={conditions} update={update} host={host} />
    </>
  )
}

/**
 * A belongs-to or many relation: the field's `purpose=display` options, searched on the server after
 * a 200 ms pause, read through `transient` (a reply from before an identity change is dropped).
 * Several values: `in` for a belongs-to, `has` / `has_none` for a many.
 */
function RelationPanel({ resource, field, conditions, update, labels, host, term: initial, mode: asked }: PanelProps & { field: JsonSchema }) {
  const name = nameOf(field)
  const many = kindOf(field) === 'many'
  const ops = allowedOps(field)
  const [term, setTerm] = useState(initial ?? '')
  const [options, setOptions] = useState<Option[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  const current = conditions.find((condition) => condition.op !== 'null')
  const picked = current ? valuesOf([current]) : []
  const [chosen, setMode] = useState<Mode>(asked === 'has_none' ? 'has_none' : many ? 'has' : 'in')
  const mode: Mode = current && many ? (current.op as Mode) : chosen
  useEffect(() => {
    const controller = new AbortController()
    const timer = setTimeout(() => {
      transient<{ data: { value: unknown; label?: unknown }[] }>(apiPath.collection(resource.slug, 'options', query({ field: name, purpose: 'display', q: term, limit: 50 })), { signal: controller.signal }).then(
        (reply) => {
          const loaded = reply.data.map((option) => ({ value: display(option.value), label: display(option.label ?? option.value) }))
          for (const option of loaded) rememberTitle(resource.slug, name, option.value, option.label)
          setOptions(loaded)
          setError(null)
        },
        (reason: Error) => setError(reason.message),
      )
    }, 200)
    return () => {
      clearTimeout(timer)
      controller.abort()
    }
  }, [resource.slug, name, term])
  // The picked values first (their titles from the list), then what the search found.
  const shown: Option[] = [
    ...picked.filter((value) => !options?.some((option) => option.value === value)).map((value) => ({ value, label: relationLabel(resource.slug, name, value, labels) })),
    ...(options ?? []),
  ]
  const pick = (value: string, checked: boolean) => {
    update((latest) => {
      const had = latest.find((condition) => condition.op !== 'null') ? valuesOf(latest) : []
      const next = checked ? [...had.filter((item) => item !== value), value] : had.filter((item) => item !== value)
      if (!next.length) return []
      return many ? [{ field: name, op: mode, value: joinList(next) }] : [inCondition(name, next, ops)]
    })
  }
  const switchTo = (next: Mode) => {
    setMode(next)
    if (picked.length) update((latest) => switchMode(field, latest, next))
  }
  return (
    <>
      {many && <ModeSwitch modes={modesOf(field)} mode={mode} onPick={switchTo} />}
      <SearchBox value={term} onChange={setTerm} label={t('filter.search_options')} />
      <ChoiceList options={shown} picked={picked} multiple onPick={pick} phone={host.phone} busy={options === null && !error} />
      {options !== null && shown.length === 0 && <p className="px-1 text-sm text-muted-foreground">{t('filter.no_options')}</p>}
      {error && <p role="alert" className="px-1 text-xs text-critical">{error}</p>}
      <EmptyRows field={field} conditions={conditions} update={update} host={host} />
    </>
  )
}

/**
 * A typed value's lifecycle: `commit` applies it (Enter, blur, Tab, the panel closing), never while
 * typing, and never after the panel closed with Escape. Applying the same text twice is a no-op.
 */
function useCommit(host: PanelHost, commit: () => boolean) {
  const latest = useRef(commit)
  latest.current = commit
  const run = () => (host.alive.current ? latest.current() : false)
  host.flush.current = run
  useEffect(() => () => {
    if (host.flush.current === run) host.flush.current = null
  })
  return {
    run,
    onKeyDown: (event: KeyboardEvent<HTMLInputElement>) => {
      if (event.key !== 'Enter') return
      event.preventDefault()
      if (run()) host.done()
    },
    onBlur: () => {
      run()
    },
  }
}

/** A number: one input that reads `5`, `>1`, `>=1`, `<5`, `<=5`, `!=5` or `1..5`, with its reading below. */
function NumberPanel({ field, conditions, update, host }: PanelProps & { field: JsonSchema }) {
  const name = nameOf(field)
  const label = labelOf(field)
  const ops = allowedOps(field)
  const integer = field['x-admin']?.kind === 'integer' || field.type === 'integer' || (Array.isArray(field.type) && field.type.includes('integer'))
  // An amount is typed in the currency's major unit; the condition keeps the stored one.
  const minor = minorCurrency(field)
  const [text, setText] = useState(() => numberText(conditions.filter((condition) => condition.op !== 'null'), minor))
  const [tried, setTried] = useState(false)
  const parsed = parseNumber(text, { integer, allowed: ops, label, minor })
  const helpId = useId()
  const commit = useCommit(host, () => {
    const reading = parseNumber(text, { integer, allowed: ops, label, minor })
    if (reading.error !== undefined) {
      setTried(true)
      return false
    }
    update(() => reading.conditions.map((condition) => ({ field: name, ...condition })))
    return true
  })
  const shown = parsed.error !== undefined ? (tried ? parsed.error : t('filter.shorthand_help')) : parsed.conditions.length ? numberPreview(label, parsed.conditions, minor) : t('filter.shorthand_help')
  return (
    <>
      <Input
        aria-label={label}
        aria-describedby={helpId}
        aria-invalid={(tried && parsed.error !== undefined) || undefined}
        inputMode="text"
        autoComplete="off"
        placeholder=">1, 1..5"
        value={text}
        onChange={(event) => setText(event.target.value)}
        onKeyDown={commit.onKeyDown}
        onBlur={commit.onBlur}
      />
      <p id={helpId} aria-live="polite" data-number-preview className={cn('min-h-4 px-0.5 text-xs', tried && parsed.error !== undefined ? 'text-critical' : 'text-muted-foreground')}>{shown}</p>
      <EmptyRows field={field} conditions={conditions} update={update} host={host} />
    </>
  )
}

/** Text: `"quoted"` is an exact match, anything else "contains"; a via field compares exactly. */
function TextPanel({ field, conditions, update, host, mode: asked }: PanelProps & { field: JsonSchema }) {
  const name = nameOf(field)
  const ops = allowedOps(field)
  const modes: Mode[] = modesOf(field).filter((mode) => mode === 'contains' || mode === 'eq')
  const current = conditions.find((condition) => condition.op === 'eq' || condition.op === 'contains')
  const [mode, setMode] = useState<Mode>((current?.op as Mode | undefined) ?? (asked && modes.includes(asked) ? asked : modes.includes('contains') ? 'contains' : 'eq'))
  const [text, setText] = useState(current?.value ?? '')
  const commitWith = (as: Mode) => {
    const next = parseText(text, as, ops)
    update(() => next.map((condition) => ({ field: name, ...condition })))
    return true
  }
  const commit = useCommit(host, () => commitWith(mode))
  const kind = kindOf(field)
  return (
    <>
      <ModeSwitch modes={modes} mode={mode} onPick={(next) => {
        setMode(next)
        if (text.trim()) commitWith(next)
      }} />
      <Input
        aria-label={t('form.value')}
        autoComplete="off"
        placeholder={kind === 'time' ? t('filter.time_placeholder') : undefined}
        value={text}
        onChange={(event) => setText(event.target.value)}
        onKeyDown={commit.onKeyDown}
        onBlur={commit.onBlur}
      />
      {modes.length > 1 && <p className="px-0.5 text-xs text-muted-foreground">{t('filter.text_help')}</p>}
      <EmptyRows field={field} conditions={conditions} update={update} host={host} />
    </>
  )
}

const EXACT = ['gt', 'gte', 'lt', 'lte'] as const
const exactName: Record<(typeof EXACT)[number], () => string> = {
  gt: () => t('filter.op_later_exact'), gte: () => t('filter.op_at_or_after_exact'), lt: () => t('filter.op_earlier_exact'), lte: () => t('filter.op_at_or_before_exact'),
}
const lower = (op: string) => op === 'gt' || op === 'gte'

/**
 * A date, an instant or a time of day. With `within`, the panel opens on its presets (a preset
 * applies and closes) and a custom range; the switch also offers a day (`on`), `before`, `after`,
 * `between`, and on an instant field its exact bounds. A typed day applies on Enter, blur or close.
 */
function DatePanel({ field, conditions, update, host, mode: asked }: PanelProps & { field: JsonSchema }) {
  const name = nameOf(field)
  const kind = kindOf(field)
  const ops = allowedOps(field)
  const modes = dateModes(field)
  const reading = readDate(field, conditions)
  const [mode, setMode] = useState<Mode>(() => (asked && modes.includes(asked) ? asked : reading && modes.includes(reading.mode) ? reading.mode : modes[0]))
  const [custom, setCustom] = useState(false)
  const [from, setFrom] = useState(reading?.from ?? '')
  const [to, setTo] = useState(reading?.to ?? '')
  const firstExact = conditions.find((condition) => (EXACT as readonly string[]).includes(condition.op))
  const exactOps = EXACT.filter((op) => ops.includes(op))
  const [exactOp, setExactOp] = useState<string>(firstExact?.op ?? exactOps[0] ?? 'gte')
  const [exactValue, setExactValue] = useState(firstExact?.value ?? '')
  const valid = (text: string) => (kind === 'time' ? text.trim() !== '' : isDay(text))
  const ranged = mode === 'between' || (mode === 'within' && custom)

  const draft = (): Condition[] | null => {
    if (mode === 'exact') {
      if (!exactValue.trim()) return null
      // The other side's bounds stay: editing one end of an exact range keeps the other.
      const others = conditions.filter((condition) => condition !== firstExact && (EXACT as readonly string[]).includes(condition.op) && lower(condition.op) !== lower(exactOp))
      return [{ field: name, op: exactOp, value: exactValue.trim() }, ...others]
    }
    if (mode === 'within' && !custom) return null
    if (!valid(from)) return null
    if (ranged) return valid(to) ? dateConditions(field, 'between', from, to) : null
    return dateConditions(field, mode, from)
  }
  const commit = useCommit(host, () => {
    const next = draft()
    if (!next) return false
    update(() => next)
    return true
  })
  const switchTo = (next: Mode) => {
    setMode(next)
    setCustom(false)
    const kept = switchMode(field, conditions, next)
    if (kept && reading?.mode !== next) update(() => kept)
  }
  const preset = (token: string) => {
    update(() => [{ field: name, op: 'within', value: token }])
    host.done()
  }
  const inputType = kind === 'time' ? 'text' : 'date'
  const dateInput = (value: string, set: (value: string) => void, label: string, focus = false) => (
    <Input
      type={inputType}
      aria-label={label}
      data-autofocus={focus || undefined}
      placeholder={kind === 'time' ? t('filter.time_placeholder') : undefined}
      value={value}
      onChange={(event) => set(event.target.value)}
      onKeyDown={commit.onKeyDown}
      onBlur={commit.onBlur}
      className="h-8 px-2"
    />
  )
  const token = reading?.mode === 'within' ? reading.token : undefined
  const presets: string[] = [...PRESETS, ...(token && !(PRESETS as readonly string[]).includes(token) ? [token] : [])]
  return (
    <>
      <ModeSwitch modes={modes} mode={mode} onPick={switchTo} />
      {mode === 'within' && (
        <div className="-mx-1">
          {presets.map((candidate) => (
            <button key={candidate} type="button" data-panel-row aria-pressed={candidate === token} data-autofocus={candidate === token || (!token && candidate === presets[0]) || undefined} onClick={() => preset(candidate)} className={rowClass(host.phone)}>
              <span className="min-w-0 flex-1 truncate">{presetLabel(candidate)}</span>
              {candidate === token && <Check aria-hidden className="size-4 text-brand" />}
            </button>
          ))}
          {ops.includes('gte') && (
            <button type="button" data-panel-row aria-expanded={custom} onClick={() => setCustom((open) => !open)} className={rowClass(host.phone)}>
              <span className="min-w-0 flex-1 truncate">{t('filter.custom_range')}</span>
            </button>
          )}
        </div>
      )}
      {(mode !== 'within' || custom) && mode !== 'exact' && (
        <div className={cn('grid gap-2', ranged && 'grid-cols-2')}>
          {dateInput(from, setFrom, ranged ? t('filter.range_from') : t('form.value'), true)}
          {ranged && dateInput(to, setTo, t('filter.range_to'))}
        </div>
      )}
      {mode === 'exact' && (
        <div className="grid gap-2">
          <select aria-label={t('filter.condition_label')} value={exactOp} onChange={(event) => setExactOp(event.target.value)} className="h-8 rounded-md border border-input bg-surface px-2 text-sm">
            {exactOps.map((op) => <option key={op} value={op}>{exactName[op]()}</option>)}
          </select>
          <Input aria-label={t('form.value')} data-autofocus autoComplete="off" placeholder={t('filter.exact_placeholder')} value={exactValue} onChange={(event) => setExactValue(event.target.value)} onKeyDown={commit.onKeyDown} onBlur={commit.onBlur} className="h-8 px-2" />
        </div>
      )}
      <EmptyRows field={field} conditions={conditions} update={update} host={host} />
    </>
  )
}

/** A named filter: Yes / No / Any, its choices (from the manifest or a provider), or a typed value. */
function NamedPanel({ resource, filter, conditions, update, host }: PanelProps & { filter: NamedFilter }) {
  const schema = filter.input_schema
  const name = filter.name
  const list = schema.type === 'array'
  const value = conditions[0]?.value ?? ''
  const dynamic = filter.options === 'dynamic'
  const provided = useProvided(dynamic ? filterOptionsKey(resource.slug, name) : null, dynamic ? filterOptionsUrl(resource.slug, name) : null)
  const [term, setTerm] = useState('')
  const set = (next: string) => update(() => (next === '' ? [] : [{ field: name, op: '', value: next }]))
  const help: ReactNode = filter.help ? <p className="text-xs text-muted-foreground">{filter.help}</p> : null

  if (schema.type === 'boolean') {
    return (
      <>
        {help}
        <YesNoAny value={value === '' ? undefined : value === 'true' || value === '1' ? 'true' : 'false'} yes={booleanLabel(schema, true)} no={booleanLabel(schema, false)} onPick={(choice) => {
          set(choice ?? '')
          host.done()
        }} phone={host.phone} />
      </>
    )
  }
  const choices: Option[] = dynamic ? (provided.choices ?? []).map((choice) => ({ value: String(choice.value), label: choice.label })) : staticChoices(filter)
  if (choices.length || dynamic) {
    const picked = value === '' ? [] : list ? splitList(value) : [value]
    // A value the provider doesn't offer (or not yet) stays listed, for the server to judge.
    const all = [...choices, ...picked.filter((item) => !choices.some((choice) => choice.value === item)).map((item) => ({ value: item, label: item }))]
    const pick = (item: string, checked: boolean) => {
      if (!list) {
        set(item)
        host.done()
        return
      }
      update((latest) => {
        const had = latest[0]?.value ? splitList(latest[0].value) : []
        const next = ordered(all, checked ? [...had.filter((entry) => entry !== item), item] : had.filter((entry) => entry !== item))
        return next.length ? [{ field: name, op: '', value: joinList(next) }] : []
      })
    }
    return (
      <>
        {help}
        {all.length >= SEARCH_FROM && <SearchBox value={term} onChange={setTerm} />}
        {dynamic && provided.error && <p role="alert" className="text-sm text-critical">{t('form.choices_failed')}</p>}
        <ChoiceList options={searched(all, term, picked)} picked={picked} multiple={list} onPick={pick} phone={host.phone} busy={dynamic && !provided.choices && !provided.error} />
      </>
    )
  }
  return <NamedInput key={value} filter={filter} value={value} set={set} host={host} help={help} />
}

/** A named filter's typed value; a list's items are split on commas (a comma inside one is `\,`). */
function NamedInput({ filter, value, set, host, help }: { filter: NamedFilter; value: string; set: (value: string) => void; host: PanelHost; help: ReactNode }) {
  const schema = filter.input_schema
  const list = schema.type === 'array'
  // A typed list stays as typed (a trailing comma too); its items are read when it applies.
  const [text, setText] = useState(() => (list && value ? splitList(value).map((item) => joinList([item])).join(', ') : value))
  const commit = useCommit(host, () => {
    const next = list ? joinList(splitList(text).map((item) => item.trim()).filter(Boolean)) : text.trim()
    set(next)
    return true
  })
  const inputType = schema.format === 'date' ? 'date' : 'text'
  return (
    <>
      {help}
      <Input
        aria-label={t('form.value')}
        type={inputType}
        inputMode={schema.type === 'integer' || schema.type === 'number' ? 'decimal' : undefined}
        autoComplete="off"
        placeholder={list ? t('filter.list_placeholder') : undefined}
        value={text}
        onChange={(event) => setText(event.target.value)}
        onKeyDown={commit.onKeyDown}
        onBlur={commit.onBlur}
      />
    </>
  )
}

/** The words a mode's switch shows for `field` (a number's names; every other kind's own words). */
export function modeName(field: JsonSchema | undefined, mode: Mode, count = 1): string {
  return field && kindOf(field) === 'number' ? numberModeName(mode) : modeWord(mode, count)
}
