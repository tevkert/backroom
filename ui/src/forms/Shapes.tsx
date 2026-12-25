import { X } from 'lucide-react'
import { type ReactNode, useContext, useState } from 'react'
import type { JsonSchema, Labels } from '../api/types'
import { Chips } from '../components/Value'
import { Button, Checkbox, Input, KeepReadable } from '../components/ui'
import { cn, display, humanLabel, optionLabel } from '../lib/utils'
import { moved, REORDER_ITEM, useReorder } from './Reorder'
import { t } from '../i18n'

/** A place inside a field's value (`[3, "sku"]`), and a problem there. */
export type Path = (string | number)[]
export interface Problem {
  path: Path
  message: string
}

/**
 * Renders one leaf (a struct's property, a repeater item's property, an inline row's column) with the
 * form's own controls; `resource` is the inline rows' own, for their pickers.
 */
export type Leaf = (name: string, schema: JsonSchema, value: unknown, onChange: (value: unknown) => void, problems: Problem[], disabled: boolean, row?: LeafRow) => ReactNode

/** The inline row a leaf belongs to: its resource, its labels by column, and its key once it is stored. */
export interface LeafRow {
  resource: string
  labels?: Labels
  id?: string
}

export const shapeOf = (schema?: JsonSchema) => {
  const kind = schema?.['x-admin']?.kind
  return kind === 'tags' || kind === 'multi_select' || kind === 'key_value' || kind === 'struct' || kind === 'repeater' ? kind : undefined
}

const canBeNull = (schema: JsonSchema) => [schema.type].flat().includes('null')
export const leafProblems = (problems: Problem[], key: string | number) => problems.filter((problem) => problem.path[0] === key).map((problem) => ({ ...problem, path: problem.path.slice(1) }))

/** A new struct or repeater item: each leaf's `default`, `false` for a non-null boolean, nothing else. */
export function fresh(schema: JsonSchema): Record<string, unknown> {
  const out: Record<string, unknown> = {}
  for (const [name, leaf] of Object.entries(schema.properties ?? {})) {
    if (leaf.default !== undefined) out[name] = leaf.default
    else if (leaf.type === 'boolean') out[name] = false
  }
  return out
}

interface EditorProps {
  schema: JsonSchema
  value: unknown
  disabled: boolean
  problems: Problem[]
  leaf: Leaf
  onChange: (value: unknown) => void
  /** The field's problems by current path, after an editor moved or cleared some. */
  onProblems?: (problems: Problem[]) => void
}

/** The editor of a shaped field, with "Clear" (`null`) on a nullable one. */
export function ShapeEditor(props: EditorProps) {
  const { schema, value, disabled, onChange } = props
  const kind = shapeOf(schema)
  const clear = canBeNull(schema) && !disabled && value !== null && value !== undefined && (
    // Clear drops the field's nested errors too, so the summary and badges let go of them.
    <Button size="sm" variant="ghost" onClick={() => { props.onProblems?.([]); onChange(null) }}>{t('form.clear')}</Button>
  )
  if (kind === 'struct' && (value === null || value === undefined)) {
    return (
      <span className="flex items-center gap-2 text-sm text-muted-foreground">
        {t('form.not_set')}
        {!disabled && <Button size="sm" variant="outline" onClick={() => onChange(fresh(schema))}>{t('form.add')}</Button>}
      </span>
    )
  }
  const Editor = kind === 'tags' ? Tags : kind === 'multi_select' ? MultiSelect : kind === 'key_value' ? KeyValue : kind === 'struct' ? Struct : Repeater
  return (
    <div className="space-y-1.5">
      <Editor {...props} />
      {clear}
    </div>
  )
}

/**
 * A whole-number tag: `-?digits`, a safe integer, within the item's bounds; the
 * number, or the inline message.
 */
function wholeNumber(token: string, items: JsonSchema): number | string {
  const number = Number(token)
  const { minimum: min, maximum: max } = items
  if (/^-?\d+$/.test(token) && Number.isSafeInteger(number) && (min === undefined || number >= min) && (max === undefined || number <= max)) return number
  return min !== undefined && max !== undefined ? t('form.whole_number_between', { min, max }) : t('form.whole_number')
}

