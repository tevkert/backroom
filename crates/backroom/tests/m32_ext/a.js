// Test fixture: an entry module. Its helper is a sibling import.
import { label } from './helpers.js'

customElements.define('ext-a-field', class extends HTMLElement {
  connectedCallback() {
    this.textContent = label(this.value)
  }
})
