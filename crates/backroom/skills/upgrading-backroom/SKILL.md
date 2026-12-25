---
name: upgrading-backroom
description: Upgrades the backroom admin panel crate in a Laravel Rust application, reads the new version's bundled upgrade guide, applies breaking-change migrations, refreshes synced agent skills, and verifies clippy and tests. Use when asked to upgrade, update, or bump backroom.
---

# Upgrading Backroom

Follow these steps in order whenever upgrading `backroom`.

## 1. Record the Current Version

```sh
cargo pkgid backroom
```

Note the starting version (and commit/release if using a path or git dependency) so you know which sections of the upgrade guide are new since your current install.

## 2. Bump `backroom`

- For a patch upgrade within the same `0.x` minor series: `cargo update -p backroom`.
- Across `0.x` minor versions (e.g., `0.1` → `0.2`): update the version requirement in `Cargo.toml` (preserving existing features such as `database-postgres`), then run `cargo update -p backroom`.
- Confirm the resolved version with `cargo pkgid backroom`.
- `backroom` pins `laravel-rust` exactly (`=x.y.z`). If the new release moves that pin, `cargo update -p backroom` fails to resolve until your own `laravel-rust` requirement matches: the new version's `docs/upgrade.md` names the pin, so set `laravel-rust = "=x.y.z"` in `Cargo.toml` first (and any `laravel-rust-*` crates you depend on directly), then update both together with `cargo update -p backroom -p laravel-rust`.

## 3. Read the Newly Installed Upgrade Guide (Before Compiling)

Locate the newly installed crate's bundled `docs/` directory without needing the app to compile yet:

```sh
.agents/skills/using-backroom/scripts/docs-path.sh
```

Read `<docs>/upgrade.md` in full. Entries are organized by release heading (newest first); apply every entry newer than your starting install in chronological order (oldest to newest).

## 4. Apply Migrations, Sync Skills & Verify

1. Apply all applicable code changes from `<docs>/upgrade.md`.
2. Verify formatting, lints, and tests:

```sh
cargo fmt --check
cargo clippy --all-targets
cargo test
```

3. Refresh the synced skills and run any new internal migrations:

```sh
cargo run -- backroom:skills
cargo run -- migrate --force
```

Note: `backroom:skills --check` fails whenever the installed `backroom` version changes (even on patch bumps), so re-running `backroom:skills` keeps synced skills and version stamps in sync.

4. If the app has `extensions/`, refresh the kit's copy and each resource's declarations, then run the extensions' own tests and type check:

```sh
cargo run -- backroom:extension                                   # brings extensions/_kit/ up to date
cargo run -- backroom:extension --types <resource> --panel <id>   # the command in each extensions/_types/*/*.d.ts header
node --test "extensions/_tests/*.test.mjs"
npx tsc -p extensions/jsconfig.json                               # or the app's own type check
```

In CI, `backroom:extension --check` and `backroom:extension --types <resource> --panel <id> --check` exit 1 when either is stale.

If you froze the extension JS you ship, run your browser check against the upgraded app too (`extensions.md`, "Testing an upgrade").
