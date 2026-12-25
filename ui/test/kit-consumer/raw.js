// A raw element that never imports the kit, typing its host through `abi.d.ts` alone.
class ConsumerRaw extends HTMLElement {
  /** @type {import('../../test-dist/kit/v1/abi.js').BackroomHostV1 | undefined} */
  host

  connectedCallback() {
    this.host?.toast({ message: 'connected', tone: 'info' })
    void this.host?.api('/resources/orders/count').then((response) => response.json())
  }
}
customElements.define('consumer-raw', ConsumerRaw)