function Tags({ schema, value, disabled, problems, onChange }: EditorProps) {
  const [text, setText] = useState('')
  const [refused, setRefused] = useState<string | null>(null)
  const list = Array.isArray(value) ? (value as unknown[]) : []
  const integer = [schema.items?.type].flat().includes('integer')
  const full = schema.maxItems !== undefined && list.length >= schema.maxItems
  const reorder = useReorder({ count: list.length, move: (from, to) => onChange(moved(list, from, to)), name: (index) => display(list[index]), axis: 'x' })
  // Kept readable (a session that can't write): the chips show the tags, and there is no box to
  // add one; an empty list keeps an empty, read-only box so the field still reads as empty.
  const readable = useContext(KeepReadable) && Boolean(disabled)
  const add = () => {
    if (disabled) return
    const token = text.trim()
    if (!token) {
      setRefused(null)
      setText('')
      return
    }
    const tag = integer ? wholeNumber(token, schema.items ?? {}) : token
    if (integer && typeof tag === 'string') {
      // Kept in the input, to fix.
      setRefused(tag)
      return
    }
    // Deduplicated by the typed value (`42` once, whether typed or stored).
    if (!list.some((item) => item === tag)) onChange([...list, tag])
    setRefused(null)
    setText('')
  }
  return (
    <div className="space-y-1">
      {list.length > 0 && <Chips keys={list} wrap reorder={disabled ? undefined : reorder} onRemove={disabled ? undefined : (_, index) => onChange(list.filter((__, at) => at !== index))} />}
      {!(readable && list.length > 0) && <Input
        disabled={disabled || full}
        placeholder={readable ? undefined : full ? t('form.at_most_items', { count: schema.maxItems ?? 0 }) : t('form.add_tag')}
        value={text}
        onChange={(event) => {
          if (disabled) return
          setText(event.target.value)
          setRefused(null)
        }}
        onBlur={add}
        onKeyDown={(event) => {
          if (disabled) return
          if (event.key === 'Enter' || event.key === ',' || (event.key === 'Tab' && text.trim())) {
            event.preventDefault()
            add()
          } else if (event.key === 'Backspace' && !text && list.length) onChange(list.slice(0, -1))
        }}
      />}
      {refused && <p className="text-xs font-medium text-critical">{refused}</p>}
      <Problems problems={problems} />
    </div>
  )
}

function MultiSelect({ schema, value, disabled, onChange }: EditorProps) {
  const items = schema.items ?? {}
  const list = Array.isArray(value) ? value : []
  const options = (items.enum ?? []).filter((option) => option !== null)
  const full = schema.maxItems !== undefined && list.length >= schema.maxItems
  return (
    <div className={cn('flex flex-wrap gap-x-4 gap-y-1.5', options.length > 8 && 'max-h-48 flex-col flex-nowrap overflow-y-auto')}>
      {options.map((option) => {
        const checked = list.includes(option)
        return (
          <label key={String(option)} className="flex items-center gap-1.5 text-sm">
            <Checkbox
              disabled={disabled || (full && !checked)}
              checked={checked}
              // In the field's option order, whatever order they were checked in.
              onChange={(event) => onChange(options.filter((candidate) => (candidate === option ? event.target.checked : list.includes(candidate))))}
            />
            {optionLabel(items, option)}
          </label>
        )
      })}
    </div>
  )
}

/** Rows of key and value; the client refuses empty, padded and duplicate keys (an object can't hold them). */
function KeyValue({ schema, value, disabled, problems, onChange }: EditorProps) {
  const leaf = (schema as { additionalProperties?: JsonSchema }).additionalProperties ?? {}
  const types = [leaf.type].flat()
  const integer = types.includes('integer')
  const numeric = integer || types.includes('number')
  // A map of booleans (feature flags): a switch per row.
  const boolean = types.includes('boolean')
  const [rows, setRows] = useState<[string, string][]>(() => Object.entries(value && typeof value === 'object' ? value : {}).map(([key, item]) => [key, item === null || item === undefined ? '' : String(item)]))
  // Clear (the value becomes `null`) drops the rows, and with them their errors.
  const [cleared, setCleared] = useState(value === null)
  if ((value === null) !== cleared) {
    setCleared(value === null)
    if (value === null && rows.length) setRows([])
  }
  const problemOf = (list: [string, string][], key: string, index: number) =>
    key === '' || key.trim() !== key ? t('form.key_blank') : list.findIndex(([other]) => other === key) !== index ? t('form.key_duplicate') : null
  const update = (next: [string, string][]) => {
    setRows(next)
    // The value only changes when every key is sound, so a duplicate never collapses two rows.
    if (next.every(([key], index) => !problemOf(next, key, index))) {
      onChange(Object.fromEntries(next.map(([key, item]) => [key, boolean ? item === 'true' : numeric && item !== '' && !Number.isNaN(Number(item)) ? Number(item) : item])))
    } else onChange(INVALID_ROWS)
  }
  return (
    <div className="space-y-1.5">
      {rows.map(([key, item], index) => {
        const message = problemOf(rows, key, index) ?? leafProblems(problems, key)[0]?.message
        return (
          <div key={index} data-path={key} className="space-y-0.5">
            <div className="flex gap-2">
              <Input aria-label={t('form.key')} disabled={disabled} value={key} onChange={(event) => update(rows.map((row, at) => (at === index ? [event.target.value, row[1]] : row)))} />
              {boolean ? (
                <label className="flex shrink-0 items-center px-2">
                  <Checkbox role="switch" aria-label={t('form.value')} disabled={disabled} checked={item === 'true'} onChange={(event) => update(rows.map((row, at) => (at === index ? [row[0], String(event.target.checked)] : row)))} />
                </label>
              ) : (
                <Input aria-label={t('form.value')} type={numeric ? 'number' : undefined} step={numeric ? (integer ? 1 : 'any') : undefined} disabled={disabled} value={item} onChange={(event) => update(rows.map((row, at) => (at === index ? [row[0], event.target.value] : row)))} />
              )}
              {!disabled && <Button size="icon" variant="ghost" aria-label={t('form.remove_row')} onClick={() => update(rows.filter((_, at) => at !== index))}><X /></Button>}
            </div>
            {message && <span className="block text-xs font-medium text-critical">{message}</span>}
          </div>
        )
      })}
      {!disabled && <Button size="sm" variant="outline" onClick={() => update([...rows, ['', boolean ? 'false' : '']])}>{t('form.add_row')}</Button>}
    </div>
  )
}

