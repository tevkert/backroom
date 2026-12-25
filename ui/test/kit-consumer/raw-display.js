// A raw display element that never imports the kit, typing its properties through `abi.d.ts` alone.
class ConsumerRawDisplay extends HTMLElement {
  /** @type {import('../../test-dist/kit/v1/abi.js').DisplayElementProps['value']} */
  value = null
  /** @type {string | null} */
  label = null
  /** @type {import('../../test-dist/kit/v1/abi.js').DisplayHostV1 | undefined} */
  host
  /** @type {import('../../test-dist/kit/v1/abi.js').DisplayContext | undefined} */
  context

  connectedCallback() {
    const style = document.createElement('style')
    style.nonce = this.host?.nonce ?? ''
    this.append(style, String(this.label ?? this.value ?? ''), this.context?.placement ?? '')
  }
}
customElements.define('consumer-raw-display', ConsumerRawDisplay)
