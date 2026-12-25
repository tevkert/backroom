import type { ChartData, ToneName } from '../../api/types'

// Series identity: six colour slots (`--chart-1..6`, slot 1 is `--brand`); a slot whose
// hue collides with a custom accent is dropped by `brand.ts`. Up to 8 series: when there are more
// series than slots, the extra ones reuse slots from the start with a second identity, a dash for
// lines and a diagonal hatch for bars, areas, and slices.

let slots = [1, 2, 3, 4, 5, 6]

/** `brand.ts` sets the slots that survive the accent rule. */
export function setChartSlots(available: number[]) {
  slots = available.length ? available : [1]
}

export function chartSlots(): number[] {
  return slots
}

export interface SeriesPaint {
  /** The CSS colour: `var(--chart-n)` or a status tone. */
  color: string
  /** The slot (1–6) whose hatch pattern a patterned fill uses. */
  slot: number
  /** A status tone the series asked for, whose hatch a patterned fill uses instead. */
  tone?: ToneName
  /** The series repeats an earlier identity (past the slots, or the same tone): dashed / hatched. */
  patterned: boolean
}

const toneColor = (tone: ToneName) => `var(--${tone === 'neutral' ? 'muted-foreground' : tone})`
export const TONES: ToneName[] = ['neutral', 'positive', 'info', 'warning', 'critical']

/**
 * The paint of series `index`. A series `tone` wins (status tones are never a fallback); a tone an
 * earlier series already used gets the pattern, so two series never look the same. `tones` are
 * every series' tones, in order.
 */
export function seriesPaint(index: number, tone?: ToneName | null, tones: readonly (ToneName | null | undefined)[] = []): SeriesPaint {
  const slot = slots[index % slots.length]
  if (tone) return { color: toneColor(tone), slot, tone, patterned: tones.slice(0, index).includes(tone) }
  return { color: `var(--chart-${slot})`, slot, patterned: index >= slots.length }
}

/** The SVG fill for a patterned or plain series: `url(#…)` for a hatch. */
export function fillOf(paint: SeriesPaint, patternBase: string): string {
  if (!paint.patterned) return paint.color
  return paint.tone ? `url(#${patternBase}-t-${paint.tone})` : `url(#${patternBase}-h${paint.slot})`
}

export const DASH = '4 3'

/**
 * A donut slice's paint: the tone the server gave its category (a badged status keeps its badge's
 * colour), else its palette slot.
 */
export function slicePaint(data: Pick<ChartData, 'tones'>, index: number): SeriesPaint {
  const tones = data.tones ?? []
  return seriesPaint(index, tones[index] ?? null, tones)
}
