import { ChevronLeft, ChevronRight } from 'lucide-react'
import { useEffect, useState } from 'react'
import { Button } from './ui'
import { t } from '../i18n'

/** How many slots a numbered pager keeps once the pages outnumber them. */
const SLOTS = 7

/**
 * The page buttons around `current`, always `SLOTS` of them once there are more pages than that:
 * `1 2 3 4 5 … 20`, `1 … 9 10 11 … 20`, `1 … 16 17 18 19 20`. A fixed count of equal-width slots
 * keeps the bar's width, and so Previous, Next and the button under the pointer, where they are
 * while the viewer steps through the pages.
 */
export function pageList(current: number, total: number): (number | '…')[] {
  if (total <= SLOTS) return Array.from({ length: total }, (_, index) => index + 1)
  const page = Math.min(Math.max(current, 1), total)
  const range = (from: number, to: number) => Array.from({ length: to - from + 1 }, (_, index) => from + index)
  if (page <= 4) return [...range(1, 5), '…', total]
  if (page >= total - 3) return [1, '…', ...range(total - 4, total)]
  return [1, '…', page - 1, page, page + 1, '…', total]
}

/**
 * Previous / Next around numbered pages when the total is known, else around "Page n".
 *
 * `loading`: the shown rows are still the previous page's. The button that asked for this page is
 * marked busy (`aria-busy`, and an underline) until they are replaced, so the click is answered on
 * the control at once, wherever the rest of the card is.
 */
export function Pager({ page, pages, hasNext, onPage, loading = false }: { page: number; pages: number | null; hasNext: boolean; onPage: (page: number) => void; loading?: boolean }) {
  // Every slot is as wide as the widest page number, so no slot changes width between pages.
  const slot = pages !== null && pages >= 1000 ? 'w-11 max-sm:w-9' : pages !== null && pages >= 100 ? 'w-9 max-sm:w-8' : 'w-8 max-sm:w-7'
  // Which control was clicked, and the page it asked for: it is busy while that page loads.
  const [clicked, setClicked] = useState<{ control: 'previous' | 'next' | number; page: number } | null>(null)
  // Forgotten once nothing loads (a cached page loads at once), so a later load it didn't start
  // never marks it.
  useEffect(() => {
    if (!loading && clicked) setClicked(null)
  }, [loading, clicked])
  const busy = (control: 'previous' | 'next' | number) => (loading && clicked?.control === control && clicked.page === page ? { 'aria-busy': true, 'data-busy': '' } : {})
  const go = (control: 'previous' | 'next' | number, target: number) => {
    setClicked({ control, page: target })
    onPage(target)
  }
  return (
    <div className="flex items-center gap-1.5 max-sm:gap-0.5">
      <Button size="icon" variant="outline" className="max-sm:size-7" aria-label={t('list.previous_page')} disabled={page <= 1} onClick={() => go('previous', page - 1)} {...busy('previous')}><ChevronLeft /></Button>
      {pages !== null ? (
        pageList(page, pages).map((entry, index) =>
          entry === '…' ? (
            <span key={`gap-${index}`} data-page-slot aria-hidden className={`inline-flex ${slot} shrink-0 justify-center text-muted-foreground`}>…</span>
          ) : (
            <Button
              key={`slot-${index}`}
              data-page-slot
              size="sm"
              variant={entry === page ? 'default' : 'ghost'}
              aria-current={entry === page ? 'page' : undefined}
              className={`${slot} shrink-0 px-0 tabular-nums`}
              onClick={() => go(entry, entry)}
              {...busy(entry)}
            >
              {entry}
            </Button>
          ),
        )
      ) : (
        <span className="px-1.5 text-muted-foreground tabular-nums">{t('list.page', { page })}</span>
      )}
      <Button size="icon" variant="outline" className="max-sm:size-7" aria-label={t('list.next_page')} disabled={!hasNext} onClick={() => go('next', page + 1)} {...busy('next')}><ChevronRight /></Button>
    </div>
  )
}
