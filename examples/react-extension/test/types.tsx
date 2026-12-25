// Each line below must stay a type error (`npm run typecheck`): a loosened type turns its
// expect-error unused, which fails the check.
import type { Detail } from '#types/products.js'
import { reactScreen } from '../src/react-element.js'

type Props = Pick<Detail, 'detail' | 'refresh' | 'context' | 'host'>

export function Misspelled({ detail }: Props) {
  const record = detail.record
  if (!record) return null
  // @ts-expect-error: not a field of products.
  void record.values.cost_cent
  // @ts-expect-error: not a record action of products.
  if (record.actions[0].action === 'restok') void 0
  // @ts-expect-error: a move takes no argument.
  void record.actions[0].run(1)
  // @ts-expect-error: not a readable field of products.
  void detail.fileUrl('nope')
  return <p>{record.values.name}</p>
}

export function OnlyItsProps(props: Props) {
  // @ts-expect-error: `fileUrl` is the snapshot's, not the view's.
  void props.fileUrl
  // @ts-expect-error: the glue calls `ready`; a view doesn't get it.
  void props.ready
  return null
}

// @ts-expect-error: an index view doesn't get a record's snapshot.
reactScreen('types-wrong-mode', 'index', ({ detail }: Props) => <p>{String(detail)}</p>)
