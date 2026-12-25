// The demo's Products record body: a sheet with the name, price and stock, the unit cost when the
// viewer may read it, the product's image and its actions. Typed by the declarations
// `backroom:extension --types products --panel main` wrote, so a misspelled field or action
// doesn't compile.
import { useEffect, useState } from 'react'
import type { MoveResult } from '/vendor/backroom/kit/v1/kit.js'
import type { Detail } from '#types/products.js'
import { reactScreen } from './react-element.js'

type Props = Pick<Detail, 'detail' | 'refresh' | 'context' | 'host'>

const styles = `
.sheet { font: inherit; font-size: 0.875rem; color: var(--foreground); display: grid; gap: 0.75rem; }
.card { display: flex; gap: 1rem; align-items: center; padding: 1rem 1.25rem; border: 1px solid var(--border); border-radius: 0.5rem; background: var(--surface); }
.card img { width: 4.5rem; height: 4.5rem; object-fit: cover; border-radius: 0.375rem; border: 1px solid var(--border); background: var(--muted); }
.card h2 { margin: 0 0 0.375rem; font-size: 1rem; font-weight: 600; line-height: 1.3; }
dl { display: grid; grid-template-columns: max-content auto; gap: 0.25rem 0.875rem; margin: 0; }
dt { color: var(--muted-foreground); }
dd { margin: 0; font-variant-numeric: tabular-nums; font-weight: 500; }
.actions { display: flex; flex-wrap: wrap; gap: 0.5rem; }
button { height: 2rem; padding: 0 0.75rem; border-radius: 0.375rem; border: 1px solid var(--input); background: var(--surface); color: var(--foreground); font: inherit; font-size: 0.8125rem; font-weight: 500; cursor: pointer; }
button:hover:not(:disabled) { background: var(--muted); }
button:disabled { opacity: 0.5; cursor: not-allowed; }
.status-row { display: inline-flex; align-items: center; gap: 0.5rem; justify-self: start; padding: 0.25rem 0.625rem; border-radius: 0.375rem; border: 1px solid var(--border); background: var(--muted); color: var(--muted-foreground); font-size: 0.8125rem; }
.status-row p { margin: 0; }
.status-row .dismiss { height: auto; padding: 0 0.125rem; border: 0; background: transparent; color: var(--muted-foreground); font-size: 0.875rem; line-height: 1; }
.status-row .dismiss:hover { color: var(--foreground); background: transparent; }
[role="status"]:empty { display: none; }
`

/** A whole number as its digits, even past 2^53. */
const digits = (value: number | { readonly digits: string }) => (typeof value === 'object' ? value.digits : String(value))

/** A decimal euro string padded to two fraction digits without binary-float rounding. */
function eurosDecimal(value: string | number): string {
  const text = String(value).trim()
  const match = /^(-?)(\d+)(?:\.(\d+))?$/.exec(text)
  if (!match) return `€${text}`
  const [, sign, whole, frac = ''] = match
  const padded = frac.length >= 2 ? frac : frac.padEnd(2, '0')
  return `${sign}€${whole}.${padded}`
}

/** Cents as euros, exactly: the digits are split, never divided. */
function euros(cents: number | { readonly digits: string }) {
  const text = digits(cents)
  const negative = text.startsWith('-')
  const whole = (negative ? text.slice(1) : text).padStart(3, '0')
  return `${negative ? '-' : ''}€${whole.slice(0, -2)}.${whole.slice(-2)}`
}

/** What a finished move says; nothing for a cancelled one. */
function said(result: MoveResult): string {
  switch (result.kind) {
    case 'done': {
      const status = result.outcome.status
      if (status === 'completed') return 'Done.'
      if (status === 'pending_approval') return 'Waiting for approval.'
      if (status === 'queued') return 'Queued.'
      return `Done (${status}).`
    }
    case 'refused':
      return `Not run (${result.code}).`
    case 'failed':
      return result.message
    case 'cancelled':
      return ''
  }
}

function ProductSheet({ detail, context }: Props) {
  // The last move's outcome. The host reads the record again after a completed write, so the
  // sheet never refreshes itself. Cleared when navigating to another record.
  const [outcome, setOutcome] = useState('')
  const recordId = detail.record?.id
  useEffect(() => {
    setOutcome('')
  }, [recordId])
  const theme = context.theme
  if (detail.state === 'loading') {
    return (
      <div className="sheet" data-theme={theme}>
        <p role="status">Loading the product…</p>
      </div>
    )
  }
  const record = detail.record
  if (!record) {
    // A failed read, or a record this viewer may no longer see.
    return (
      <div className="sheet" data-theme={theme}>
        <p role="alert">{detail.error?.message ?? 'This product can’t be shown.'}</p>
      </div>
    )
  }
  const { name, price, stock, cost_cents: cost } = record.values
  const image = detail.fileUrl('image')
  return (
    <div className="sheet" data-theme={theme}>
      <section className="card" aria-label="Product">
        {image ? <img src={image} alt="" /> : null}
        <div>
          <h2>{name}</h2>
          <dl>
            {price !== undefined ? (
              <>
                <dt>Price</dt>
                <dd>{eurosDecimal(price)}</dd>
              </>
            ) : null}
            {stock !== undefined ? (
              <>
                <dt>In stock</dt>
                <dd>{digits(stock)}</dd>
              </>
            ) : null}
            {cost !== undefined ? (
              <>
                <dt>Unit cost</dt>
                <dd data-field="cost_cents">{euros(cost)}</dd>
              </>
            ) : null}
          </dl>
        </div>
      </section>
      <div className="actions">
        {record.actions.map((move) => (
          <button
            key={move.action}
            type="button"
            disabled={move.refusal !== null}
            title={move.refusal ?? ''}
            onClick={async () => setOutcome(said(await move.run()))}
          >
            {move.label}
          </button>
        ))}
      </div>
      {outcome ? (
        <div className="status-row">
          <p role="status">{outcome}</p>
          <button type="button" className="dismiss" aria-label="Dismiss" onClick={() => setOutcome('')}>×</button>
        </div>
      ) : (
        <p role="status" />
      )}
    </div>
  )
}

reactScreen('catalog-product-sheet', 'detail', ProductSheet, { styles })
