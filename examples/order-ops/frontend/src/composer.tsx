// The Orders form's body on create and edit: the product (searched as the person types), the
// quantity and the warehouse, with an estimate of the base order. Everything else on the form
// (customer, reference, notes, the delivery note and the extra lines) stays backroom's own,
// below it. Typed by the declarations `backroom:extension --types orders --panel main` wrote.
import { useEffect, useRef, useState } from 'react'
import { paths, type FormChoice, type FormValue } from '/vendor/backroom/kit/v1/kit.js'
import type { Form, FormFields } from '#types/orders.js'
import { reactFormElement } from './react-element.js'

const styles = `
:host { display: block; }
.composer { display: grid; gap: 1rem; grid-template-columns: repeat(auto-fit, minmax(12rem, 1fr)); font-size: 0.875rem; color: var(--foreground); }
.composer[data-theme="dark"] { color-scheme: dark; }
label, .part { display: flex; flex-direction: column; gap: 0.375rem; position: relative; }
.name { font-weight: 500; }
input, select { height: 2rem; padding: 0 0.5rem; border: 1px solid var(--input); border-radius: 0.375rem; background: var(--background); color: var(--foreground); font: inherit; }
input:disabled, select:disabled { opacity: 0.6; }
[aria-invalid="true"] { border-color: var(--critical); }
.error { color: var(--critical); font-size: 0.75rem; font-weight: 500; }
ul[role="listbox"] { position: absolute; top: 100%; left: 0; right: 0; z-index: 1; margin: 0.25rem 0 0; padding: 0.25rem; list-style: none; border: 1px solid var(--border); border-radius: 0.375rem; background: var(--surface); }
li[role="option"] { padding: 0.25rem 0.5rem; border-radius: 0.25rem; cursor: pointer; }
li[role="option"]:hover, li[role="option"][aria-selected="true"] { background: var(--muted); }
li[role="option"][data-current] { font-weight: 600; }
.estimate, .problems { grid-column: 1 / -1; margin: 0; }
.estimate { color: var(--muted-foreground); }
.problems { color: var(--critical); }
`

type Props = Form

/** A form value as the input shows it. */
function shown(value: FormValue | undefined): string {
  if (value === null || value === undefined) return ''
  if (typeof value === 'object' && 'digits' in value) return value.digits
  return typeof value === 'object' ? '' : String(value)
}

/** A whole quantity, or `null` for anything else. */
function wholeQuantity(value: FormValue | undefined): number | null {
  const text = shown(value)
  return /^\d+$/.test(text) ? Number(text) : null
}

/** `price` (decimal text) × `quantity` in euros, worked out on exact cents. */
export function estimateText(price: string, quantity: number, locale: string): string | null {
  const found = /^(\d+)(?:\.(\d{1,2}))?$/.exec(price.trim())
  if (!found) return null
  const cents = (BigInt(found[1]) * 100n + BigInt((found[2] ?? '').padEnd(2, '0'))) * BigInt(quantity)
  const whole = cents / 100n
  const rest = (cents % 100n).toString().padStart(2, '0')
  let amount = `€${whole}.${rest}`
  try {
    amount = new Intl.NumberFormat(locale, { style: 'currency', currency: 'EUR' }).format(Number(`${whole}.${rest}`))
  } catch {
    // An unknown locale keeps the plain figure.
  }
  return `Estimate for the base order, before discounts: ${amount}`
}

/** The errors of one entry, under its control. */
function Errors({ id, errors }: { id: string; errors: readonly { readonly message: string }[] }) {
  return errors.length ? (
    <span className="error" id={id}>
      {errors.map((problem) => problem.message).join(' ')}
    </span>
  ) : null
}

/**
 * The product: a search over the products the form offers; a choice sets the field. From the
 * keyboard, ArrowDown and ArrowUp move the active option (`aria-activedescendant`), Enter chooses
 * it and Escape closes the list. Tab chooses the active option, or else the one whose name is
 * exactly what was typed, and moves on; with neither, the field keeps its product.
 */
