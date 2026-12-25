// Each line below must stay a type error: a loosened declaration turns its expect-error unused.
import { defineScreen } from '/vendor/backroom/kit/v1/kit.js'

/** @typedef {{ title: string, status: 'draft' | 'published' }} Article */

/** @type {import('../../test-dist/kit/v1/abi.js').ScreenSpec<'index', {}, Article, 'publish'>} */
const board = {
  mode: 'index',
  render(el) {
    const row = el.page.rows[0]
    // @ts-expect-error: not a value of the row.
    void row.values.titel
    // @ts-expect-error: not an action of the board.
    if (row.moves[0].action === 'publsh') void 0
    // @ts-expect-error: a move takes no argument.
    void row.moves[0].run(1)
    // @ts-expect-error: an index screen has no record snapshot.
    void el.detail
    // @ts-expect-error: the page is read-only for the element.
    el.page = el.page
  },
}
defineScreen('consumer-board-wrong', board)

/** @type {import('../../test-dist/kit/v1/abi.js').ScreenSpec<'detail', {}, Article>} */
const review = {
  mode: 'detail',
  render(el) {
    // @ts-expect-error: not a field of the record.
    el.detail.fileUrl('contract')
    // @ts-expect-error: a detail screen has no page.
    void el.page
  },
}
defineScreen('consumer-review-wrong', review)

// @ts-expect-error: a form screen is a form element, defined with `defineFormElement`.
defineScreen('consumer-form-screen', { mode: 'edit', render() {} })
