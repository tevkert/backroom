# The agent exercise

A fixed task, a fixed guidance set, a fixed start commit and an objective check: give a coding
agent [`TASK.md`](TASK.md) and see whether the change it makes passes [`check`](check). The
agent's own run isn't reproducible, so CI doesn't run one. CI proves the two ends instead: the
clean tree fails exactly the acceptance tests, and the reference solution passes them.

## Running it

1. Check out backroom at the commit you want to test, in a fresh directory.
2. From the copy's root, build backroom's SPA once (the app embeds it), install the showcase's
   frontend packages, give the showcase its `.env` (every `cargo run -- …` command boots the app,
   which needs the database it names) and install the skills into the copy:

   ```shell
   (cd ui && npm ci && npm run build)
   (cd examples/order-ops/frontend && npm ci)
   cp examples/order-ops/.env.example examples/order-ops/.env
   (cd examples/order-ops && cargo run -- key:generate --force)
   (cd examples/order-ops && cargo run -- backroom:skills)
   ```

3. Give the agent `TASK.md` and no other text, with the repository as its working directory.
4. Run `examples/order-ops/exercise/check` on the result.

The agent reads only what an app developer has: the installed skills, the guides at
`cargo run -- backroom:skills --docs-path` (or `backroom:docs`), and the showcase's source.

## The check

`check` syncs the kit's copy and stages it for the frontend tests, runs the showcase's whole test
binary, then the acceptance tests:

| Test | What it asks |
| :--- | :--- |
| `exercise::hold_and_release` | Dina holds a confirmed order with a reason and releases it; the record's `status` and `hold_reason` say so; a direct `status` write is still refused |
| `exercise::supervisors_and_sources` | Sam (supervisor) holds and releases a confirmed order; a held order isn't held again; a pending, dispatched or cancelled order refuses both, and a confirmed one refuses `release`, each record left as it was |
| `exercise::sales_refused` | Dina's Orders offer `hold` and `release`; Ben (sales) is refused both with `403` |
| `exercise::types_current` | the generated `orders.d.ts` names `on_hold`, `hold` and `release`, and is current |
| `exercise: held orders have their own lane, …` | the board draws an `on_hold` lane with the reason on the card (`frontend/test/exercise.test.mjs`) |

The Rust tests are `#[ignore]`d in the normal suite (`tests/it/exercise.rs`), and the frontend
one is skipped unless `EXERCISE=1`. `check` passes when every test passes.

`check --expect-fail` is what CI runs on the clean tree: it passes only when the setup and the
whole binary pass and the failures are exactly these four tests, so a compile error, a missing
kit or any other failing test fails it.

## The reference solution

[`solution.patch`](solution.patch) is one way to do the task, goldens and types included. CI
applies it in place and runs `check`:

```shell
examples/order-ops/exercise/check --expect-fail
git apply examples/order-ops/exercise/solution.patch
examples/order-ops/exercise/check
git apply -R examples/order-ops/exercise/solution.patch
```

When a change to the showcase stops the patch from applying, update the patch with that change.
