// `{{tag}}`: a widget element on the backroom extension kit. `backroom:extension` wrote it once
// and never rewrites it: it is yours. The kit is described in backroom's docs/extensions.md.
import { defineElement, h } from '/vendor/backroom/kit/v1/kit.js'

defineElement('{{tag}}', {
  seam: 'widget',
  styles: `
    h3 { margin: 0 0 0.5rem; font-size: 0.875rem; }
    .stale { opacity: 0.6; }
    .error { color: #c0392b; }
  `,
  render(el) {
    const data = el.data
    // Switch on `data.kind`: one card shape per kind (`value`, `progress`, `chart`, `table`, `key_value`).
    const body =
      data.kind === 'value' ? String(data.value ?? '—')
      : data.kind === 'progress' ? `${data.value ?? '—'} / ${data.target}`
      : data.kind === 'key_value' ? data.entries.map((entry) => `${entry.label}: ${entry.value}`).join(', ')
      : data.kind === 'table' ? `${data.rows.length} rows`
      : `${data.series.length} series`
    el.shadowRoot.replaceChildren(
      h('section', null,
        h('h3', null, '{{class}}'),
        h('p', { class: el.loading ? 'stale' : null }, body),
        el.error ? h('p', { class: 'error', role: 'status' }, el.error.message) : null,
      ),
    )
  },
})
