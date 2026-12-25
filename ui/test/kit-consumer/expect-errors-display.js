// Each line below must stay a type error: a loosened display declaration turns its expect-error unused.
import { defineDisplay } from '/vendor/backroom/kit/v1/kit.js'

defineDisplay('consumer-display-wrong', {
  // @ts-expect-error: a display spec has no seam.
  seam: 'field',
  render(el) {
    // @ts-expect-error: a display host has no api.
    void el.host.api
    // @ts-expect-error: a display context has no mode.
    void el.context.mode
    // @ts-expect-error: a display element's value is read-only.
    el.value = 1
  },
})

/** @type {import('/vendor/backroom/kit/v1/kit.js').DisplayPlacement} */
// @ts-expect-error: not a placement.
export const where = 'header'
