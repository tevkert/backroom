# Upgrading backroom

What an app has to change for each release, newest first. Run your migrations after each upgrade:
backroom ships its own.

Before 1.0, backroom's minor version follows the `laravel-rust` it pins, and a patch keeps that pin.
A minor release may break your code. Its entry here says how, and what to do. Before a deploy that
changes actions, [check the work that is waiting](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/deployment.md#before-deploying).

## 0.7.0

backroom now needs `laravel-rust` at exactly 0.7.0, in your app too (there is no backroom 0.6):

```toml
laravel = { package = "laravel-rust", version = "=0.7.0" }
```

- Follow the 0.6.0 and 0.7.0 sections of [Laravel's own upgrade guide](https://github.com/laravel/rust/blob/v0.7.0/docs/upgrade.md).
  Check your models' table names first: a few plurals changed (`Feedback` now reads `feedback`, not
  `feedbacks`), and the code still compiles.
- `backroom::ai::Stopped::ProviderFailed` is gone, and with it the reason `provider_failed` that ends
  an answer of the assistant: remove the match arm. A backup provider now goes on from the step that
  failed, with the answers of the calls before it, so those aren't run again. Its model can still ask
  for the same thing once more: keep the
  [`idempotency_key`](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/ai.md) of a
  job that may run twice. The error code `provider_failed`, for an answer whose provider fails once it
  has begun, stays.
- With [tools loaded on demand](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/ai.md),
  a call of a tool the model wasn't offered in that step no longer runs. `attach` turns the SDK's
  `.repair_unknown_tools(true)` on, so the model is told which tools it has, and the next step offers
  the one it called too, if its resource still fits the run (8 resources, 110 tools) and your own
  `prepare_step` leaves it in. Only a scripted model of
  your own, such as one in a test, may need a change: let it call `load_resources` first.

backroom has no migration of its own in this release.

## 0.5.0

The first public release. It needs `laravel-rust` at exactly this version, in your app too:

```toml
laravel = { package = "laravel-rust", version = "=0.5.0" }
```

[Getting started](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/getting-started.md)
adds backroom to an app. Its tables come with:

```shell
cargo run -- migrate
```
