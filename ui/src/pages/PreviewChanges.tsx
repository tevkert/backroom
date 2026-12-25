import { FileText } from 'lucide-react'
import type { ReactNode } from 'react'
import type { FileValue, InlineRows, JsonSchema, Labels, Manifest, ResourceDryRun, ResourceFieldChange, ResourceInlineChange, ResourceSchema, Row } from '../api/types'
import { Alert, Badge } from '../components/ui'
import { Chips, Value } from '../components/Value'
import { T, t } from '../i18n'
import { display, humanLabel } from '../lib/utils'

/** What a write-only field's dry run shows in place of its values. */
const CHANGED = '[changed]'

/** A row of the dry run: a field's change (its label, then its values) for the definition list. */
function FieldChange({ change, schema, labels, unknown }: { change: ResourceFieldChange; schema?: JsonSchema; labels?: Labels; unknown?: boolean }) {
  const title = schema?.title ?? humanLabel(change.field)
  // A file by its name: a preview's file has no URL, so an image's thumbnail would be the same icon
  // on both sides.
  const file = (value: unknown) => (schema?.['x-admin']?.file && value && typeof value === 'object' && !('upload' in value) ? ((value as FileValue).name ?? title) : null)
  const shown = (value: unknown) => {
    if (value === CHANGED) return t('form.preview_changed')
    const name = file(value)
    if (name !== null)
      return (
        <span data-file-name className="inline-flex items-center gap-1.5">
          <FileText className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
          {name}
        </span>
      )
    return <Value value={value} schema={schema} label={value === null || value === undefined ? undefined : labels?.[change.field]?.[display(value)]} />
  }
  const origin = change.origin && <Badge className="ml-2">{t(change.origin === 'derived' ? 'form.preview_derived' : 'form.preview_server')}</Badge>
  const edit = 'before' in change
  return (
    <div data-change={change.field} className="contents">
      <dt className="text-xs font-medium text-muted-foreground sm:pt-0.5">{title}</dt>
      <dd className="min-w-0 break-words">
        {unknown ? null : edit ? (
          <>
            <span aria-hidden="true">{shown(change.before)} → {shown(change.after)}</span>
            <span className="sr-only"><T k="form.preview_from_to" values={{ field: title, before: shown(change.before), after: shown(change.after) }} /></span>
          </>
        ) : (
          shown(change.after)
        )}
        {origin}
      </dd>
    </div>
  )
}

/** The dry run's changes as the form would save them, in the resource's field order. */
export function PreviewChanges({ manifest, resource, answer, stored }: { manifest: Manifest; resource: ResourceSchema; answer: ResourceDryRun; stored: Record<string, unknown> }) {
  const schemaOf = (name: string) => resource.fields.find((field) => field['x-admin']?.name === name)
  const order = resource.fields.map((field) => field['x-admin']?.name)
  // An inline field whose rows all stay as they are changes nothing.
  const changes = answer.changes.filter((change) => !('rows' in change && change.rows.length === 0)).sort((a, b) => order.indexOf(a.field) - order.indexOf(b.field))
  const body: ReactNode[] = []
  const plain: ReactNode[] = []
  const flush = () => {
    if (plain.length) body.push(<dl key={`dl${body.length}`} className="grid gap-x-4 gap-y-2 text-sm sm:grid-cols-[max-content_minmax(0,1fr)]">{plain.splice(0)}</dl>)
  }
  for (const change of changes) {
    const schema = schemaOf(change.field)
    if ('rows' in change) {
      flush()
      body.push(<InlinePreview key={change.field} manifest={manifest} change={change} schema={schema} stored={stored[change.field] as InlineRows | undefined} />)
    } else if ('add' in change) {
      const labels = answer.labels?.[change.field]
      plain.push(
        <div key={change.field} data-change={change.field} className="contents">
          <dt className="text-xs font-medium text-muted-foreground sm:pt-0.5">{schema?.title ?? humanLabel(change.field)}</dt>
          <dd className="min-w-0 space-y-1">
            {change.add?.length ? <div>{t('form.preview_adds')} <Chips keys={change.add} labels={labels} /></div> : null}
            {change.remove?.length ? <div>{t('form.preview_removes')} <Chips keys={change.remove} labels={labels} /></div> : null}
          </dd>
        </div>,
      )
    } else {
      plain.push(<FieldChange key={change.field} change={change} schema={schema} labels={answer.labels} />)
    }
  }
  flush()
  return (
    <div data-preview className="space-y-3 text-sm">
      {answer.refused && <Alert tone="warning">{answer.refusal_message}</Alert>}
      {body}
      {answer.changes_hidden > 0 && <p className="text-muted-foreground">{t('form.preview_hidden', { count: answer.changes_hidden })}</p>}
      {changes.length === 0 && answer.changes_hidden === 0 && <p className="text-muted-foreground">{t('form.preview_none')}</p>}
    </div>
  )
}

/** An inline field's rows: each new line, each changed one with its changes, and each removed one. */
function InlinePreview({ manifest, change, schema, stored }: { manifest: Manifest; change: ResourceInlineChange; schema?: JsonSchema; stored?: InlineRows }) {
  const hints = schema?.['x-admin']?.inline
  const columns = schema?.properties?.rows?.items?.properties ?? {}
  const titleField = manifest.resources.find((candidate) => candidate.slug === hints?.resource)?.title_field
  const titleOf = (id: string) => {
    const row = stored?.rows.find((candidate) => hints && display(candidate[hints.key]) === id) as Row | undefined
    const title = titleField && row ? row[titleField] : null
    return title === null || title === undefined || title === '' ? `#${id}` : display(title)
  }
  return (
    <section data-inline-change={change.field} className="space-y-2">
      <h3 className="font-medium">{schema?.title ?? humanLabel(change.field)}</h3>
      <ul className="space-y-2">
        {change.rows.map((row, index) => (
          <li key={index} data-row-change={row.change} className="rounded-md border p-2.5">
            <p className="font-medium">{row.change === 'create' ? `+ ${t('form.preview_new_row')}` : `${row.change === 'update' ? '~' : '−'} ${titleOf(row.id ?? '')}`}</p>
            {row.changes?.length ? (
              <dl className="mt-1.5 grid gap-x-4 gap-y-1.5 sm:grid-cols-[max-content_minmax(0,1fr)]">
                {row.changes.map((one) => (
                  <FieldChange key={one.field} change={one} schema={columns[one.field]} labels={change.labels ?? undefined} unknown={one.field === hints?.foreign_key && one.after === null && one.origin === 'server'} />
                ))}
              </dl>
            ) : null}
            {row.changes_hidden ? <p className="mt-1 text-muted-foreground">{t('form.preview_row_hidden', { count: row.changes_hidden })}</p> : null}
          </li>
        ))}
      </ul>
    </section>
  )
}
