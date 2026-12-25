import type { ChartData, Shape } from '../../api/types'
import { splitComponent } from '../../lib/split'

type ChartProps = { data: ChartData; title: string; spark?: boolean }

/**
 * The charting part: the chart view and the charting library it draws with, the bundle's largest
 * piece, loaded the first time a screen shows a chart (or a route that will is preloaded), so a
 * screen without one never downloads it.
 */
export const charts = splitComponent<ChartProps>(
  () => import('./ChartView').then((module) => module.ChartView),
  // The chart's own box, empty, until it draws: nothing around it moves when it arrives.
  ({ spark }) => <div aria-hidden className={spark ? 'chart-view chart-spark relative h-full w-full' : 'chart-view relative flex h-full min-h-0 w-full flex-col'} />,
)

/** The chart, filling its parent's box. `spark`: a one-series line without axes. */
export const ChartView = charts.Component

/** How many times a screen asked for the charts ahead of time (the test build counts them). */
let warmed = 0
export const chartWarmups = () => warmed

/** Starts loading the charts ahead of a screen that will show one. A failed load is the chart's to show, never an unhandled rejection. */
export function preloadCharts() {
  if (__BACKROOM_TEST__) warmed++
  charts.warm()
}

/**
 * Whether a board's items may draw a chart as it opens: a chart card, or a table (which may plot
 * its rows). A board of figures, progress bars or key-values loads the chart code only when a
 * figure's sparkline draws.
 */
export const boardDrawsChart = (items: readonly { kind: string; shape?: Shape; element?: string }[]) =>
  items.some((item) => item.kind !== 'governance' && !item.element && (item.shape === 'chart' || item.shape === 'table'))
