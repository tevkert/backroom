# Contributing

Thanks for helping. Open an issue first for anything larger than a small fix, so the design can be
agreed before the code.

## Build

```shell
cd ui && npm ci && npm run build && cd ..   # the SPA bundle the crate embeds
cargo build --workspace
```

## Test

- `cargo nextest run --workspace` runs everything on SQLite (`cargo test --workspace` works too).
- `scripts/t m15_runs::` runs one module without building the other test binaries (with `cargo
  nextest` when it's installed).
- `scripts/test-db.sh pg|mysql|all` runs the database tests on PostgreSQL and MySQL in Docker. Run it
  for a change to SQL, migrations, locking or a store.
- The SPA suite needs a memory cap, since each test window holds a whole bundle:
  `cd ui && systemd-run --user --scope -p MemoryMax=8G npm test` (or another cap your OS offers).
- `scripts/wire-contract.sh check` after a test run fails on any reply that broke the wire contract.
  A change to a reply's shape regenerates the contract and the protocol, in this order:
  `UPDATE_GOLDEN=1 cargo test -p backroom-contract`, then `cd ui && npm run contract:gen && npm run
  build` (the distribution records the contract's hash), then `cd .. && scripts/protocol`.

## Check

- `cargo fmt --all` and `cargo clippy --workspace --all-targets -- -D warnings`.
- `scripts/hygiene-check` keeps planning citations and private paths out of the published text,
  the tests and the public scripts.
- `scripts/docs-check` compiles the README's and the guides' Rust blocks, boots the getting-started
  starter, and compares `reference.md` with the public API.
- `scripts/protocol --check` and `scripts/package-check --self-test` check the protocol files and
  the packaged crates.

## More about the checks

The integration tests are grouped into a few domain binaries, so an edit recompiles one slice instead of the whole suite: `crates/backroom/tests/it_*.rs` each declare their modules from `crates/backroom/tests/it/`, `examples/demo-app/tests/it/main.rs` is the demo's one binary, and `crates/backroom/tests/isolated/` holds the tests that need the process to themselves. Add a test file to `tests/it/` and register it in its domain binary, not as a new top-level `tests/*.rs` file.

`scripts/test-db.sh pg|mysql|all` starts `docker/test-databases.yml`'s servers (both at UTC+14, so zone bugs show), runs the workspace with `BACKROOM_TEST_DATABASE_URL` set, and prints how many tests skipped themselves there.

Both suites check every JSON reply against the wire contract in `crates/backroom-contract`. The contract is generated from the types the server serializes: the reply types themselves and the envelopes in `crates/backroom/src/wire/`, which derive `JsonSchema` under backroom's `wire-contract` feature (off in apps). `backroom-contract` re-exports them and lists each route's replies in `routes.rs`. After changing a reply's shape, change its type (and its `routes.rs` entry if the route's replies change) and regenerate everything as [Test](#test) says.

`npm run build` writes one distribution to `ui/dist/`: the browser's files, the extension authors' files, the shell's snippets and an example shell, described by a manifest (`distribution.json`) that the build validates against its schema and checks. The build also writes `THIRD-PARTY-NOTICES.txt` from what it actually bundled: the chunks' modules and every file a plugin reported reading (the stylesheets Tailwind and Vite inlined, the files a `url()` named, emitted or inlined), each placed in `ui/src`, a reviewed vendored file (the fonts) or an npm package. It fails on anything it can't place, a plugin it doesn't know, a worker, an output option that adds text to the chunks, a Tailwind module outside every package, a package without a license file, or any difference from the reviewed inventory `ui/third-party.json` (a component, version, license or license text's SHA-256, and each font's file). The inventory also pins the build's configuration: the SHA-256 of `ui/vite.config.ts`, `ui/package.json`, `ui/package-lock.json`, `ui/tsconfig.json`, `ui/tsconfig.kit.json` and `ui/scripts/kit.mjs`. Every installed package, nested ones included, must be one the lockfile lists, at its version; a draft's or an older configuration's staged builds are never assembled; and a configuration file a tool would discover on its own (a PostCSS, Tailwind, Babel or browserslist config, in `ui/` or the repository's root) fails the build. After a dependency or one of those files changes, `node ui/scripts/notices.mjs --draft` runs the builds and prints the inventory they need and the plugins each build ran, to review and commit. The checker holds the notices to the manifest and each section to its recorded hash. It then syncs the crate's `dist/` and `dist-compressed/` from it (only changed files are written, and anything the manifest doesn't list is removed). Git ignores all three, but the crate's `include` packages the crate's two, so the published crate ships the built SPA. Two more checks prove what ships: `node ui/scripts/dist-consumer.mjs ui/dist` serves a copy of the distribution from a plain Node server as [`embedding.md`](crates/backroom/docs/embedding.md) describes and fetches every file through it, and `scripts/package-check --self-test` packages the three crates (`backroom-macros`, `backroom` and `backroom-cli`), compares `backroom`'s files with the manifest, checks every archive's `LICENSE`, `README.md`, size and text (`scripts/hygiene-check`), and installs a scratch app from the archives, then requires each tampered copy to fail. Building the crate refuses a half-built bundle: when `dist/app/app.js` exists, every `.js` and `.css` under `dist/app/` needs its `.br` and `.gz` sibling in `dist-compressed/`, and the build fingerprints both directories, so a build cache never reuses a binary embedding an older bundle.

The text people and agents copy is checked too. `scripts/docs-check examples` compiles every Rust block of the README, `crates/backroom/docs/` and `crates/backroom/skills/` in the context `crates/backroom-docs/blocks.toml` gives it, and lists the blocks it doesn't compile with their reasons; an error names the Markdown file, the heading and the block's line. `scripts/docs-check starter` assembles the getting-started guide's SQLite starter as its own project, then builds, migrates and boots it, web and headless. `scripts/docs-check reference` compares `reference.md` with backroom's rustdoc JSON builder by builder and signature by signature (its "Exact signatures"; `scripts/docs-check signature backroom::Fields::computed` prints one), and the macros' keywords with `crates/backroom-macros/keywords.toml`; it uses the toolchain in `scripts/rustdoc-json-toolchain`. `scripts/docs-check` alone runs all three, compares the guides' root copies, checks that `crates/backroom` is unchanged and runs `scripts/package-check`; `--self-test` breaks a scratch copy in each way the checks must catch.

For repository changes, `scripts/compat --strict` compares with the release commit in `fixtures/downstream-app/COMPAT_BASELINE`. An explicit ref overrides it. Use Python 3.11 or later and install `cargo-semver-checks` with `cargo install cargo-semver-checks --version 0.52.0 --locked`. If the upstream pins differ, only the old fixture compile is skipped. The historical database upgrade uses its own `BASELINE`.

## Send a change

Keep a pull request to one topic, with tests that fail without it. A change to public behaviour
that an existing app would notice adds an entry to `docs/upgrade.md` (and its copy in
`crates/backroom/docs/upgrade.md`). Comments explain why, in plain words, without references to
issues or planning documents.

By contributing you agree that your work is licensed under the MIT license.
