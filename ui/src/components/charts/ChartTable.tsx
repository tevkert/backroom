import type { ChartData } from '../../api/types'
import { formatValue, PLAIN, toNumber, useCategoryLabel, useChartLabel, useStatLabel } from './format'
import { t } from '../../i18n'

/**
 * The header's figures, as the table's caption: whole, wrapping onto a second line rather than
 * cut. A "Total" the footer row already shows (the same figure) is left out, so the table never
 * says it twice.
 */
function Stats({ data }: { data: ChartData }) {
  const statLabel = useStatLabel()
  const footed = data.x.type === 'number' ? null : toNumber(data.total ?? null)
  const stats = (data.stats ?? []).filter((stat) => !(footed !== null && stat.label === 'Total' && toNumber(stat.value ?? null) === footed))
  if (!stats.length) return null
  return (
    <caption data-chart-stats className="pb-1 text-left text-muted-foreground">
      {stats.map((stat, index) => (
        <span key={stat.label + index} className="whitespace-nowrap">{index > 0 && ' · '}{statLabel(stat.label)} <span className="font-medium text-foreground tabular-nums">{formatValue(stat.value ?? null, stat.format)}</span></span>
      ))}
    </caption>
  )
}

/**
 * A scatter's table: a row per point, by series in their order and by x within one; a Series
 * column when there are several, a Label column when a point has one, then x and y.
 */
function PointTable({ data, title }: { data: ChartData; title: string }) {
  const chartLabel = useChartLabel()
  const several = data.series.length > 1
  const labelled = data.series.some((series) => series.points?.some((point) => point.label))
  const cell = 'py-1 pl-2 text-right tabular-nums whitespace-nowrap'
  const head = 'py-1 pr-2 font-medium'
  return (
    <div className="chart-table h-full min-h-0 overflow-auto">
      <table className="w-full text-xs" aria-label={t('chart.as_table', { title })}>
        <Stats data={data} />
        <thead className="sticky top-0 bg-surface">
          <tr className="border-b text-left text-muted-foreground">
            {several && <th scope="col" className={head}>{t('chart.series')}</th>}
            {labelled && <th scope="col" className={head}>{t('chart.label')}</th>}
            <th scope="col" className={`${head} text-right`}>{data.x_label ? chartLabel(data.x_label) : t('chart.x')}</th>
            <th scope="col" className={`${head} text-right`}>{data.y_label ? chartLabel(data.y_label) : several ? t('chart.y') : chartLabel(data.series[0]?.label ?? '')}</th>
          </tr>
        </thead>
        <tbody className="divide-y">
          {data.series.flatMap((series) =>
            [...(series.points ?? [])]
              .sort((a, b) => (toNumber(a.x) ?? 0) - (toNumber(b.x) ?? 0))
              .map((point, at) => (
                <tr key={`${series.key}:${at}`} data-point-row>
                  {several && <td className="py-1 pr-2">{chartLabel(series.label)}</td>}
                  {labelled && <td className="py-1 pr-2">{point.label ?? ''}</td>}
                  <td className={cell}>{formatValue(point.x, data.x_format ?? PLAIN)}</td>
                  <td className={cell}>{formatValue(point.y, data.format)}</td>
                </tr>
              )),
          )}
        </tbody>
      </table>
    </div>
  )
}

/** The Table view of a chart: categories as rows, series as columns, the comparison as an extra column; exact values. */
export function ChartTable({ data, title }: { data: ChartData; title: string }) {
  const compare = data.compare?.values ? data.compare : null
  const chartLabel = useChartLabel()
  const categoryLabel = useCategoryLabel()
  if (data.x.type === 'number') return <PointTable data={data} title={title} />
  return (
    <div className="chart-table h-full min-h-0 overflow-auto">
      <table className="w-full text-xs" aria-label={t('chart.as_table', { title })}>
        <Stats data={data} />
        <thead className="sticky top-0 bg-surface">
          <tr className="border-b text-left text-muted-foreground">
            <th scope="col" className="py-1 pr-2 font-medium">{data.x.type === 'category' ? t('chart.category') : t('chart.date')}</th>
            {data.series.map((series) => <th key={series.key} scope="col" className="py-1 pl-2 text-right font-medium">{chartLabel(series.label)}</th>)}
            {compare && <th scope="col" className="py-1 pl-2 text-right font-medium">{chartLabel(compare.label)}</th>}
          </tr>
        </thead>
        <tbody className="divide-y">
          {data.categories.map((category, index) => (
            <tr key={category + index}>
              <th scope="row" className="py-1 pr-2 text-left font-normal whitespace-nowrap" title={category}>{categoryLabel(category, data.x, true)}</th>
              {data.series.map((series) => <td key={series.key} className="py-1 pl-2 text-right tabular-nums whitespace-nowrap">{formatValue(series.values[index] ?? null, data.format)}</td>)}
              {compare && <td className="py-1 pl-2 text-right tabular-nums whitespace-nowrap">{formatValue(compare.values?.[index] ?? null, data.format)}</td>}
            </tr>
          ))}
        </tbody>
        {data.total !== undefined && data.total !== null && (
          <tfoot>
            <tr className="border-t font-medium">
              <th scope="row" className="py-1 pr-2 text-left">{data.total_kind === 'average' ? t('chart.avg') : t('chart.total')}</th>
              <td colSpan={data.series.length + (compare ? 1 : 0)} className="py-1 pl-2 text-right tabular-nums">{formatValue(data.total, data.format)}</td>
            </tr>
          </tfoot>
        )}
      </table>
    </div>
  )
}
