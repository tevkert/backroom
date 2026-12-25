// The list's shape (row tones, group headers, column totals), shared by the index and its
// relation tabs.
import { ChevronDown, Rows3 } from 'lucide-react'
import type { CountResult, Labels, Num, ResourceField, ResourceSchema } from '../api/types'
import type { GroupValue, ListGroup, ListGroups, RowTone } from '../api/wire.generated'
import { activeLocale, t } from '../i18n'
import { addDays } from '../lib/listState'
import { cn, display, formatCount, formatDays, optionLabel } from '../lib/utils'
import { alertIcons, Button, Dot, DropdownMenu, Skeleton } from './ui'
import { formatValue, toNumber } from './charts/format'
import { numeric } from './Value'

const markColor = { neutral: '', positive: 'text-positive', warning: 'text-warning', critical: 'text-critical', info: 'text-info' }

/**
 * A row tone, never by colour alone: an icon whose shape names the tone (its label as the hover
 * title), then the label for a screen reader ("Overdue: Invoice 42"). On a phone the label shows
 * beside the icon as a pill.
 */
export function ToneMark({ tone }: { tone?: RowTone }) {
  if (!tone) return null
  const Icon = alertIcons[tone.tone]
  return (
    <span data-tone-mark={tone.tone} title={tone.label} className={cn('mr-1.5 inline-flex items-center gap-1 align-[-2px] max-sm:rounded-md max-sm:px-1.5 max-sm:py-0.5 max-sm:text-xs max-sm:font-medium max-sm:ring-1 max-sm:ring-current/20', markColor[tone.tone])}>
      {tone.tone === 'neutral' ? <Dot /> : <Icon aria-hidden className="size-3.5" />}
      <span className="sr-only max-sm:not-sr-only">{tone.label}<span className="max-sm:hidden">: </span></span>
    </span>
  )
}

/** A group's heading: the enum's label, Yes or No, the relation's label (else its key), the bucket's dates, or Empty. */
export function groupLabel(field: ResourceField | undefined, groups: ListGroups, key: GroupValue | null, labels?: Labels): string {
  if (key === null) return t('chart.empty')
  if (typeof key === 'boolean') return t(key ? 'record.yes' : 'record.no')
  const text = String(key)
  if (field?.['x-admin']?.relation) return display(labels?.[groups.by]?.[text] ?? text)
  if (groups.unit === 'month') return new Intl.DateTimeFormat(activeLocale(), { month: 'long', year: 'numeric', timeZone: 'UTC' }).format(new Date(`${text}T00:00:00Z`))
  if (groups.unit) return formatDays(text, groups.unit === 'week' ? addDays(text, 6) : text)
  return optionLabel(field, key)
}

/**
 * A summary as a number, never as a cell (no bar, badge or copy button): in the column's currency,
 * bytes or short form when it declares one, else a locale number (an average to two places); a
 * count as a count; a dash for none.
 */
export function formatSummary(field: ResourceField, value: unknown, op: string): string {
  if (value === null || value === undefined) return '—'
  const num = value as Num
  if (op === 'count') return formatCount(toNumber(num) ?? 0)
  const hint = field['x-admin']?.display
  if (hint?.type === 'currency') return formatValue(num, { type: 'currency', code: hint.code, minor_units: hint.minor_units })
  if (hint?.type === 'bytes' || hint?.type === 'compact') return formatValue(num, { type: hint.type })
  // An average's exact digits run long; two places read as an average does.
  if (op === 'avg') return formatValue(toNumber(num), { type: 'number' })
  return formatValue(num, { type: 'number' })
}

function Total({ field, value, op }: { field: ResourceField; value: unknown; op: string }) {
  return <>{formatSummary(field, value, op)}</>
}

/**
 * The header row before a run of grouped rows: a disclosure button with the group's label and its
 * count over the whole list (none while it isn't known), and its declared totals.
 */
export function GroupRow({ group, label, span, open, onToggle, fields }: {
  group: ListGroup
  label: string
  span: number
  open: boolean
  onToggle: () => void
  fields: ResourceField[]
}) {
  const totals = Object.entries(group.summaries ?? {})
  return (
    <tr data-group className="bg-muted/30 max-sm:block">
      {/* On a phone the header wraps: the label and count on one line, the totals below. */}
      <th scope="colgroup" colSpan={span} className="h-9 px-4 text-left text-xs font-medium whitespace-nowrap max-sm:block max-sm:h-auto max-sm:py-2 max-sm:whitespace-normal">
        <button type="button" aria-expanded={open} onClick={onToggle} className="inline-flex items-center gap-1.5 rounded hover:text-brand">
          <ChevronDown aria-hidden className={cn('size-3.5 transition-transform', !open && '-rotate-90')} />
          <span>{label}</span>
          {group.count !== null && <span className="font-normal text-muted-foreground tabular-nums">{t('list.group_rows', { count: group.count })}</span>}
        </button>
        {totals.length > 0 && (
          <span data-group-totals className="max-sm:mt-1 max-sm:flex max-sm:flex-wrap max-sm:gap-x-3 max-sm:gap-y-0.5">
            {totals.map(([name, total]) => {
              const field = fields.find((candidate) => candidate['x-admin']?.name === name)
              return field && (
                <span key={name} className="ml-4 font-normal text-muted-foreground max-sm:ml-0">
                  {t('list.summary_of', { op: t(`list.summary.${total.op}`), field: field.title })}: <span className="text-foreground tabular-nums"><Total field={field} value={total.value} op={total.op} /></span>
                </span>
              )
            })}
          </span>
        )}
      </th>
    </tr>
  )
}

