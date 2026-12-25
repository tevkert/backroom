import { type CSSProperties, type ReactNode, useEffect, useRef, useState } from 'react'
import type { AdminHints, FormLayout, FormPanel } from '../api/types'
import { Card } from '../components/ui'
import { cn } from '../lib/utils'
import { appText, t } from '../i18n'

const COLUMNS = ['', 'sm:grid-cols-1', 'sm:grid-cols-2', 'sm:grid-cols-3', 'sm:grid-cols-4']
/**
 * A panel's or group's columns in a row's stack, measured on the stack: twelve rem per column, so
 * a narrow stack keeps one column whatever the window is.
 */
const STACK_COLUMNS = ['', '', '@[24rem]:grid-cols-2', '@[36rem]:grid-cols-3', '@[48rem]:grid-cols-4']

/**
 * A panel's grid columns. An aside is a third of the page, so its values (a full date and time
 * beside a relative one) sit side by side only once the aside itself is wide enough for both, and
 * stack one per line below that: measured on the aside, not the window, because the window being
 * wide says nothing about how wide a third of it is. Two at most, whatever the panel asks for. A
 * panel in a row's stack is measured on its stack, for the same reason.
 */
export function panelColumns(panel: FormPanel | null): string {
  const columns = panel?.columns ?? 2
  if (panel?.aside) return columns > 1 ? '@[22rem]:grid-cols-2' : ''
  if (panel?.row) return STACK_COLUMNS[columns] ?? ''
  return COLUMNS[columns]
}
const SPANS = ['', '', 'sm:col-span-2', 'sm:col-span-3', 'sm:col-span-4']
/**
 * Spans in a stack's grid of N columns (by N, then the span): each applies from the same width as
 * the grid's N columns, so a span never asks for a track the grid doesn't have yet.
 */
const STACK_SPANS: Record<number, string[]> = {
  2: ['', '', '@[24rem]:col-span-2'],
  3: ['', '', '@[36rem]:col-span-2', '@[36rem]:col-span-3'],
  4: ['', '', '@[48rem]:col-span-2', '@[48rem]:col-span-3', '@[48rem]:col-span-4'],
}

/**
 * A field's grid cell: its `span`, else full width for long and structured kinds. A span
 * never asks for a track its grid doesn't have: in a row's stack (`panel.row`), `col-span-full` and
 * container spans from the grid's own threshold; in an aside (two tracks at most, from 22 rem of
 * the aside), two columns from there; in a compact form (`compact`: a dialog or a page section),
 * the full width or nothing in a one-column form, and two columns at most in a two-column one.
 */
export function spanClass(hints: AdminHints | undefined, full: boolean, panel?: FormPanel | null, compact?: 'single' | 'double'): string {
  const whole = hints?.span === 'full' || (!hints?.span && full)
  const span = Number(hints?.span ?? 0)
  if (compact) return whole ? 'sm:col-span-full' : span >= 2 && compact === 'double' ? 'sm:col-span-2' : ''
  if (panel?.row) return whole ? 'col-span-full' : STACK_SPANS[panel.columns]?.[span] ?? ''
  if (panel?.aside) return whole ? 'sm:col-span-full' : span >= 2 ? '@[22rem]:col-span-2' : ''
  return whole ? 'sm:col-span-full' : SPANS[span]
}

const EMPTY: FormLayout = { tabs: [], panels: [], wide: false }

/**
 * The tab a field shows in: none in an aside, else its own, else its
 * panel's, else the first. The form, its error routing and the detail page all place by this.
 */
export function tabOf(hints: AdminHints | undefined, layout: FormLayout | undefined): string | null {
  const panel = hints?.panel ? layout?.panels.find((candidate) => candidate.name === hints.panel) : undefined
  if (panel?.aside) return null
  // Only a tab the layout declares: a key no tab has would draw the field nowhere, and an error on
  // it would switch the form to a tab that doesn't exist, hiding every field.
  const declared = (key: string | null | undefined) => (key && layout?.tabs.some((candidate) => candidate.key === key) ? key : null)
  return declared(hints?.tab) ?? declared(panel?.tab) ?? layout?.tabs[0]?.key ?? null
}

/** One card: a panel or a group (`panel`), or the untitled card of fields outside them (`null`). */
export interface ArrangedCard<T> {
  kind: 'card'
  key: string
  panel: FormPanel | null
  items: T[]
}

/** A row of stacks, each holding cards, as received: a stack keeps its index whatever is hidden. */
export interface ArrangedRow<T> {
  kind: 'row'
  key: string
  /** The row's key from the manifest. */
  row: string
  stacks: { key: string; stack: number; weight: number; cards: ArrangedCard<T>[] }[]
}

