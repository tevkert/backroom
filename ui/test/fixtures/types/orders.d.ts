// backroom:extension --types orders --panel main (ABI 1). Managed: each run rewrites it;
// `--check` compares. From the panel's declarations for every role: at runtime a viewer gets
// these names or fewer, and only the live form says what is writable now.
import type { FormElementProps, FormElementSpec, IndexScreenProps, ScreenSpec } from "/vendor/backroom/kit/v1/kit.js"

/** Every value a list row or record of `orders` can carry, by field (a viewer may get fewer). */
export type Values = {
  /** "Id". */
  readonly "id": number | { readonly digits: string }
  /** "Number". */
  readonly "number": string
  /** "Placed on". */
  readonly "placed_on": string
  /** "Product". */
  readonly "product_id": number | string | { readonly digits: string }
  /** "Quantity". */
  readonly "quantity": number | { readonly digits: string }
  /** "Status". */
  readonly "status": "packed" | "placed" | "shipped"
  /** "Warehouse". */
  readonly "warehouse": string
}

/** Actions a list row can offer (moves), by name. */
export type RowAction = "ship"
/** Actions a record can offer, by name. */
export type DetailAction = "ship"

/** The index screen `orders-board`: the fields it draws. */
export type IndexValues = Pick<Values, "number" | "placed_on" | "status">
export type Index = IndexScreenProps<IndexValues, RowAction>
export type IndexSpec<P extends object = Record<never, never>> = ScreenSpec<"index", P, IndexValues, RowAction>

/** The create screen `orders-compose`: each claimed field's value as `form.set` takes it. */
export type CreateFields = {
  /** "Product". */
  readonly "product_id": number | string | { readonly digits: string }
  /** "Quantity". */
  readonly "quantity": number | { readonly digits: string }
  /** "Warehouse". */
  readonly "warehouse": string
}
export type Create = FormElementProps<CreateFields>
export type CreateSpec<P extends object = Record<never, never>> = FormElementSpec<P, CreateFields>

/** The edit screen `orders-compose`: each claimed field's value as `form.set` takes it. */
export type EditFields = {
  /** "Product". */
  readonly "product_id": number | string | { readonly digits: string }
  /** "Quantity". */
  readonly "quantity": number | { readonly digits: string }
  /** "Warehouse". */
  readonly "warehouse": string
}
export type Edit = FormElementProps<EditFields>
export type EditSpec<P extends object = Record<never, never>> = FormElementSpec<P, EditFields>

/** The create and edit screen `orders-compose`: each claimed field's value as `form.set` takes it on either form. */
export type FormFields = {
  /** "Product". */
  readonly "product_id": number | string | { readonly digits: string }
  /** "Quantity". */
  readonly "quantity": number | { readonly digits: string }
  /** "Warehouse". */
  readonly "warehouse": string
}
export type Form = FormElementProps<FormFields>
export type FormSpec<P extends object = Record<never, never>> = FormElementSpec<P, FormFields>
