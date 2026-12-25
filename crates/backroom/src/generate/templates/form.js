// `{{tag}}`: a {{what}}
// on the backroom extension kit. `backroom:extension` wrote it once and never rewrites it: it is
// yours. Form elements are described in backroom's docs/extensions.md.
//
// A lazy entry module: backroom loads it when a form needs `{{tag}}`. Don't import it from your
// extension's eager module (that is another URL, and would run it a second time).
import { defineFormElement, h } from '/vendor/backroom/kit/v1/kit.js'

/** @typedef {import('/vendor/backroom/kit/v1/kit.js').FormElementSpec<{}>} Spec */
// After `backroom:extension --types <resource> --panel <id>`, replace the typedef above with:
// {{alias}}
/** @typedef {Parameters<Spec['render']>[0]} El */
/** @typedef {keyof El['form']['fields'] & string} Name */
/** @typedef {Parameters<El['form']['set']>[1]} Value */
/** @typedef {import('/vendor/backroom/kit/v1/kit.js').FormFieldState} Entry */
/** @typedef {{ name: Name, kind: string, row: HTMLElement, label: HTMLElement, control: HTMLInputElement | HTMLSelectElement, list: HTMLElement | null, error: HTMLElement, enumValues: unknown[], asked: number }} Part */

/** Each element's container and its controls, by member name. @type {WeakMap<HTMLElement, { box: HTMLElement, parts: Map<string, Part> }>} */
const drawn = new WeakMap()

const STYLES = `
  :host { display: block; }
  .fields { display: grid; gap: 1rem; grid-template-columns: repeat(auto-fit, minmax(12rem, 1fr)); }
  .part { display: flex; flex-direction: column; gap: 0.375rem; font-size: 0.875rem; }
  .name { font-weight: 500; }
  input, select { height: 2rem; padding: 0 0.5rem; border: 1px solid var(--input, #ccc); border-radius: 0.375rem; background: var(--background, #fff); color: var(--foreground, #111); font: inherit; }
  input[type='checkbox'] { height: 1rem; width: 1rem; }
  [aria-invalid='true'] { border-color: var(--critical, #c0392b); }
  .error { color: var(--critical, #c0392b); font-size: 0.75rem; }
  .error:empty { display: none; }
  [role='listbox'] { margin: 0; padding: 0; list-style: none; }
  [role='listbox'] button { all: unset; cursor: pointer; padding: 0.125rem 0.25rem; }
`

/** A value as text: an integer beyond 2^53 arrives as `{ digits }`. */
function text(/** @type {unknown} */ value) {
  if (value === null || value === undefined) return ''
  if (typeof value === 'object' && typeof (/** @type {{ digits?: unknown }} */ (value).digits) === 'string') return /** @type {{ digits: string }} */ (value).digits
  return String(value)
}

/** A value's identity, so `{ digits }` and an enum's value compare. */
function key(/** @type {unknown} */ value) {
  return value !== null && typeof value === 'object' ? text(value) : JSON.stringify(value)
}

/** A member's ids: the name with every character outside `[A-Za-z0-9_-]` spelled out, after a
 * prefix of its own for the control and for the error, so no member's control takes another's error id. */
function idsOf(/** @type {string} */ name) {
  const spelled = [...name].map((c) => (/[A-Za-z0-9_-]/.test(c) ? c : `.${c.codePointAt(0)?.toString(16)}.`)).join('')
  return { control: `c-${spelled}`, error: `e-${spelled}` }
}

/** An enum value's title, where the schema gives one (a titled `oneOf`), else the value itself. */
function titleOf(/** @type {Entry['schema']} */ schema, /** @type {unknown} */ value) {
  const branches = /** @type {{ oneOf?: unknown }} */ (schema).oneOf
  const branch = Array.isArray(branches)
    ? branches.find((one) => one !== null && typeof one === 'object' && 'const' in one && key(one.const) === key(value))
    : undefined
  return typeof branch?.title === 'string' ? branch.title : text(value)
}

/** Which control a member gets, from its schema: declared choices first, in the order backroom reads them. */
function kindOf(/** @type {Entry['schema']} */ schema) {
  const hints = schema['x-admin'] ?? {}
  const type = schema.type
  if (hints.options === 'dynamic' || hints.relation) return 'choice'
  if (Array.isArray(schema.enum)) return 'enum'
  if (Array.isArray(type) ? type.includes('boolean') : type === 'boolean') {
    return Array.isArray(type) && type.includes('null') ? 'yes-no' : 'checkbox'
  }
  return 'text'
}

