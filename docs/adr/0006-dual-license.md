# ADR-0006 — Dual license MIT OR Apache-2.0

- **Status:** Accepted
- **Date:** 2026-12-25
- **Related:** [PRD.md](../PRD.md) §1, §7 · [ADR-0007](0007-rune-pinning-and-supply-chain.md) · `Cargo.toml` workspace `license`

## Context

RustyTerm is an open-source desktop application intended for individual developers, homelab operators and professionals who may use it at work. The project needs a license that:

- is permissive and business-friendly, with no copyleft obligation on internal or commercial use;
- is familiar to Rust users and compatible with the Rust crate ecosystem;
- offers an explicit patent grant;
- allows the project to be distributed in source and binary form (Windows ZIP) with minimal friction.

The Rust ecosystem convention is dual licensing under MIT OR Apache-2.0. The product also bundles third-party fonts (IBM Plex Sans, Cascadia Mono) under the SIL Open Font License 1.1, which must remain under their own license.

## Decision

1. **All original RustyTerm code is dual-licensed under `MIT OR Apache-2.0`**, expressed as `license = "MIT OR Apache-2.0"` in the workspace manifest and shipped with `LICENSE-MIT` and `LICENSE-APACHE` at the repository root. Users may choose either license.
2. **Contributions** are accepted under the same dual license, with no separate CLA. Contributors affirm they have the right to submit the work.
3. **Bundled assets keep their own licenses:** IBM Plex Sans and Cascadia Mono are distributed under SIL OFL 1.1 with their license texts included in the repository and in release artifacts; third-party notices for Rust dependencies are generated from the lockfile for releases.
4. **Dependency license policy** is enforced by `cargo-deny` from `deny.toml`, which is the operational source for the allowlist. Anything not listed is denied.
   - allowed: MIT, Apache-2.0, Apache-2.0 WITH LLVM-exception, BSD-2-Clause, BSD-3-Clause, ISC, Zlib, 0BSD, BSL-1.0, CC0-1.0, Unicode-3.0, Unicode-DFS-2016, CDLA-Permissive-2.0, SIL OFL 1.1 (bundled fonts), and MPL-2.0 as a reviewed allowance for file-level weak copyleft in otherwise acceptable dependencies;
   - denied: GPL, AGPL, SSPL and other copyleft licenses that would change the project's distribution obligations;
   - workspace crates are not exempt: `[licenses.private] ignore = false` checks them against the same allowlist;
   - license exceptions (`exceptions` / `clarify`) are empty unless added by a reviewed change with the exact crate and license named.
5. **Adding a new allowed license or dependency exception** is a human checkpoint and requires updating `deny.toml` (and this ADR or a superseding ADR) with review.

## Consequences

### Positive

- Maximum adoption: users who prefer MIT get the simplest permissive terms; users who care about patent grants choose Apache-2.0.
- Matches the Rust ecosystem, making dependency license compatibility straightforward and contributions familiar.
- Explicit patent grant is available (Apache-2.0) without imposing copyleft on the whole application.

### Negative / costs

- Two license files and a dual-license notice in the README must be maintained; release artifacts must include both plus third-party notices.
- `cargo-deny` will reject copyleft dependencies, which occasionally excludes useful crates.
- Attribution obligations (MIT/Apache notices, OFL font texts) must be kept accurate in the About screen and release ZIP.

### Neutral

- No trademark policy is defined by this ADR; the RustyTerm name and icon usage in forks is governed separately by the maintainers.

## Alternatives considered

| Alternative | Why rejected |
|---|---|
| MIT only | Simpler, but no explicit patent grant and diverges from the dominant Rust convention |
| Apache-2.0 only | Good patent grant, but slightly more notice obligations and some users prefer MIT for minimal terms |
| GPL-3.0 / AGPL-3.0 | Copyleft restricts use in closed environments and conflicts with the goal of broad individual and professional adoption |
| Source-available / custom license | Not open source under OSI; contradicts the project's open-source commitment |

## Review trigger

Changing the project license or the allowed dependency license set requires a superseding ADR approved by a human maintainer.