function Product({ form }: Pick<Props, 'form'>) {
  const entry = form.fields.product_id
  const [text, setText] = useState<string | null>(null)
  const [choices, setChoices] = useState<readonly FormChoice[] | null>(null)
  // The active option's index in `choices`, or -1 for none.
  const [active, setActive] = useState(-1)
  // Each search's number: a reply to an older search than the latest one is dropped.
  const searches = useRef(0)
  if (!entry) return null
  const label = entry.choiceLabel ?? (shown(entry.value) === '' ? '' : `#${shown(entry.value)}`)
  const writable = entry.writable && !form.busy
  // A new query drops the choices drawn for the last one and its active option at once, so
  // nothing the keyboard does while its reply is on the way can pick a stale option.
  const search = async (typed: string) => {
    setText(typed)
    setChoices(null)
    setActive(-1)
    const mine = ++searches.current
    const reply = await form.options('product_id', typed)
    if (mine !== searches.current) return
    setChoices(reply.ok ? reply.choices : [])
    setActive(-1)
  }
  // Closing drops the typed text and any search still on its way, so a late reply can't reopen it.
  const close = () => {
    searches.current++
    setText(null)
    setChoices(null)
    setActive(-1)
  }
  const choose = (choice: FormChoice) => {
    form.set('product_id', choice.value as FormFields['product_id'])
    close()
  }
  return (
    <div className="part">
      <label className="name" htmlFor="product">
        {entry.label}
      </label>
      <input
        id="product"
        data-field="product_id"
        role="combobox"
        aria-expanded={choices !== null}
        aria-controls="products"
        aria-autocomplete="list"
        aria-activedescendant={choices !== null && active >= 0 && active < choices.length ? `product-${active}` : undefined}
        aria-invalid={entry.errors.length > 0}
        aria-describedby="product-error"
        autoComplete="off"
        disabled={!writable}
        required={entry.required}
        value={text ?? label}
        onChange={(event) => void search(event.target.value)}
        onFocus={(event) => writable && text === null && void search(event.target.value === label ? '' : event.target.value)}
        // An option is chosen on mousedown with the default prevented, so the input keeps focus
        // and a click on one never blurs it first.
        onBlur={close}
        onKeyDown={(event) => {
          const count = choices?.length ?? 0
          if (event.key === 'Escape') close()
          else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
            event.preventDefault()
            if (choices === null) {
              if (writable) void search(text ?? '')
            } else if (count) {
              const down = event.key === 'ArrowDown'
              setActive((was) => (down ? (was + 1) % count : was <= 0 ? count - 1 : was - 1))
            }
          } else if (event.key === 'Enter' && choices !== null) {
            event.preventDefault()
            if (active >= 0 && active < count) choose(choices[active]!)
          } else if (event.key === 'Tab' && choices !== null) {
            const typed = (text ?? '').trim().toLowerCase()
            const pick = active >= 0 && active < count ? choices[active] : typed ? choices.find((choice) => choice.label.trim().toLowerCase() === typed) : undefined
            if (pick) choose(pick)
          }
        }}
      />
      {choices !== null ? (
        <ul role="listbox" id="products" aria-label={entry.label}>
          {choices.length ? (
            choices.map((choice, index) => (
              <li
                key={shown(choice.value)}
                id={`product-${index}`}
                role="option"
                aria-selected={index === active}
                data-current={shown(choice.value) === shown(entry.value) || undefined}
                onMouseDown={(event) => {
                  event.preventDefault()
                  choose(choice)
                }}
              >
                {choice.label}
              </li>
            ))
          ) : (
            <li role="option" aria-disabled="true" aria-selected="false">
              No products found
            </li>
          )}
        </ul>
      ) : null}
      <Errors id="product-error" errors={entry.errors} />
    </div>
  )
}

