// backroom:extension --types kinds --panel main (ABI 1). Managed: each run rewrites it;
// `--check` compares. From the panel's declarations for every role: at runtime a viewer gets
// these names or fewer, and only the live form says what is writable now.
import type { DetailScreenProps, FormElementProps, FormElementSpec, IndexScreenProps, ScreenSpec } from "/vendor/backroom/kit/v1/kit.js"

/** Every value a list row or record of `kinds` can carry, by field (a viewer may get fewer). */
export type Values = {
  /** "1st". */
  readonly "1st": string
  /** "  proto  ". */
  readonly "__proto__": string
  /** "A-b". */
  readonly "a-b": string
  /** "Active". */
  readonly "active": boolean
  /** "Born". */
  readonly "born": string
  /** "Channels". */
  readonly "channels": readonly ("shop" | "web")[]
  /** "Class". */
  readonly "class": string
  /** "Cost". Read: admin, ops. Write: admin, ops. */
  readonly "cost": number | { readonly digits: string }
  /** "Deleted at". */
  readonly "deleted_at": null | string
  /** "Empty". */
  readonly "empty": never
  /** "Größe". */
  readonly "größe": number | { readonly digits: string }
  /** "Id". */
  readonly "id": number | { readonly digits: string }
  /** "Later". */
  readonly "later": string
  /** "Level". */
  readonly "level": "high" | "low" | null
  /** "Lines". */
  readonly "lines": readonly unknown[]
  /** "Line name". */
  readonly "line name": string
  /** "Locked". */
  readonly "locked": string
  /** "Maker". */
  readonly "maker_id": null | number | string | { readonly digits: string }
  /** "Maker's name". */
  readonly "maker_name": null | string
  /** "Makers". */
  readonly "makers": readonly (number | string | { readonly digits: string })[]
  /** "Maybe". */
  readonly "maybe": boolean | null
  /** "Name". */
  readonly "name": string
  /** "Ends *\/ here". */
  readonly "note": null | string
  /** "Nothing". */
  readonly "nothing": null
  /** "Odd". */
  readonly "odd": unknown
  /** "Partners". */
  readonly "partners": readonly (number | string | { readonly digits: string })[]
  /** "Phase". */
  readonly "phase": string
  /** "Price". */
  readonly "price": string
  /** "Qty". */
  readonly "qty": number | { readonly digits: string }
  /** "Quirk". */
  readonly "quirk": "back\\slash" | "it's" | "line break" | "say \"hi\"" | "two\nlines"
  /** "Rank". */
  readonly "rank": 9007199254740991 | { readonly digits: "-9007199254740992" } | { readonly digits: "9007199254740992" }
  /** "Ratio". */
  readonly "ratio": number
  /** "Raw". */
  readonly "raw": unknown
  /** "Sale price". */
  readonly "sale_price": null | string
  /** "Shown if". Only used when Active is Yes. */
  readonly "shown_if": null | string
  /** "Slug". */
  readonly "slug": string
  /** "Stage". */
  readonly "stage": string
  /** "Stamped". */
  readonly "stamped_at": null | string
  /** "Tags". */
  readonly "tags": readonly string[]
  /** "Unseen". */
  readonly "unseen": string
  /** "Warehouse". */
  readonly "warehouse": string
}

/** Actions a list row can offer (moves), by name. */
export type RowAction = "ship"
/** Actions a record can offer, by name. */
export type DetailAction = "inspect"

/** The index screen `kinds-board`: the fields it draws. */
export type IndexValues = Pick<Values, "level" | "name" | "qty">
export type Index = IndexScreenProps<IndexValues, RowAction>
export type IndexSpec<P extends object = Record<never, never>> = ScreenSpec<"index", P, IndexValues, RowAction>

/** The detail screen `kinds-review`: every readable field (a viewer sees these or fewer). */
export type DetailValues = Pick<Values, "1st" | "__proto__" | "a-b" | "active" | "born" | "channels" | "class" | "cost" | "deleted_at" | "empty" | "größe" | "id" | "later" | "level" | "lines" | "line name" | "locked" | "maker_id" | "maker_name" | "makers" | "maybe" | "name" | "note" | "nothing" | "odd" | "partners" | "phase" | "price" | "qty" | "quirk" | "rank" | "ratio" | "raw" | "sale_price" | "shown_if" | "slug" | "stage" | "stamped_at" | "tags" | "unseen" | "warehouse">
export type Detail = DetailScreenProps<DetailValues, DetailAction>
export type DetailSpec<P extends object = Record<never, never>> = ScreenSpec<"detail", P, DetailValues, DetailAction>

/** The create screen `kinds-compose`: each claimed field's value as `form.set` takes it. */
export type CreateFields = {
  /** "Born". */
  readonly "born": string
  /** "Name". */
  readonly "name": string
  /** "Phase". */
  readonly "phase": "new"
  /** "Ratio". */
  readonly "ratio": number
}
export type Create = FormElementProps<CreateFields>
export type CreateSpec<P extends object = Record<never, never>> = FormElementSpec<P, CreateFields>

/** The edit screen `kinds-compose`: each claimed field's value as `form.set` takes it. */
export type EditFields = {
  /** "Later". */
  readonly "later": string
  /** "Locked". Read-only on edit. */
  readonly "locked": string
  /** "Name". */
  readonly "name": string
  /** "Phase". */
  readonly "phase": "done" | "new"
}
export type Edit = FormElementProps<EditFields>
export type EditSpec<P extends object = Record<never, never>> = FormElementSpec<P, EditFields>

/** The create and edit screen `kinds-compose`: each claimed field's value as `form.set` takes it on either form. */
export type FormFields = {
  /** "Born". */
  readonly "born": string
  /** "Later". */
  readonly "later": string
  /** "Locked". Read-only on edit. */
  readonly "locked": string
  /** "Name". */
  readonly "name": string
  /** "Phase". Create: `"new"`; edit: `"done" | "new"`. */
  readonly "phase": "done" | "new"
  /** "Ratio". */
  readonly "ratio": number
}
export type Form = FormElementProps<FormFields>
export type FormSpec<P extends object = Record<never, never>> = FormElementSpec<P, FormFields>

/** Form elements, by panel or group: each member's value as `form.set` takes it. */
export type BindingFields = {
  /** Panel "Pricing", element `kinds-pricing`. */
  readonly "Pricing": {
    /** "Price". */
    readonly "price": string
    /** "Qty". */
    readonly "qty": number | { readonly digits: string }
    /** "Sale price". */
    readonly "sale_price": null | string
  }
  /** Group `naming`, element `kinds-naming`. */
  readonly "naming": {
    /** "Slug". Create: `null | string`; edit: `string`. */
    readonly "slug": null | string
    /** "Stage". Create: `"draft" | "open"`; edit: `"closed" | "draft" | "open"`. */
    readonly "stage": "closed" | "draft" | "open"
  }
}
export type Bindings = {
  readonly "Pricing": FormElementProps<BindingFields["Pricing"]>
  readonly "naming": FormElementProps<BindingFields["naming"]>
}
export type BindingSpecs<P extends object = Record<never, never>> = {
  readonly "Pricing": FormElementSpec<P, BindingFields["Pricing"]>
  readonly "naming": FormElementSpec<P, BindingFields["naming"]>
}
