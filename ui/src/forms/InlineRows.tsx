import { X } from 'lucide-react'
import type { InlineRows as Rows, JsonSchema, Row } from '../api/types'
import { exactJson } from '../api/client'
import { Button } from '../components/ui'
import { Value } from '../components/Value'
import { useResource } from '../lib/resources'
import { cn, display, humanLabel } from '../lib/utils'
import { Link } from '../router'
import { t, T } from '../i18n'
import { moved, REORDER_ITEM, useReorder } from './Reorder'
import { fresh, type Leaf, leafProblems, type Problem, Problems, useItems } from './Shapes'
import { spaPath } from '../api/paths'

const GRID = ['', 'sm:grid-cols-1', 'sm:grid-cols-2', 'sm:grid-cols-3', 'sm:grid-cols-4']

/** An inline field's columns: the row schema's properties, without the key the body sends as `id`. */
const columnsOf = (schema: JsonSchema) => Object.entries(schema.properties?.rows?.items?.properties ?? {}).filter(([name]) => name !== 'id' && name !== schema['x-admin']?.inline?.key)

/** "Edit these on the Lines page.", linking to the child list (filtered to this record's rows when the viewer may). */
export function LockedNote({ schema, parent }: { schema: JsonSchema; parent?: unknown }) {
  const hints = schema['x-admin']!.inline!
  const child = useResource(hints.resource)
  // Filtered only for a viewer who may filter by the foreign key (the hints name it then).
  const to = spaPath.list(hints.resource, parent === undefined || hints.foreign_key === undefined ? '' : `?filter%5B${encodeURIComponent(hints.foreign_key)}%5D%5Beq%5D=${encodeURIComponent(display(parent))}`)
  return <p data-inline-locked className="text-sm text-muted-foreground"><T k="inline.locked" values={{ resource: <Link to={to} className="text-brand hover:underline">{child?.plural_label ?? hints.resource}</Link> }} /></p>
}

/**
 * The rows of a has-many child, edited with the parent: each row a card of its columns (through the
 * form's own controls), with a move handle and Remove as the actor may. A locked set is read-only.
 */
export function InlineRows({ schema, value, disabled, problems, parent, leaf, onChange, onProblems }: {
  schema: JsonSchema
  value: unknown
  disabled: boolean
  problems: Problem[]
  /** The record's key, for the locked note's link (edit only). */
  parent?: unknown
  leaf: Leaf
  onChange: (value: unknown) => void
  onProblems?: (problems: Problem[]) => void
}) {
  const hints = schema['x-admin']!.inline!
  const set = (value ?? { rows: [] }) as Rows
  const rows = set.rows
  const items = useItems(rows.length, problems, onProblems)
  const columns = columnsOf(schema)
  const editable = !disabled && !set.locked
  const update = (next: Row[], ids: number[]) => {
    items.set(ids)
    onChange({ ...set, rows: next })
  }
  const reorder = useReorder({ count: rows.length, move: (from, to) => update(moved(rows, from, to), moved(items.ids, from, to)), name: (index) => `#${index + 1}` })
  return (
    <div className="space-y-2">
      {set.locked && <LockedNote schema={schema} parent={parent} />}
      {rows.map((row, index) => {
        const id = items.ids[index]
        const kept = row[hints.key] !== undefined
        return (
          <fieldset key={id} data-path={index} {...reorder.item(index)} className={cn('min-w-0 rounded-md border p-3', REORDER_ITEM)}>
            <legend className="flex w-full items-center gap-1 px-1 text-xs font-medium text-muted-foreground">
              #{index + 1}
              {editable && (
                <span className="ml-auto flex gap-0.5">
                  {hints.reorderable && reorder.handle(index, String(id))}
                  {(!kept || hints.can_delete) && <Button size="icon" variant="ghost" aria-label={t('form.remove_row')} onClick={() => update(rows.filter((_, at) => at !== index), items.ids.filter((_, at) => at !== index))}><X /></Button>}
                </span>
              )}
            </legend>
            <div className={cn('grid gap-3', GRID[Math.min(columns.length, 4)])}>
              {columns.map(([name, column]) => {
                const writable = kept ? hints.can_update && column['x-admin']?.writable_on_update : column['x-admin']?.writable_on_create
                return leaf(name, column, row[name], (next) => {
                  items.clear(id)
                  onChange({ ...set, rows: rows.map((entry, at) => (at === index ? { ...entry, [name]: next } : entry)) })
                }, leafProblems(items.of(id), name), !editable || !writable, { resource: hints.resource, labels: set.labels, id: kept ? display(row[hints.key]) : undefined })
              })}
            </div>
            <Problems problems={items.of(id).filter((problem) => problem.path.length === 0)} />
          </fieldset>
        )
      })}
      {editable && hints.can_create && rows.length < hints.max_items && (
        <Button size="sm" variant="outline" onClick={() => update([...rows, fresh({ properties: Object.fromEntries(columns.filter(([, column]) => column['x-admin']?.writable_on_create)) })], [...items.ids, items.next()])}>{t('form.add_row')}</Button>
      )}
    </div>
  )
}

/**
 * The body for an inline field: kept rows as `id` and the columns that changed, new rows as typed,
 * and the set's `version` on edit; `undefined` when the rows and their order are as they started.
 */
export function inlineBody(schema: JsonSchema, value: unknown, base: unknown): unknown {
  const key = schema['x-admin']!.inline!.key
  const before = new Map(((base as Rows | undefined)?.rows ?? []).map((row) => [display(row[key]), row]))
  const rows = ((value as Rows | undefined)?.rows ?? []).map((row) => {
    if (row[key] === undefined) return row
    const old = before.get(display(row[key])) ?? {}
    return { id: row[key], ...Object.fromEntries(Object.entries(row).filter(([name]) => name !== key && exactJson(row[name]) !== exactJson(old[name]))) }
  })
  const same = rows.length === before.size && rows.every((row, index) => Object.keys(row).length === 1 && display(row.id) === display([...before.keys()][index]))
  if (same) return undefined
  const version = (base as Rows | undefined)?.version
  return version === undefined ? { rows } : { rows, version }
}

/** The record page's inline rows: a compact table of their columns, belongs-to values by label. */
export function InlineTable({ schema, set, parent }: { schema: JsonSchema; set?: Rows; parent: unknown }) {
  const columns = columnsOf(schema)
  return (
    <div data-inline-table className="space-y-1">
      {set?.locked && <LockedNote schema={schema} parent={parent} />}
      {set?.rows.length ? (
        <div className="overflow-x-auto">
          <table className="w-full text-left text-xs">
            <thead><tr>{columns.map(([name, column]) => <th key={name} className="px-2 py-1 font-medium text-muted-foreground">{column.title ?? humanLabel(name)}</th>)}</tr></thead>
            <tbody>
              {set.rows.map((row, index) => (
                <tr key={index} className="border-t">
                  {columns.map(([name, column]) => <td key={name} className="px-2 py-1"><Value value={row[name]} schema={column} label={row[name] === null || row[name] === undefined ? undefined : set.labels?.[name]?.[display(row[name])]} /></td>)}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ) : '—'}
    </div>
  )
}
