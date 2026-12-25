import type { Series } from '../../api/types'
import { DASH, fillOf, seriesPaint } from './palette'
import { t } from '../../i18n'
import { useChartLabel } from './format'

/** A series' swatch: its colour and, past the six slots, its hatch (or dash for lines). */
export function Swatch({ index, tone, tones = [], patterns, line = false }: { index: number; tone?: Series['tone']; tones?: Series['tone'][]; patterns: string; line?: boolean }) {
  const paint = seriesPaint(index, tone, tones)
  return (
    <svg aria-hidden width="12" height="12" viewBox="0 0 12 12" className="shrink-0" data-patterned={paint.patterned ? 'true' : undefined}>
      {line ? (
        <line x1="0" y1="6" x2="12" y2="6" style={{ stroke: paint.color }} strokeWidth="2.5" strokeDasharray={paint.patterned ? DASH : undefined} />
      ) : (
        <rect width="12" height="12" rx="2" style={{ fill: fillOf(paint, patterns) }} />
      )}
    </svg>
  )
}

/**
 * The legend: shown for two or more series, as toggle buttons, and for a total line,
 * which ends it as a fixed entry labelled "Total". A previous period drawn behind the
 * chart has a fixed entry too, its dashed grey line named, so it can't be taken for the dashed
 * step a running day ends in; with one series that entry is the whole legend. Entries wrap onto as
 * many lines as they need: every series the chart draws has its key in sight.
 */
export function Legend({ series, patterns, hidden, onToggle, line = false, total = false, compare = null }: {
  series: Series[]
  patterns: string
  hidden: ReadonlySet<string>
  onToggle: (key: string) => void
  line?: boolean
  total?: boolean
  /** The previous period's name, when its line is drawn. */
  compare?: string | null
}) {
  const chartLabel = useChartLabel()
  const toggles = series.length > 1
  if (!toggles && !total && !compare) return null
  return (
    <div role="group" aria-label={t('chart.series')} className="chart-legend flex min-h-6 shrink-0 flex-wrap items-center gap-x-1 whitespace-nowrap">
      {toggles && series.map((entry, index) => (
        <button
          key={entry.key}
          type="button"
          aria-pressed={!hidden.has(entry.key)}
          onClick={() => onToggle(entry.key)}
          // A hidden series dims its swatch and strikes its label; the text keeps its contrast.
          className="group inline-flex h-6 items-center gap-1.5 rounded px-1.5 text-xs text-muted-foreground hover:bg-muted aria-[pressed=false]:line-through"
        >
          <span className="inline-flex group-aria-[pressed=false]:opacity-35"><Swatch index={index} tone={entry.tone} tones={series.map((candidate) => candidate.tone)} patterns={patterns} line={line} /></span>
          {chartLabel(entry.label)}
        </button>
      ))}
      {compare && (
        <span data-legend="compare" className="inline-flex h-6 items-center gap-1.5 px-1.5 text-xs text-muted-foreground">
          <svg aria-hidden width="12" height="12" viewBox="0 0 12 12" className="shrink-0">
            <line x1="0" y1="6" x2="12" y2="6" stroke="currentColor" strokeOpacity="0.6" strokeWidth="1.5" strokeDasharray={DASH} />
          </svg>
          {chartLabel(compare)}
        </span>
      )}
      {total && (
        <span data-legend="total" className="inline-flex h-6 items-center gap-1.5 px-1.5 text-xs text-muted-foreground">
          <svg aria-hidden width="12" height="12" viewBox="0 0 12 12" className="shrink-0">
            <line x1="0" y1="6" x2="12" y2="6" stroke="currentColor" strokeWidth="1.5" />
          </svg>
          {t('chart.total')}
        </span>
      )}
    </div>
  )
}
