// backroom:extension --types suppliers --panel main (ABI 1). Managed: each run rewrites it;
// `--check` compares. From the panel's declarations for every role: at runtime a viewer gets
// these names or fewer, and only the live form says what is writable now.
import type { DetailScreenProps, FormElementProps, FormElementSpec, ScreenSpec } from "/vendor/backroom/kit/v1/kit.js"

/** Every value a list row or record of `suppliers` can carry, by field (a viewer may get fewer). */
export type Values = {
  /** "Archived at". */
  readonly "archived_at": null | string
  /** "Contact". */
  readonly "contact_email": null | string
  /** "Contract". Read: admin. Write: admin. */
  readonly "contract": unknown
  /** "Country". */
  readonly "country": null | string
  /** "Created at". */
  readonly "created_at": string
  /** "Id". */
  readonly "id": number | { readonly digits: string }
  /** "Name". */
  readonly "name": string
  /** "Notes". */
  readonly "notes": null | string
  /** "Products". */
  readonly "products": number | { readonly digits: string }
  /** "Units in stock". */
  readonly "units_in_stock": number | { readonly digits: string }
  /** "Updated at". */
  readonly "updated_at": string
  /** "Verified". */
  readonly "verified_on": null | string
  /** "Website". */
  readonly "website": null | string
}

/** Actions a list row can offer (moves), by name. */
export type RowAction = "attach_documents" | "reindex" | "rotate_key"
/** Actions a record can offer, by name. */
export type DetailAction = "attach_documents" | "reindex" | "rotate_key"

/** The detail screen `demo-supplier-review`: every readable field (a viewer sees these or fewer). */
export type DetailValues = Pick<Values, "archived_at" | "contact_email" | "contract" | "country" | "created_at" | "id" | "name" | "notes" | "products" | "units_in_stock" | "updated_at" | "verified_on" | "website">
export type Detail = DetailScreenProps<DetailValues, DetailAction>
export type DetailSpec<P extends object = Record<never, never>> = ScreenSpec<"detail", P, DetailValues, DetailAction>

/** The create screen `demo-supplier-form`: each claimed field's value as `form.set` takes it. */
export type CreateFields = {
  /** "Contact". */
  readonly "contact_email": null | string
  /** "Country". */
  readonly "country": null | string
  /** "Name". */
  readonly "name": string
  /** "Website". */
  readonly "website": null | string
}
export type Create = FormElementProps<CreateFields>
export type CreateSpec<P extends object = Record<never, never>> = FormElementSpec<P, CreateFields>

/** The edit screen `demo-supplier-form`: each claimed field's value as `form.set` takes it. */
export type EditFields = {
  /** "Contact". */
  readonly "contact_email": null | string
  /** "Country". */
  readonly "country": null | string
  /** "Name". */
  readonly "name": string
  /** "Website". */
  readonly "website": null | string
}
export type Edit = FormElementProps<EditFields>
export type EditSpec<P extends object = Record<never, never>> = FormElementSpec<P, EditFields>

/** The create and edit screen `demo-supplier-form`: each claimed field's value as `form.set` takes it on either form. */
export type FormFields = {
  /** "Contact". */
  readonly "contact_email": null | string
  /** "Country". */
  readonly "country": null | string
  /** "Name". */
  readonly "name": string
  /** "Website". */
  readonly "website": null | string
}
export type Form = FormElementProps<FormFields>
export type FormSpec<P extends object = Record<never, never>> = FormElementSpec<P, FormFields>
