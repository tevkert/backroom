// Each line below must stay a type error: a loosened declaration turns its expect-error unused.
import { defineElement } from '/vendor/backroom/kit/v1/kit.js'

defineElement('consumer-wrong', {
  seam: 'widget',
  render(el) {
    // @ts-expect-error: not a toast tone.
    el.host.toast({ message: 'x', tone: 'loud' })
    // @ts-expect-error: a widget's host has no upload.
    void el.host.upload
    // @ts-expect-error: not a property of the widget seam.
    void el.value
  },
})

defineElement('consumer-undeclared', {
  props: ['size'],
  render(el) {
    // @ts-expect-error: `render` reads a property the spec doesn't declare.
    void el.colour
  },
})

/** @param {import('../../test-dist/kit/v1/abi.js').FieldHostV1} host */
export function upload(host) {
  // @ts-expect-error: upload takes a File.
  void host.upload('not a file')
}