/** The control for `entry`, wired to the latest `form` (a new snapshot arrives after each change). */
function build(/** @type {El} */ el, /** @type {Name} */ name, /** @type {Entry} */ entry) {
  const kind = kindOf(entry.schema)
  const ids = idsOf(name)
  const error = h('span', { class: 'error', id: ids.error })
  /** @type {Part} */
  const part = { name, kind, row: h('div'), label: h('label', { class: 'name', for: ids.control }), control: h('input'), list: null, error, enumValues: [], asked: 0 }
  const set = (/** @type {unknown} */ value) => el.form.set(name, /** @type {Value} */ (value))
  if (kind === 'enum') {
    // Options are indexes into the schema's values, so an integer or `{ digits }` comes back exact.
    part.enumValues = (entry.schema.enum ?? []).filter((value) => value !== null)
    const select = h('select', { onchange: () => set(select.value === '' ? undefined : part.enumValues[Number(select.value)]) },
      h('option', { value: '' }, '—'),
      part.enumValues.map((value, index) => h('option', { value: String(index) }, titleOf(entry.schema, value))),
    )
    part.control = select
  } else if (kind === 'yes-no') {
    const select = h('select', { onchange: () => set(select.value === '' ? null : select.value === 'true') },
      h('option', { value: '' }, '—'), h('option', { value: 'true' }, 'Yes'), h('option', { value: 'false' }, 'No'))
    part.control = select
  } else if (kind === 'checkbox') {
    const box = h('input', { type: 'checkbox', onchange: () => set(box.checked) })
    part.control = box
  } else if (kind === 'choice') {
    // A belongs-to or provider field: type to read its choices, pick one to set its value.
    const list = h('ul', { role: 'listbox' })
    const input = h('input', {
      autocomplete: 'off',
      oninput: async () => {
        const asked = ++part.asked
        const reply = await el.form.options(name, input.value)
        if (asked !== part.asked || !reply.ok) return
        list.replaceChildren(...reply.choices.map((choice) =>
          h('li', { role: 'option' }, h('button', { type: 'button', onclick: () => {
            if (set(choice.value).ok) input.value = choice.label
            list.replaceChildren()
          } }, choice.label))))
      },
    })
    part.control = input
    part.list = list
  } else {
    const input = h('input', { autocomplete: 'off', oninput: () => el.form.setDraft(name, input.value) })
    part.control = input
  }
  part.control.dataset.field = name
  part.control.id = ids.control
  part.control.setAttribute('aria-describedby', error.id)
  // The label names its control alone; a belongs-to's choices and the error sit beside them.
  part.row = h('div', { class: 'part' }, part.label, part.control, part.list, error)
  return part
}

/** Shows `entry` in `part`, never under the cursor. */
function show(/** @type {El} */ el, /** @type {Part} */ part, /** @type {Entry} */ entry) {
  const { control } = part
  part.label.textContent = entry.label
  control.disabled = !entry.writable || el.form.busy
  control.setAttribute('aria-invalid', String(entry.errors.length > 0))
  part.error.textContent = entry.errors.map((problem) => problem.message).join(' ')
  if (el.shadowRoot.activeElement === control) return
  if (part.kind === 'enum') {
    const index = part.enumValues.findIndex((value) => key(value) === key(entry.value))
    control.value = index < 0 ? '' : String(index)
  } else if (part.kind === 'yes-no') {
    control.value = typeof entry.value === 'boolean' ? String(entry.value) : ''
  } else if (part.kind === 'checkbox') {
    /** @type {HTMLInputElement} */ (control).checked = entry.value === true
  } else if (part.kind === 'choice') {
    control.value = entry.choiceLabel ?? text(entry.value)
  } else {
    control.value = entry.draft ?? text(entry.value)
  }
}

/** @type {Spec} */
const spec = {
  styles: STYLES,
  render(el) {
    const fields = el.form.fields
    const names = /** @type {Name[]} */ (Object.keys(fields))
    let mine = drawn.get(el)
    if (!mine) {
      mine = { box: h('div', { class: 'fields' }), parts: new Map() }
      drawn.set(el, mine)
    }
    const { box, parts } = mine
    if (box.parentNode !== el.shadowRoot) el.shadowRoot.replaceChildren(box)
    // Members come and go (a condition changed): their rows are added and removed in place, in the
    // form's order, so the control being typed in keeps its focus, selection and text.
    for (const [name, part] of parts) {
      if (!Object.hasOwn(fields, name)) {
        part.row.remove()
        parts.delete(name)
      }
    }
    for (const [index, name] of names.entries()) {
      const entry = /** @type {Entry} */ (fields[name])
      let part = parts.get(name)
      if (!part) {
        part = build(el, name, entry)
        parts.set(name, part)
      }
      const here = box.children[index]
      if (here !== part.row) box.insertBefore(part.row, here ?? null)
      show(el, part, entry)
    }
  },
  // Backroom asks for a member's control after a save it refused: say whether focus landed.
  focus(el, name) {
    // Matched by its attribute, so a name needn't be a valid CSS selector.
    const control = [...el.shadowRoot.querySelectorAll('[data-field]')].find((node) => node.getAttribute('data-field') === name)
    if (!(control instanceof HTMLElement) || /** @type {HTMLInputElement} */ (control).disabled) return false
    control.focus()
    return el.shadowRoot.activeElement === control
  },
}

defineFormElement('{{tag}}', spec)
