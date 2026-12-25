// The demo's field elements, on backroom's extension kit: a stock stepper, a color swatch, an image
// drop zone and a hold reason with quick picks. Each is a form control, or (`readOnly`) the record
// page's value. The kit declares the field properties, batches renders and styles the shadow root;
// each element keeps its parts in a `WeakMap`, never in fields of its own.
import { defineElement, emitChange, h } from '/vendor/backroom/kit/v1/kit.js'
import { count, say } from './words.js'

/** A host call's refusal, as a toast. */
const refused = (el, error) => el.host.toast({ message: error?.message ?? String(error), tone: 'warning' })

const stocks = new WeakMap()

/** `Product::stock`: a stepper over a bar out of 500 units. */
defineElement('demo-stock', {
  seam: 'field',
  render(el, { first }) {
    if (first) {
      const step = (delta) => emitChange(el, Math.max(0, (Number(el.value) || 0) + delta))
      const input = h('input', {
        type: 'number',
        min: '0',
        step: '1',
        inputmode: 'numeric',
        oninput: () => {
          const next = Number(input.value)
          const valid = input.value !== '' && Number.isInteger(next) && next >= 0
          input.setAttribute('aria-invalid', String(!valid || Boolean(el.invalid)))
          if (valid) emitChange(el, next)
        },
      })
      const less = h('button', { type: 'button', 'aria-label': say('one_less'), onclick: () => step(-1) }, '−')
      const more = h('button', { type: 'button', 'aria-label': say('one_more'), onclick: () => step(1) }, '+')
      const parts = { input, less, more, stepper: h('div', { class: 'stepper' }, less, input, more), fill: h('span', { class: 'fill' }), caption: h('span', { class: 'muted' }) }
      stocks.set(el, parts)
      el.shadowRoot.replaceChildren(h('div', { class: 'stock' }, parts.stepper, h('div', { class: 'bar' }, parts.fill), parts.caption))
    }
    const { input, less, more, stepper, fill, caption } = stocks.get(el)
    const stock = Number(el.value) || 0
    stepper.hidden = Boolean(el.readOnly)
    for (const control of [input, less, more]) control.disabled = Boolean(el.disabled)
    input.required = Boolean(el.required)
    input.setAttribute('aria-label', el.context?.field ?? 'stock')
    const locallyInvalid = input.value !== '' && (!Number.isInteger(Number(input.value)) || Number(input.value) < 0)
    input.setAttribute('aria-invalid', String(Boolean(el.invalid) || locallyInvalid))
    // Never under the cursor: the field shows what the person types.
    if (el.shadowRoot.activeElement !== input) input.value = el.value === null || el.value === undefined ? '' : String(el.value)
    fill.style.width = `${Math.min(100, stock / 5)}%`
    fill.dataset.tone = stock === 0 ? 'critical' : stock < 10 ? 'warning' : 'positive'
    caption.textContent = say('of_stock', { count: count(stock) })
  },
})

/** The computed `color`: a swatch beside its name (a detail value). */
defineElement('demo-swatch', {
  seam: 'field',
  render(el, { first }) {
    if (first) el.shadowRoot.replaceChildren(h('span', { class: 'row' }, h('span', { class: 'swatch', 'aria-hidden': 'true' }), h('span', { class: 'name' })))
    const dot = /** @type {HTMLElement} */ (el.shadowRoot.querySelector('.swatch'))
    const name = /** @type {HTMLElement} */ (el.shadowRoot.querySelector('.name'))
    const color = typeof el.value === 'string' ? el.value : ''
    const known = color !== '' && CSS.supports('color', color)
    dot.hidden = !known
    if (known) dot.style.background = color
    name.textContent = color || '—'
  },
})

const images = new WeakMap()

/** `Product::image`: a drop zone that uploads with `host.upload` and sends `{ upload }`. */
defineElement('demo-image', {
  seam: 'field',
  render(el, { first }) {
    if (first) {
      /** @type {{ uploading: string | null, chosen: string | null }} */
      const state = { uploading: null, chosen: null }
      // Without `upload` (a host for a non-file field, or the record page) it only shows the value.
      const fixed = () => Boolean(el.readOnly || el.disabled) || !('upload' in el.host)
      const take = async (file) => {
        if (!file || fixed() || !('upload' in el.host)) return
        state.uploading = file.name
        paint(el)
        try {
          const receipt = await el.host.upload(file)
          state.chosen = receipt.name ?? file.name
          emitChange(el, { upload: receipt.upload })
        } catch (error) {
          refused(el, error)
        } finally {
          state.uploading = null
          paint(el)
        }
      }
      const file = h('input', { type: 'file', accept: 'image/*', hidden: true, onchange: () => take(file.files?.[0]) })
      const zone = h(
        'div',
        {
          class: 'drop',
          ondragover: (event) => {
            if (fixed()) return
            event.preventDefault()
            zone.dataset.over = ''
          },
          ondragleave: () => delete zone.dataset.over,
          ondrop: (event) => {
            event.preventDefault()
            delete zone.dataset.over
            take(event.dataTransfer?.files?.[0])
          },
        },
      )
      const parts = {
        state,
        fixed,
        status: h('span', { class: 'muted', role: 'status' }),
        choose: h('button', { type: 'button', onclick: () => file.click() }, say('choose_image')),
        clear: h('button', { type: 'button', class: 'link', onclick: () => emitChange(el, null) }, say('remove')),
      }
      zone.append(parts.status, parts.choose, parts.clear, file)
      images.set(el, parts)
      el.shadowRoot.replaceChildren(zone)
    }
    paint(el)
  },
})

/** Draws the drop zone from the value and the upload in flight (also between renders). */
function paint(el) {
  const { state, fixed, status, choose, clear } = images.get(el)
  const value = el.value
  const name = value && typeof value === 'object' ? (value.upload ? state.chosen : value.name) : null
  status.textContent = state.uploading ? say('uploading', { name: state.uploading }) : (name ?? (fixed() ? say('no_image') : say('drop_image')))
  choose.hidden = fixed()
  choose.disabled = Boolean(state.uploading)
  clear.hidden = fixed() || !name
}

const REASONS = ['Address check', 'Payment review', 'Out of stock', 'Customer asked']

/** `hold`'s `reason`: quick picks beside free text. */
defineElement('demo-reason', {
  seam: 'field',
  render(el, { first }) {
    if (first) {
      const chips = REASONS.map((reason) => h('button', { type: 'button', class: 'chip', onclick: () => emitChange(el, reason) }, reason))
      const input = h('input', { type: 'text', placeholder: say('write_one'), oninput: () => emitChange(el, input.value) })
      el.shadowRoot.replaceChildren(h('div', { class: 'reason' }, h('div', { class: 'chips' }, chips), input))
    }
    const value = typeof el.value === 'string' ? el.value : ''
    for (const chip of el.shadowRoot.querySelectorAll('.chip')) {
      chip.setAttribute('aria-pressed', String(chip.textContent === value))
      chip.toggleAttribute('disabled', Boolean(el.disabled || el.readOnly))
    }
    const input = /** @type {HTMLInputElement} */ (el.shadowRoot.querySelector('input'))
    input.disabled = Boolean(el.disabled)
    input.readOnly = Boolean(el.readOnly)
    input.required = Boolean(el.required)
    input.setAttribute('aria-label', el.context?.field ?? 'reason')
    input.setAttribute('aria-invalid', String(Boolean(el.invalid)))
    if (el.shadowRoot.activeElement !== input) input.value = value
  },
})
