# Security policy

## Reporting a vulnerability

Vulnerabilities are reported privately, through GitHub's private vulnerability reporting: this repository's **Security** tab, **Report a vulnerability** (<https://github.com/tevkert/backroom/security/advisories/new>).

**That route isn't open yet.** Private reporting hasn't been turned on for this repository, so the button isn't there and the link doesn't accept a report, and there is no other private route. If you find a vulnerability before it opens, hold the report until it does. Never put it in a public issue, pull request or discussion.

Say which version you used, how to reproduce the problem, and what an attacker gains. The report stays private between you and the maintainer while a fix is prepared, and the conversation about it happens in the draft advisory.

## Supported versions

backroom is in beta. Security fixes go into the latest release only, which supports one laravel-rust version, pinned exactly in its `Cargo.toml`:

| backroom | laravel-rust | Security fixes |
|---|---|---|
| 0.5.0 | 0.5.0 | Yes |
| Older | | No: upgrade to the latest release ([upgrade guide](docs/upgrade.md)) |

## How fixes are announced

A fix is published as a GitHub Security Advisory on this repository (<https://github.com/tevkert/backroom/security/advisories>), which names the affected and fixed versions, and the release notes of the fixed release link it. To hear about fixes, watch the repository's releases (**Watch** → **Custom** → **Releases**): every fix ships in a release whose notes link its advisory.

## Dependencies

The maintainer, [tevkert](https://github.com/tevkert), follows the advisories for backroom's dependencies: the Rust crates in `Cargo.lock`, and the npm packages built into the panel's browser files (`ui/package-lock.json`; the components that ship are reviewed in `ui/third-party.json` and listed with their licenses in the distribution's `THIRD-PARTY-NOTICES.txt`). When an advisory affects backroom, the fix is a release that moves the dependency, announced as above.

## What backroom protects

The README's [Security model](README.md#security-model) describes what backroom enforces on every surface. The example apps under `examples/` seed demo accounts with known passwords: they are for trying backroom on your own machine, never for a public deployment.
