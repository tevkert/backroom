// Each line below must stay a type error: a loosened declaration turns its expect-error unused.
import { defineFormElement } from '/vendor/backroom/kit/v1/kit.js'

/** @typedef {{ price: string | null, quantity: number }} Pricing */

/** @type {import('../../test-dist/kit/v1/abi.js').FormElementSpec<{}, Pricing>} */
const spec = {
  render(el) {
    // @ts-expect-error: a field name is a string.
    el.form.set(1, 'x')
    // @ts-expect-error: not a member of the form.
    el.form.submit()
    // @ts-expect-error: not a field of the map.
    el.form.set('prise', '1.00')
    // @ts-expect-error: not a field of the map.
    void el.form.fields.prise
    // @ts-expect-error: a quantity is a number.
    el.form.set('quantity', 'three')
    // @ts-expect-error: the form is read-only for the element.
    el.form = el.form
  },
}
defineFormElement('consumer-form-wrong', spec)
