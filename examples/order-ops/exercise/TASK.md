# Task: put an order on hold

Dispatchers need to put a confirmed order on hold, with a reason, and release it again. Add the
`on_hold` status, `hold` (confirmed → on hold, a reason input, no approval) and `release` (on
hold → confirmed) for dispatchers and supervisors, show held orders in their own lane on the
board with the reason on the card, keep the status server-owned, and keep every existing test
passing.

## Names the checks use

These are fixed, because the acceptance tests send and read them:

- the status value `"on_hold"`;
- the actions `"hold"` and `"release"`;
- the action input `reason` (on `hold`);
- the stored column `hold_reason`, read as the record value `hold_reason`.

Everything else is yours: Rust names, enum variants, labels, and where the code goes.

## What you may use

Use only the guides and skills backroom ships (`cargo run -- backroom:skills`,
`cargo run -- backroom:skills --docs-path`) and this repository's `examples/order-ops/`.

## Generated files

Adding a status changes the showcase's `/schema` goldens and its generated types. Regenerate
them with `UPDATE_GOLDEN=1 cargo test -p backroom-order-ops --test it` (on SQLite) and
`cargo run -- backroom:extension --types orders --panel main`, and review the diff.

## Done

`examples/order-ops/exercise/check` passes.
