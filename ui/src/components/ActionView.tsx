import type { ActionView as View } from '../api/types'
import { cardState, ItemCard } from './cards'
import { t } from '../i18n'

const IDLE = { pending: 'idle' as const, stale: false, fetchError: null }

/**
 * An action's structured result: the card body for its shape, in a bounded area
 * (at most 60 % of the viewport, scrolling inside). A `null` record cell reads "—".
 */
export function ActionView({ view, title: given }: { view: View; title?: string }) {
  const title = given ?? t('action.result')
  const shape = view.data.kind
  return (
    <div data-result-view className={`max-h-[60vh] overflow-auto text-left ${shape === 'chart' ? 'h-72' : ''}`}>
      <ItemCard meta={{ id: 'result', title, shape, ranges: [], range: null }} state={cardState({ data: view.data, records: view.records, actors: view.actors }, IDLE)} />
    </div>
  )
}