/** A key-value value the form must not send: a row's key is empty, padded or duplicated. */
export const INVALID_ROWS = Symbol('invalid rows')

function Struct({ schema, value, disabled, problems, leaf, onChange }: EditorProps) {
  const object = (value ?? {}) as Record<string, unknown>
  return (
    <fieldset className="grid gap-3 rounded-md border p-3 sm:grid-cols-2">
      {Object.entries(schema.properties ?? {}).map(([name, property]) =>
        leaf(name, property, object[name], (next) => onChange({ ...object, [name]: next }), leafProblems(problems, name), disabled),
      )}
    </fieldset>
  )
}

let nextId = 0

/**
 * Client ids kept beside a list's items (never sent), and the items' errors by id: a response's item
 * errors are attached to the ids, so moving an item moves its errors and editing it clears them.
 */
export function useItems(length: number, problems: Problem[], onProblems?: (problems: Problem[]) => void) {
  const [ids, setIds] = useState<number[]>([])
  const [errors, setErrors] = useState<{ from: Problem[]; byId: Map<number, Problem[]> }>({ from: [], byId: new Map() })
  // The ids follow the value: rebuilt when it is replaced from outside (the form's `initial`, a Reload).
  const own = ids.length === length ? ids : Array.from({ length }, () => ++nextId)
  if (own !== ids) setIds(own)
  if (errors.from !== problems) setErrors({ from: problems, byId: new Map(own.map((id, index) => [id, leafProblems(problems, index)])) })
  /** The problems by the items' current places, for the form's summary, badges and focus. */
  const report = (nextIds: number[], byId: Map<number, Problem[]>) =>
    onProblems?.(nextIds.flatMap((id, index) => (byId.get(id) ?? []).map((problem) => ({ ...problem, path: [index, ...problem.path] }))))
  return {
    ids: own,
    of: (id: number) => errors.byId.get(id) ?? [],
    /** The items are now `nextIds` (moved, added or removed). */
    set: (nextIds: number[]) => {
      setIds(nextIds)
      report(nextIds, errors.byId)
    },
    /** The item `id` was edited: its errors go. */
    clear: (id: number) => {
      const byId = new Map(errors.byId).set(id, [])
      setErrors((current) => ({ ...current, byId }))
      report(own, byId)
    },
    next: () => ++nextId,
  }
}

