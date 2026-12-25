// Each line below must stay a type error (`npm run typecheck`): a loosened type turns its
// expect-error unused, which fails the check.
import type { Detail, Form, FormFields, Index } from '#types/orders.js'
import { reactFormElement, reactScreen } from '../src/react-element.js'

export function Composer({ form }: Form) {
  // @ts-expect-error: not a claimed field of the order's form.
  void form.fields.customer
  // @ts-expect-error: a warehouse is text, not a number.
  form.set('warehouse', 3)
  // @ts-expect-error: the status is never the form's to set.
  form.set('status', 'dispatched')
  return null
}

export function Board({ page }: Pick<Index, 'page'>) {
  const row = page.rows[0]
  // @ts-expect-error: not an index field of orders.
  void row?.values.notes
  // @ts-expect-error: not a row action of orders.
  if (row?.moves[0]?.action === 'ship') void 0
  return null
}

export function Review({ detail }: Pick<Detail, 'detail'>) {
  // @ts-expect-error: not a field of orders.
  void detail.fileUrl('invoice')
  return null
}

reactFormElement<FormFields>('types-composer', Composer)
// @ts-expect-error: a detail view doesn't get a page.
reactScreen('types-wrong-mode', 'detail', ({ page }: Pick<Index, 'page'>) => <p>{String(page)}</p>)