/**
 * The totals under the list: one cell under each shown column with a summary, a skeleton while
 * the count loads, and a dash with its reason when the total wasn't exact. On a phone, a card of
 * labelled lines after the last row.
 */
export function TotalsFoot({ fitted, counted, cap, lead = 1, className }: {
  fitted: ResourceField[]
  counted: CountResult | null
  cap: number | null
  /** The columns before the fields: the checkbox's and the reorder handle's, each when the list shows it. */
  lead?: number
  className?: string
}) {
  const first = fitted.findIndex((field) => field['x-admin']?.summary)
  if (first < 0) return null
  const narrow = first === 0 && lead === 1
  const reason = cap === null ? t('list.not_totalled_plain') : t('list.not_totalled', { count: cap })
  return (
    <tfoot data-totals className={cn('border-t bg-table-head max-sm:block', className)}>
      {/* On a phone the row is a short list under its heading, a line per total: its height grows
          with them (a fixed height would squeeze the totals out of sight). */}
      <tr className="h-10 max-sm:flex max-sm:h-auto max-sm:flex-col max-sm:gap-1 max-sm:px-4 max-sm:py-2.5">
        {/* Above a summary in the first column the row header may have only the checkbox column, too
            narrow for the word: a screen reader still hears it, and the cells name their sums. With
            no column at all before the first total (no handle, no checkbox) the heading shows on a
            phone only, where it is a line of its own, and takes no column of the table. */}
        <th scope="row" colSpan={Math.max(1, first + lead)} className={cn('pl-4 text-left text-xs font-medium text-muted-foreground max-sm:p-0', narrow && 'sm:pl-0', first + lead === 0 && 'sm:hidden')}>
          <span className={cn(narrow && 'sm:sr-only')}>{t('list.totals')}</span>
        </th>
        {fitted.slice(first).map((field, index) => {
          const name = field['x-admin']!.name!
          const op = field['x-admin']?.summary
          if (!op) return <td key={name} className="max-sm:hidden" />
          const total = counted?.summaries?.[name]
          const word = t(`list.summary.${op}`)
          return (
            // A figure is never cut: the operation's word sits on its own line above it, so the
            // figure has the whole column, as the column's own figures do. On a phone each total is
            // a line of the footer: its name, then its figure at the end.
            <td key={name} data-summary={name} className={cn('px-3 py-1.5 whitespace-nowrap tabular-nums max-sm:flex max-sm:items-baseline max-sm:justify-between max-sm:gap-3 max-sm:p-0 max-sm:text-xs', first + lead + index === 0 && 'pl-4', numeric(field) && 'text-right')}>
              {/* The word is drawn from an attribute, so it is neither in the cell's text nor read
                  out: the hidden name after it says it once, with the column ("Sum of Total"). */}
              <span aria-hidden="true" data-op={word} className="block text-[11px] leading-4 font-normal text-muted-foreground before:content-[attr(data-op)] max-sm:hidden" />
              <span className="sr-only max-sm:not-sr-only max-sm:min-w-0 max-sm:truncate max-sm:text-muted-foreground">{t('list.summary_of', { op: word, field: field.title })}<span className="max-sm:hidden">: </span></span>
              {!counted ? <Skeleton className="inline-block h-3 w-12 align-middle" /> : total ? <Total field={field} value={total.value} op={op} /> : <span title={reason}><span aria-hidden>—</span><span className="sr-only">{reason}</span></span>}
            </td>
          )
        })}
        <td className="max-sm:hidden" />
      </tr>
    </tfoot>
  )
}

/** The Group by menu: no grouping, then each field this reader may group by (a date by day, week or month). */
export function GroupMenu({ resource, value, onChange }: { resource: ResourceSchema; value: string | null; onChange: (value: string | null) => void }) {
  const options = resource.group_by ?? []
  if (!options.length) return null
  const title = (name: string) => resource.fields.find((field) => field['x-admin']?.name === name)?.title ?? name
  const item = (choice: string | null, label: string, hint?: string) => ({ label, hint, checked: value === choice, onSelect: () => onChange(choice) })
  return (
    <DropdownMenu
      label={t('list.group_by')}
      // A toolbar narrower than the search, a few filters and these two words shows the icon alone
      // (named all the same), so a filter's chip doesn't push the row onto a second line.
      trigger={<Button variant="outline" size="sm" data-group-menu title={t('list.group_by')} className="h-8 @max-5xl:w-8 @max-5xl:px-0"><Rows3 /><span className="sr-only @5xl:not-sr-only">{t('list.group_by')}</span></Button>}
      items={[
        item(null, t('list.no_grouping')),
        ...options.flatMap((option) =>
          option.units.length ? option.units.map((unit) => item(`${option.field}:${unit}`, title(option.field), t(`explore_tab.unit_${unit}`))) : [item(option.field, title(option.field))],
        ),
      ]}
    />
  )
}
