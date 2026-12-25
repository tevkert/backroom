// backroom:extension --types orders --panel main (ABI 1). Managed: each run rewrites it;
// `--check` compares. From the panel's declarations for every role: at runtime a viewer gets
// these names or fewer, and only the live form says what is writable now.
import type { DetailScreenProps, FormElementProps, FormElementSpec, IndexScreenProps, ScreenSpec } from "/vendor/backroom/kit/v1/kit.js"

/** Every value a list row or record of `orders` can carry, by field (a viewer may get fewer). */
export type Values = {
  /** "Created at". */
  readonly "created_at": string
  /** "Customer". Write: admin, sales. */
  readonly "customer": string
  /** "Delivery note". Read: admin, sales, supervisor. Write: admin, sales. */
  readonly "delivery_note": unknown
  /** "Id". */
  readonly "id": number | { readonly digits: string }
  /** "More products". Write: admin, sales. */
  readonly "lines": unknown
  /** "Notes". Write: admin, dispatcher, sales, supervisor. */
  readonly "notes": null | string
  /** "Order". */
  readonly "number": string
  /** "Placed on". */
  readonly "placed_on": string
  /** "Product". Write: admin, sales. */
  readonly "product_id": number | string | { readonly digits: string }
  /** "Quantity". Write: admin, sales. */
  readonly "quantity": number | { readonly digits: string }
  /** "Reference". Write: admin, sales. */
  readonly "reference": null | string
  /** "Seq". */
  readonly "seq": number | { readonly digits: string }
  /** "Status". */
  readonly "status": "cancelled" | "confirmed" | "dispatched" | "pending"
  /** "Total". */
  readonly "total_cents": number | { readonly digits: string }
  /** "Updated at". */
  readonly "updated_at": string
  /** "Warehouse". Write: admin, sales, supervisor. */
  readonly "warehouse": string
}

/** Actions a list row can offer (moves), by name. */
export type RowAction = "cancel" | "confirm" | "dispatch"
/** Actions a record can offer, by name. */
export type DetailAction = "cancel" | "confirm" | "dispatch"

/** The index screen `ops-board`: the fields it draws. */
export type IndexValues = Pick<Values, "customer" | "number" | "placed_on" | "status" | "total_cents" | "warehouse">
export type Index = IndexScreenProps<IndexValues, RowAction>
export type IndexSpec<P extends object = Record<never, never>> = ScreenSpec<"index", P, IndexValues, RowAction>

/** The detail screen `ops-review`: every readable field (a viewer sees these or fewer). */
export type DetailValues = Pick<Values, "created_at" | "customer" | "delivery_note" | "id" | "lines" | "notes" | "number" | "placed_on" | "product_id" | "quantity" | "reference" | "seq" | "status" | "total_cents" | "updated_at" | "warehouse">
export type Detail = DetailScreenProps<DetailValues, DetailAction>
export type DetailSpec<P extends object = Record<never, never>> = ScreenSpec<"detail", P, DetailValues, DetailAction>

/** The create screen `ops-compose`: each claimed field's value as `form.set` takes it. */
export type CreateFields = {
  /** "Product". Write: admin, sales. */
  readonly "product_id": number | string | { readonly digits: string }
  /** "Quantity". Write: admin, sales. */
  readonly "quantity": number | { readonly digits: string }
  /** "Warehouse". Write: admin, sales, supervisor. */
  readonly "warehouse": string
}
export type Create = FormElementProps<CreateFields>
export type CreateSpec<P extends object = Record<never, never>> = FormElementSpec<P, CreateFields>

/** The edit screen `ops-compose`: each claimed field's value as `form.set` takes it. */
export type EditFields = {
  /** "Product". Write: admin, sales. */
  readonly "product_id": number | string | { readonly digits: string }
  /** "Quantity". Write: admin, sales. */
  readonly "quantity": number | { readonly digits: string }
  /** "Warehouse". Write: admin, sales, supervisor. */
  readonly "warehouse": string
}
export type Edit = FormElementProps<EditFields>
export type EditSpec<P extends object = Record<never, never>> = FormElementSpec<P, EditFields>

/** The create and edit screen `ops-compose`: each claimed field's value as `form.set` takes it on either form. */
export type FormFields = {
  /** "Product". Write: admin, sales. */
  readonly "product_id": number | string | { readonly digits: string }
  /** "Quantity". Write: admin, sales. */
  readonly "quantity": number | { readonly digits: string }
  /** "Warehouse". Write: admin, sales, supervisor. */
  readonly "warehouse": string
}
export type Form = FormElementProps<FormFields>
export type FormSpec<P extends object = Record<never, never>> = FormElementSpec<P, FormFields>
