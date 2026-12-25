// The note body's field element, written on the raw element contract (no kit): a text input in
// forms, plain text on the record page.
class NoteField extends HTMLElement {
  constructor() {
    super()
    this.attachShadow({ mode: 'open', delegatesFocus: true })
  }

  connectedCallback() {
    if (this.input) return this.update()
    this.shadowRoot.innerHTML = '<input type="text"><span></span>'
    this.input = this.shadowRoot.querySelector('input')
    this.text = this.shadowRoot.querySelector('span')
    this.input.addEventListener('input', () => {
      this.dispatchEvent(new CustomEvent('backroom-change', { detail: { value: this.input.value } }))
    })
    this.update()
  }

  update() {
    if (!this.input) return
    const value = this.value ?? ''
    if (this.shadowRoot.activeElement !== this.input) this.input.value = value
    this.input.hidden = Boolean(this.readOnly)
    this.input.disabled = Boolean(this.disabled)
    this.input.setAttribute('aria-label', this.context?.field ?? 'body')
    this.input.setAttribute('aria-invalid', String(Boolean(this.invalid)))
    this.text.hidden = !this.readOnly
    this.text.textContent = value
  }
}

for (const name of ['value', 'disabled', 'readOnly', 'invalid', 'context']) {
  Object.defineProperty(NoteField.prototype, name, {
    get() {
      return this[`_${name}`]
    },
    set(value) {
      this[`_${name}`] = value
      this.update()
    },
  })
}

customElements.define('note-field', NoteField)
