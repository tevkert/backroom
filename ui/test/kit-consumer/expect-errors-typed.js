// Each line below must stay a type error once an element is typed by the generated aliases
// (`ui/test/fixtures/types/`): a loosened file or declaration turns its expect-error unused.
import { defineFormElement, defineScreen } from '/vendor/backroom/kit/v1/kit.js'
import { fakeForm, fakePage, fakeRecord, scenario } from '../../test-dist/kit/v1/testing.js'

/** @type {import('../fixtures/types/orders.js').CreateSpec} */
const compose = {
  render(el) {
    // @ts-expect-error: not a member of the create form.
    void el.form.fields.quantit
    // @ts-expect-error: an integer member takes a number or `{ digits }`, not text.
    el.form.set('quantity', '3')
    // @ts-expect-error: not a member of the create form.
    el.form.set('quantit', 3)
  },
}
defineFormElement('typed-compose-wrong', compose)

/** @type {import('../fixtures/types/kinds.js').BindingSpecs['Pricing']} */
const pricing = {
  render(el) {
    // @ts-expect-error: a decimal member takes its text, not a number.
    el.form.set('price', 1.5)
  },
}
defineFormElement('typed-pricing-wrong', pricing)

/** @type {import('../fixtures/types/orders.js').IndexSpec} */
const board = {
  mode: 'index',
  render(el) {
    const row = el.page.rows[0]
    // @ts-expect-error: not a value the board draws.
    void row.values.numbr
    // @ts-expect-error: not a row action of orders.
    if (row.moves[0].action === 'shipp') void 0
    // @ts-expect-error: a move takes no argument.
    void row.moves[0].run(1)
  },
}
defineScreen('typed-board-wrong', board)

/** @type {import('../fixtures/types/kinds.js').DetailSpec} */
const review = {
  mode: 'detail',
  render(el) {
    // @ts-expect-error: not a field of the record.
    el.detail.fileUrl('nope')
    // @ts-expect-error: not a record action of kinds.
    if (el.detail.record?.actions[0].action === 'ship') void 0
  },
}
defineScreen('typed-review-wrong', review)

/** @type {import('../../test-dist/kit/v1/testing.js').FakeForm<import('../fixtures/types/orders.js').CreateFields>} */
const form = fakeForm({ quantity: { value: 1 } })
// @ts-expect-error: a copy keeps its fake's members.
scenario(form, 'pending').set('quantit', 1)
// @ts-expect-error: not a member of the form.
scenario(form, 'missing', ['quantit'])
// @ts-expect-error: `missing` on a form names what is absent.
scenario(form, 'missing')
// @ts-expect-error: `pending` on a form takes no names.
scenario(form, 'pending', ['quantity'])
// @ts-expect-error: `stale` on a form takes no names.
scenario(form, 'stale', ['quantity'])

/** @type {import('../../test-dist/kit/v1/testing.js').FakePage<import('../fixtures/types/orders.js').IndexValues, import('../fixtures/types/orders.js').RowAction>} */
const page = fakePage([{ id: 1, values: { number: 'A-1' }, moves: [{ action: 'ship' }] }])
// @ts-expect-error: not a field or action of the page.
scenario(page, 'restricted', ['numbr'])
// @ts-expect-error: `restricted` on a page names what it takes away.
scenario(page, 'restricted')
// @ts-expect-error: `missing` on a page names what is absent.
scenario(page, 'missing')
// @ts-expect-error: `pending` takes no names.
scenario(page, 'pending', ['number'])
// @ts-expect-error: a copy keeps its fake's values.
void scenario(page, 'stale').rows[0].values.numbr

const detail = fakeRecord(/** @type {Partial<import('../fixtures/types/kinds.js').DetailValues>} */ ({ name: 'A' }), { actions: [{ action: 'inspect' }] })
// @ts-expect-error: not a field or action of the record.
scenario(detail, 'missing', ['nope'])
// @ts-expect-error: `stale` takes no names.
scenario(detail, 'stale', ['name'])
// @ts-expect-error: a copy keeps its fake's fields.
scenario(detail, 'pending').fileUrl('nope')
