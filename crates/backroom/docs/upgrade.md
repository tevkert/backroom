# Upgrading backroom

What an app has to change for each release, newest first. Run your migrations after each upgrade:
backroom ships its own.

Before 1.0, backroom's minor version follows the `laravel-rust` it pins, and a patch keeps that pin.
A minor release may break your code. Its entry here says how, and what to do. Before a deploy that
changes actions, [check the work that is waiting](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/deployment.md#before-deploying).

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