export type Block<T> = ArrangedCard<T> | ArrangedRow<T>

const implicit = (name: string): FormPanel => ({ name, tab: null, columns: 2, aside: false, collapsed: false, description: null })

/** The panel `item` sits in: its layout panel, one the layout doesn't list (a custom resource's), or none. */
function panelFor<T>(item: T, hints: (item: T) => AdminHints, layout: FormLayout): FormPanel | null {
  const name = hints(item).panel
  return name ? layout.panels.find((panel) => panel.name === name) ?? implicit(name) : null
}

/** The cards of `items`: the untitled card first, then panels and groups in layout order, then
 *  panels the layout doesn't list, by first appearance. */
function cardsOf<T>(items: T[], hints: (item: T) => AdminHints, layout: FormLayout): ArrangedCard<T>[] {
  const out: ArrangedCard<T>[] = []
  for (const item of items) {
    const panel = panelFor(item, hints, layout)
    const card = out.find((candidate) => candidate.panel?.name === panel?.name)
    if (card) card.items.push(item)
    else out.push({ kind: 'card', key: `panel:${panel?.name ?? ''}`, panel, items: [item] })
  }
  const rank = (panel: FormPanel | null) => {
    const index = panel ? layout.panels.findIndex((candidate) => candidate.name === panel.name) : -1
    return panel && index < 0 ? layout.panels.length : index
  }
  return out.sort((a, b) => rank(a.panel) - rank(b.panel))
}

/**
 * The main column of one tab (`tab`; `null` without tabs, or for every tab's fields) as blocks: the
 * cards of `items` outside the aside, with consecutive cards of one row folded into it, by stack.
 * `items` are what is drawn now (already filtered by surface, mode, record and conditions), so a
 * stack or row with nothing left is gone, and a row left with one stack stays a row: its cards keep
 * their parent, so nothing under them remounts when a sibling's condition flips. Keys come only
 * from the manifest.
 */
export function arrange<T>(items: T[], hints: (item: T) => AdminHints, layout: FormLayout = EMPTY, tab: string | null): Block<T>[] {
  const main = items.filter((item) => !panelFor(item, hints, layout)?.aside && (tab === null || tabOf(hints(item), layout) === tab))
  const blocks: Block<T>[] = []
  for (const card of cardsOf(main, hints, layout)) {
    const place = card.panel?.row
    if (!place) {
      blocks.push(card)
      continue
    }
    const last = blocks[blocks.length - 1]
    let row = last?.kind === 'row' && last.row === place.key ? last : null
    if (!row) {
      row = { kind: 'row', key: `row:${place.key}`, row: place.key, stacks: [] }
      blocks.push(row)
    }
    let stack = row.stacks.find((candidate) => candidate.stack === place.stack)
    if (!stack) {
      stack = { key: `stack:${place.stack}`, stack: place.stack, weight: place.weight, cards: [] }
      row.stacks.push(stack)
    }
    stack.cards.push(card)
  }
  return blocks
}

/**
 * The width of a row's container (rem) from which its stacks sit side by side: the narrowest
 * stack gets 14 rem, and each gap 1 rem. The server's `inspect` reports the same number.
 */
export function rowThreshold(weights: number[]): number {
  const total = weights.reduce((sum, weight) => sum + weight, 0)
  const least = Math.max(1, Math.min(...weights))
  return (14 * total) / least + weights.length - 1
}

/** Every width `rowThreshold` reaches with two or three stacks of weight 1–3, as literal classes. */
const ROW_AT: Record<number, string> = {
  29: '@[29rem]:grid-cols-[var(--backroom-row)]',
  36: '@[36rem]:grid-cols-[var(--backroom-row)]',
  43: '@[43rem]:grid-cols-[var(--backroom-row)]',
  44: '@[44rem]:grid-cols-[var(--backroom-row)]',
  51: '@[51rem]:grid-cols-[var(--backroom-row)]',
  57: '@[57rem]:grid-cols-[var(--backroom-row)]',
  58: '@[58rem]:grid-cols-[var(--backroom-row)]',
  72: '@[72rem]:grid-cols-[var(--backroom-row)]',
  86: '@[86rem]:grid-cols-[var(--backroom-row)]',
  100: '@[100rem]:grid-cols-[var(--backroom-row)]',
}

/**
 * The cards of one tab (`tab`; `null` without tabs) and the aside, in layout order: an untitled
 * card of the tab's fields outside panels first, then the panels, groups and rows in layout order
 * (a panel the layout doesn't list, from a custom resource, by first appearance). The aside is a
 * right-hand column a third wide from `lg` up, below the main column under it.
 */
