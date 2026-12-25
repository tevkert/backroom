// Which columns a list of a resource shows, shared by the index and the related lists:
// the same order, the same key handling, and the same `fields=`.
import type { JsonSchema, ResourceField, ResourceSchema, Row, ViewSummary } from '../api/types'
import { type ColumnChoice, columnShown } from '../components/ColumnsMenu'
import { namesChoices, numeric } from '../components/Value'
import { spaPath } from '../api/paths'

const nameOf = (field: JsonSchema) => field['x-admin']!.name!

/** Every column the viewer can show, in order, with whether it shows by default.
 * `list_columns`, when present, are exact: their order stands and they are the defaults, the key
 * included. Without them, the listed fields in field order; a resource with a title starts with the
 * key off (the title identifies the row), and the Columns menu turns it on like any other column. */
export function defaultColumns(resource: ResourceSchema, view?: ViewSummary): { field: ResourceField; shown: boolean }[] {
  const byName = (name: string) => resource.fields.find((field) => field['x-admin']?.name === name)
  const listable = (field: JsonSchema) => !field['x-admin']?.write_only && (field['x-admin']?.show_in_list || field['x-admin']?.list_optional)
  const named = (view?.list_columns ?? resource.list_columns)?.map(byName).filter((field): field is ResourceField => Boolean(field))
  if (named) {
    const ordered = [...named, ...resource.fields.filter((field) => !named.includes(field) && field['x-admin']?.list_optional)]
    return ordered.map((field) => ({ field, shown: named.includes(field) }))
  }
  const titled = Boolean(resource.title_field && byName(resource.title_field))
  return resource.fields.filter(listable).map((field) => ({
    field,
    shown: Boolean(field['x-admin']?.show_in_list) && !(titled && nameOf(field) === resource.id_field),
  }))
}

/** The columns shown under `choice` (the viewer's, or `null` for the defaults). The title always
 * shows; without `list_columns` it leads. `omit` drops a column (a related list's parent key). */
export function listedColumns(resource: ResourceSchema, choice: ColumnChoice | null, omit?: string, view?: ViewSummary): ResourceField[] {
  const title = resource.title_field ?? null
  const visible = defaultColumns(resource, view)
    .filter(({ field, shown }) => nameOf(field) !== omit && (nameOf(field) === title || columnShown(nameOf(field), shown, choice)))
    .map(({ field }) => field)
  if (view?.list_columns || resource.list_columns) return visible
  const titleSchema = visible.find((field) => nameOf(field) === title)
  return titleSchema ? [titleSchema, ...visible.filter((field) => field !== titleSchema)] : visible
}

/** The `fields=` value for `columns`: only manifest (readable) fields, plus the key, the title, and `extra`.
 * A one-hop via column also asks for its FK, which its link is built from, even when the
 * FK's own column is hidden; an FK the viewer can't read isn't in the manifest, so isn't asked for. */
export function fieldsFor(resource: ResourceSchema, columns: JsonSchema[], extra: string[] = []): string {
  const known = (name: string | null | undefined): name is string => Boolean(name && resource.fields.some((field) => field['x-admin']?.name === name))
  const names = columns.map(nameOf)
  const fks = columns.map((field) => field['x-admin']?.via).filter((via) => via && (via.hops ?? 1) === 1).map((via) => via!.field)
  for (const name of [resource.id_field, resource.title_field, ...extra, ...fks]) if (known(name) && !names.includes(name)) names.push(name)
  return names.filter(known).join(',')
}

/** A one-hop via cell's link, from its FK's value in `row`, the way belongs-to cells link;
 * `undefined` for two hops, a `null` value or FK, or a target the manifest doesn't list. */
export function viaHref(field: JsonSchema, row: Row, resources: ResourceSchema[]): string | undefined {
  const via = field['x-admin']?.via
  const fk = via ? row[via.field] : null
  if (!via || (via.hops ?? 1) !== 1 || fk === null || fk === undefined || row[nameOf(field)] === null || row[nameOf(field)] === undefined) return undefined
  return opens(resources, via.resource) ? spaPath.record(via.resource, String(fk)) : undefined
}

/** A belongs-to cell's link to its target record; `undefined` for a `null` value or a target the manifest doesn't list. */
export function relationHref(field: JsonSchema, value: unknown, resources: ResourceSchema[]): string | undefined {
  const target = field['x-admin']?.relation?.target_resource
  return target && opens(resources, target) && value !== null && value !== undefined ? spaPath.record(target, String(value)) : undefined
}

/** Whether the viewer may open a record of `slug` (listed, and `Get`). */
function opens(resources: ResourceSchema[], slug: string): boolean {
  const target = resources.find((candidate) => candidate.slug === slug)
  return Boolean(target?.abilities.get)
}

/**
 * How much of the room past every column's minimum a column takes. Figures, flags, badges and
 * dates already show whole at their minimum, so they take almost none of it; the room goes to the
 * text that would otherwise end in "…": a title, a related record's name, free text, a line of
 * tags. A title written as a code (an order number) is short, so it takes little too.
 */
export function columnGrowth(field: JsonSchema | undefined, title: boolean): number {
  const admin = field?.['x-admin']
  const kind = admin?.kind
  const display = admin?.display?.type
  if (title) return display === 'code' || numeric(field) ? 0.1 : 5
  // A display element's declared share stands for its type's.
  const declared = admin?.display_element?.grow
  if (declared !== undefined) return declared
  if (display === 'image_url' || field?.type === 'boolean') return 0
  // Money, sizes and bars take a little more as room allows; a plain count stays as narrow as its header.
  if (display === 'currency' || display === 'bytes' || display === 'compact' || display === 'progress') return 0.1
  if (numeric(field)) return 0
  // A badge, a named choice or a date ("3 days ago") already reads whole at its minimum.
  if (display === 'badge' || kind === 'enum' || Boolean(field?.enum) || namesChoices(field)) return 0.05
  if (kind === 'timestamp' || kind === 'date_time' || kind === 'date' || field?.format === 'date-time' || field?.format === 'date' || display === 'relative') return 0.05
  if (display === 'code') return 0.5
  if (display === 'email' || display === 'url') return 0.6
  if (admin?.relation_kind === 'many') return 1
  if (admin?.relation || admin?.via) return 2.5
  return 1
}