/** The warehouse: the provider's choices, read once per mount. */
function Warehouse({ form }: Pick<Props, 'form'>) {
  const entry = form.fields.warehouse
  const [choices, setChoices] = useState<readonly FormChoice[]>([])
  const present = entry !== undefined
  useEffect(() => {
    if (!present) return
    let live = true
    void form.options('warehouse', '').then((reply) => {
      if (live && reply.ok) setChoices(reply.choices)
    })
    return () => {
      live = false
    }
  }, [present])
  if (!entry) return null
  const current = shown(entry.value)
  const offered = choices.some((choice) => shown(choice.value) === current)
  return (
    <label>
      <span className="name">{entry.label}</span>
      <select
        data-field="warehouse"
        aria-invalid={entry.errors.length > 0}
        aria-describedby="warehouse-error"
        disabled={!entry.writable || form.busy}
        required={entry.required}
        value={current}
        onChange={(event) => {
          const choice = choices.find((one) => shown(one.value) === event.target.value)
          if (choice) form.set('warehouse', choice.value as FormFields['warehouse'])
        }}
      >
        {current === '' ? <option value="">Choose a warehouse</option> : null}
        {!offered && current !== '' ? <option value={current}>{entry.choiceLabel ?? current}</option> : null}
        {choices.map((choice) => (
          <option key={shown(choice.value)} value={shown(choice.value)}>
            {choice.label}
          </option>
        ))}
      </select>
      <Errors id="warehouse-error" errors={entry.errors} />
    </label>
  )
}

function Composer({ form, context, host }: Props) {
  // Bumped on every render, before anything returns early: a price read that lands after a later
  // render (another product or quantity) draws nothing.
  const renders = useRef(0)
  const render = ++renders.current
  // One read per product for this element's life.
  const prices = useRef(new Map<string, Promise<string | null>>())
  const [estimate, setEstimate] = useState<string | null>(null)
  const drawnFor = useRef<string | null>(null)

  const product = form.fields.product_id
  const quantity = form.fields.quantity
  const productKey = product && shown(product.value) !== '' ? shown(product.value) : null
  const count = quantity && quantity.draft === null ? wholeQuantity(quantity.value) : null
  const key = productKey !== null && count !== null ? `${productKey}×${count}` : null

  useEffect(() => {
    if (drawnFor.current !== key) {
      drawnFor.current = key
      setEstimate(null)
    }
    if (productKey === null || count === null) return
    let read = prices.current.get(productKey)
    if (!read) {
      read = host
        .api(paths.api.record('products', productKey))
        .then(async (response) => {
          if (!response.ok) return null
          const body = (await response.json()) as { data?: { price?: unknown } }
          const price = body.data?.price
          return typeof price === 'string' || typeof price === 'number' ? String(price) : null
        })
        .catch(() => null)
      prices.current.set(productKey, read)
    }
    void read.then((price) => {
      if (renders.current !== render) return
      setEstimate(price === null ? null : estimateText(price, count, context.locale))
    })
  })

  const problems = Object.values(form.fields).filter((entry) => entry && entry.errors.length > 0)
  return (
    <div className="composer" data-theme={context.theme}>
      <Product form={form} />
      {quantity ? (
        <label>
          <span className="name">{quantity.label}</span>
          <input
            data-field="quantity"
            inputMode="numeric"
            autoComplete="off"
            aria-invalid={quantity.errors.length > 0}
            aria-describedby="quantity-error"
            disabled={!quantity.writable || form.busy}
            required={quantity.required}
            value={quantity.draft ?? shown(quantity.value)}
            onChange={(event) => form.setDraft('quantity', event.target.value)}
          />
          <Errors id="quantity-error" errors={quantity.errors} />
        </label>
      ) : null}
      <Warehouse form={form} />
      {estimate ? (
        <p className="estimate" data-part="estimate">
          {estimate}
        </p>
      ) : null}
      {problems.length ? (
        <p className="problems" role="status">
          Problems: {problems.map((entry) => entry?.label).join(', ')}
        </p>
      ) : null}
    </div>
  )
}

reactFormElement<FormFields>('ops-compose', Composer, { styles })