export function Arranged<T>({ items, hints, layout = EMPTY, tab, all, before, header, card }: {
  items: T[]
  hints: (item: T) => AdminHints
  layout?: FormLayout
  /** The tab shown (`null` without tabs). */
  tab: string | null
  /** Every tab is rendered, the others `hidden`, so their state survives switching (the form). */
  all?: boolean
  /**
   * The main column's first child (a form's screen), beside the aside. It holds its place when it
   * is empty, so nothing after it moves or remounts when it comes or goes.
   */
  before?: ReactNode
  /** Above the main column's cards (the form's tab bar). */
  header?: ReactNode
  /** One card: its panel (none for the untitled card; `panel.group` draws no heading), and the items in it. */
  card: (panel: FormPanel | null, title: string, items: T[], key: string) => ReactNode
}) {
  const draw = (blocks: Block<T>[], tab: string | null) => {
    const count = blocks.reduce((sum, block) => sum + (block.kind === 'card' ? 1 : block.stacks.reduce((cards, stack) => cards + stack.cards.length, 0)), 0)
    const one = ({ key, panel, items }: ArrangedCard<T>) =>
      card(panel, panel ? (panel.group ? '' : appText(panel.name)) : tab === null && count > 1 ? t('form.details') : '', items, key)
    return blocks.map((block) => {
      if (block.kind === 'card') return one(block)
      const weights = block.stacks.map((stack) => stack.weight)
      const split = block.stacks.length > 1
      const style = split ? ({ '--backroom-row': weights.map((weight) => `minmax(0, ${weight}fr)`).join(' ') } as CSSProperties) : undefined
      return (
        <div key={block.key} data-row={block.row} className="@container">
          <div className={cn('grid items-start gap-4', split && ROW_AT[rowThreshold(weights)])} style={style}>
            {block.stacks.map((stack) => (
              <div key={stack.key} data-stack={stack.stack} className="@container min-w-0 space-y-4">{stack.cards.map(one)}</div>
            ))}
          </div>
        </div>
      )
    })
  }
  const aside = items.filter((item) => panelFor(item, hints, layout)?.aside)
  const main = (
    <>
      {before}
      {header}
      {all && tab !== null
        ? layout.tabs.map((candidate) => <div key={candidate.key} hidden={candidate.key !== tab} className="space-y-4">{draw(arrange(items, hints, layout, candidate.key), candidate.key)}</div>)
        : draw(arrange(items, hints, layout, tab), tab)}
    </>
  )
  // A layout that declares an aside keeps its main column under the same wrapper whether or not
  // the aside has anything to show now: an aside field a condition shows or hides would otherwise
  // remount the whole main column (its focus, drafts and uploads with it).
  if (!aside.length && !layout.panels.some((panel) => panel.aside)) return main
  return (
    <div className={cn('grid items-start gap-4', aside.length > 0 && 'lg:grid-cols-3')}>
      <div className={cn('min-w-0 space-y-4', aside.length > 0 && 'lg:col-span-2')}>{main}</div>
      {aside.length > 0 && <div className="@container min-w-0 space-y-4">{draw(cardsOf(aside, hints, layout), tab)}</div>}
    </div>
  )
}

/**
 * A panel's card: a title, its description, and its grid; a collapsed panel is a `<details>` (open
 * while it holds an error), and a collapsible one is a `<details>` that starts open.
 */
export function PanelCard({ panel, title, open, children }: { panel: FormPanel | null; title: string; open?: boolean; children: ReactNode }) {
  // A collapsed panel an error opened stays open while the error is fixed.
  const [opened, setOpened] = useState(false)
  if (open && !opened) setOpened(true)
  // A collapsible panel the person closed opens again when it holds a new error.
  const details = useRef<HTMLDetailsElement>(null)
  useEffect(() => {
    if (open && details.current) details.current.open = true
  }, [open])
  const body = (
    <>
      {panel?.description && <p className="-mt-2 mb-4 text-xs text-muted-foreground">{panel.description}</p>}
      <div className={cn('grid gap-x-5 gap-y-5', panelColumns(panel))}>{children}</div>
    </>
  )
  // A group is its grid alone: no card, heading or collapse, so it reads as part of what's around it.
  if (panel?.group) return <div data-group={panel.name} className={cn('grid gap-x-5 gap-y-5', panelColumns(panel))}>{children}</div>
  if (panel?.collapsed || panel?.collapsible) {
    return (
      <Card className="p-5">
        <details ref={details} data-collapsible={panel.collapsible || undefined} open={panel.collapsible || open || opened || undefined}>
          <summary className="mb-4 cursor-pointer text-sm font-semibold">{title}</summary>
          {body}
        </details>
      </Card>
    )
  }
  return (
    <Card className="p-5">
      {title && <h2 className="mb-4 text-sm font-semibold">{title}</h2>}
      {body}
    </Card>
  )
}
