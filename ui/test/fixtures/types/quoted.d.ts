// backroom:extension --types 'author'\''s-notes' --panel main (ABI 1). Managed: each run rewrites it;
// `--check` compares. From the panel's declarations for every role: at runtime a viewer gets
// these names or fewer, and only the live form says what is writable now.
import type { FormElementProps, FormElementSpec } from "/vendor/backroom/kit/v1/kit.js"

/** Every value a list row or record of `author's-notes` can carry, by field (a viewer may get fewer). */
export type Values = {
  /** "Alpha". */
  readonly "alpha": string
  /** "Id". */
  readonly "id": number | { readonly digits: string }
}

/** Actions a list row can offer (moves), by name. */
export type RowAction = never
/** Actions a record can offer, by name. */
export type DetailAction = never

/** Form elements, by panel or group: each member's value as `form.set` takes it. */
export type BindingFields = {
  /** Panel "Notes", element `bare-quoted`. */
  readonly "Notes": {
    /** "Alpha". */
    readonly "alpha": string
  }
}
export type Bindings = {
  readonly "Notes": FormElementProps<BindingFields["Notes"]>
}
export type BindingSpecs<P extends object = Record<never, never>> = {
  readonly "Notes": FormElementSpec<P, BindingFields["Notes"]>
}
