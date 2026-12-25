// backroom:extension --types products --panel main (ABI 1). Managed: each run rewrites it;
// `--check` compares. From the panel's declarations for every role: at runtime a viewer gets
// these names or fewer, and only the live form says what is writable now.
import type { FormElementProps, FormElementSpec } from "/vendor/backroom/kit/v1/kit.js"

/** Every value a list row or record of `products` can carry, by field (a viewer may get fewer). */
export type Values = {
  /** "Created at". */
  readonly "created_at": string
  /** "Id". */
  readonly "id": number | { readonly digits: string }
  /** "Name". Write: admin. */
  readonly "name": string
  /** "Price". Read: admin, sales. Write: admin. */
  readonly "price": string
  /** "Sale ends on". Read: admin, sales. Write: admin. */
  readonly "sale_ends_on": null | string
  /** "Sale price". Read: admin, sales. Write: admin. */
  readonly "sale_price": null | string
  /** "SKU". Write: admin. */
  readonly "sku": string
  /** "Stock". Write: admin, sales. */
  readonly "stock": number | { readonly digits: string }
  /** "Updated at". */
  readonly "updated_at": string
}

/** Actions a list row can offer (moves), by name. */
export type RowAction = never
/** Actions a record can offer, by name. */
export type DetailAction = never

/** Form elements, by panel or group: each member's value as `form.set` takes it. */
export type BindingFields = {
  /** Group `pricing`, element `ops-pricing`. */
  readonly "pricing": {
    /** "Price". Read: admin, sales. Write: admin. */
    readonly "price": string
    /** "Sale ends on". Read: admin, sales. Write: admin. */
    readonly "sale_ends_on": null | string
    /** "Sale price". Read: admin, sales. Write: admin. */
    readonly "sale_price": null | string
  }
}
export type Bindings = {
  readonly "pricing": FormElementProps<BindingFields["pricing"]>
}
export type BindingSpecs<P extends object = Record<never, never>> = {
  readonly "pricing": FormElementSpec<P, BindingFields["pricing"]>
}
