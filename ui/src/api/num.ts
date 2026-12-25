/**
 * A number on the wire, as the client holds it after parsing: a JSON integer (exact beyond 2^53
 * as `ExactInteger`), a float, or an exact decimal string. The generated wire types name it for
 * the contract's `Num`, so it lives apart from `types.ts`.
 */
export type ClientNum = number | string | { readonly digits: string }