/** Items as fieldsets "#n" with a move handle and remove. */
function Repeater({ schema, value, disabled, problems, leaf, onChange, onProblems }: EditorProps) {
  const list = Array.isArray(value) ? (value as Record<string, unknown>[]) : []
  const items = useItems(list.length, problems, onProblems)
  const own = items.ids
  const props = schema.items ?? {}
  const full = schema.maxItems !== undefined && list.length >= schema.maxItems
  const set = (nextList: Record<string, unknown>[], nextIds: number[]) => {
    items.set(nextIds)
    onChange(nextList)
  }
  const reorder = useReorder({ count: list.length, move: (from, to) => set(moved(list, from, to), moved(own, from, to)), name: (index) => `#${index + 1}` })
  return (
    <div className="space-y-2">
      {list.map((item, index) => {
        const id = own[index]
        return (
          <fieldset key={id} data-path={index} {...reorder.item(index)} className={cn('rounded-md border p-3', REORDER_ITEM)}>
            <legend className="flex w-full items-center gap-1 px-1 text-xs font-medium text-muted-foreground">
              #{index + 1}
              {!disabled && (
                <span className="ml-auto flex gap-0.5">
                  {reorder.handle(index, String(id))}
                  <Button size="icon" variant="ghost" aria-label={t('form.remove_item')} onClick={() => set(list.filter((_, at) => at !== index), own.filter((_, at) => at !== index))}><X /></Button>
                </span>
              )}
            </legend>
            <div className="grid gap-3 sm:grid-cols-2">
              {Object.entries(props.properties ?? {}).map(([name, property]) =>
                leaf(name, property, item[name], (next) => {
                  items.clear(id)
                  onChange(list.map((entry, at) => (at === index ? { ...entry, [name]: next } : entry)))
                }, leafProblems(items.of(id), name), disabled),
              )}
            </div>
            <Problems problems={items.of(id).filter((problem) => problem.path.length === 0)} />
          </fieldset>
        )
      })}
      {!disabled && !full && <Button size="sm" variant="outline" onClick={() => set([...list, fresh(props)], [...own, items.next()])}>{t('form.add_item')}</Button>}
    </div>
  )
}

export function Problems({ problems }: { problems: Problem[] }) {
  return problems.length ? <span className="block text-xs font-medium text-critical">{problems.map((problem) => problem.message).join(' ')}</span> : null
}

/** A shaped value on an index row (`full` false) or the detail page. */
export function ShapeValue({ schema, value, full }: { schema: JsonSchema; value: unknown; full: boolean }) {
  const kind = shapeOf(schema)
  if (kind === 'tags' || kind === 'multi_select') {
    const items = schema.items ?? {}
    const list = Array.isArray(value) ? value : []
    return <Chips keys={list} labels={Object.fromEntries(list.map((item) => [String(item), kind === 'tags' ? item : optionLabel(items, item)]))} wrap={full} />
  }
  if (kind === 'struct') {
    const object = value as Record<string, unknown>
    const entries = Object.entries(schema.properties ?? {})
    if (!full) {
      // The first text property with a value (a nullable one too).
      const first = entries.find(([name, leaf]) => [leaf.type].flat().includes('string') && typeof object[name] === 'string' && object[name] !== '')
      return <span>{first ? String(object[first[0]]) : '—'}</span>
    }
    return <Pairs rows={entries.map(([name, leaf]) => [leaf.title ?? humanLabel(name), object[name]])} />
  }
  if (kind === 'repeater') {
    const list = Array.isArray(value) ? (value as Record<string, unknown>[]) : []
    if (!full) return <span>{t('form.items', { count: list.length })}</span>
    const columns = Object.entries(schema.items?.properties ?? {})
    const shown = columns.slice(0, 6)
    return (
      <div className="overflow-x-auto">
        <table className="w-full text-left text-xs">
          <thead><tr>{shown.map(([name, leaf]) => <th key={name} className="px-2 py-1 font-medium text-muted-foreground">{leaf.title ?? humanLabel(name)}</th>)}{columns.length > 6 && <th>…</th>}</tr></thead>
          <tbody>{list.map((item, index) => <tr key={index} className="border-t">{shown.map(([name]) => <td key={name} className="px-2 py-1">{text(item[name])}</td>)}</tr>)}</tbody>
        </table>
      </div>
    )
  }
  const object = (value ?? {}) as Record<string, unknown>
  const keys = Object.keys(object).sort()
  if (!full) return <span>{t('form.entries', { count: keys.length })}</span>
  // Sorted by key: database JSON types don't keep key order.
  return <Pairs rows={keys.map((key) => [key, object[key]])} />
}

const text = (value: unknown) => (value === null || value === undefined || value === '' ? '—' : typeof value === 'object' ? JSON.stringify(value) : String(value))

function Pairs({ rows }: { rows: [string, unknown][] }) {
  return (
    <dl className="grid grid-cols-[max-content_minmax(0,1fr)] gap-x-4 gap-y-1">
      {rows.map(([key, value]) => (
        <div key={key} className="contents">
          <dt className="text-muted-foreground">{key}</dt>
          <dd className="break-words">{Array.isArray(value) ? value.join(', ') || '—' : typeof value === 'boolean' ? t(value ? 'record.yes' : 'record.no') : text(value)}</dd>
        </div>
      ))}
    </dl>
  )
}
