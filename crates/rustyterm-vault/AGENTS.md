# AGENTS.md — `crates/rustyterm-vault`

This crate is the **only** place in the workspace where cryptography, the
SQLite vault file and import/export formats live. Read the root
[`AGENTS.md`](../../AGENTS.md), [`docs/security.md`](../../docs/security.md),
[`docs/data-formats.md`](../../docs/data-formats.md), ADR-0003, ADR-0004 and
ADR-0006 before changing anything here.

## Non-negotiable invariants

- **Crypto lives here and only here.** No other crate imports crypto
  primitives or implements crypto logic. Use the reviewed crates already in
  `Cargo.toml` (`argon2`, `chacha20poly1305`, `rand`, `sha2`, `ssh-key`,
  `secrecy`, `zeroize`); no custom constructions, no new crypto dependencies
  without review.
- **Primitives and parameters are fixed by `docs/security.md` §5:**
  Argon2id (m = 65536 KiB, t = 3, p = 1, 16-byte salt, 32-byte output),
  XChaCha20-Poly1305 (24-byte random nonce, 16-byte tag), blob format
  `0x01 || nonce || ciphertext || tag`. Production values only in release
  code paths; test-only weak parameters must stay behind `#[cfg(test)]` and
  must never be selectable by the public API, a feature flag, environment
  variable, config or UI.
- **Nonces:** fresh random 24-byte nonce from the OS CSPRNG for every seal,
  including re-wraps. Never derived from counters, timestamps or plaintext;
  never reused with a key. Sealing APIs never accept caller-supplied nonces.
- **AAD is mandatory and exact.** Vault fields bind
  `vault_id|table|record_id|field` (`record_id` = `1` for `vault_meta`).
  Export envelope AAD is the documented string in `docs/security.md` §5.6 and
  `docs/data-formats.md` §3.3. No decrypt API without explicit identity; never
  drop or shorten AAD to make something work.
- **Never leak secrets.** Passwords, private keys, passphrases, DEK/KEK,
  wrapped blobs and export payloads never reach logs, error messages, panics,
  previews, `Debug` output or SQLite plaintext. Secret wrappers redact
  `Debug`, never implement `Display`/`Serialize`, and zeroize on drop. Errors
  are generic on decryption failure and reference field names, not values.
- **No algorithm, KDF, AAD, blob-format, envelope, host-key-policy or schema
  changes without an ADR + human security review.** Existing ADRs are
  immutable; supersede them. `crates/rustyterm-vault` changes in those areas
  need the second review checklist in
  `.opencode/skills/rustyterm-vault-review/SKILL.md`.
- `#![forbid(unsafe_code)]`; no `unwrap`/`expect` in non-test code where an
  error can be returned.

## Module map

Keep this map current when modules move (update it in the same PR):

| Path | Responsibility |
|---|---|
| `src/lib.rs` | Public surface, crate docs, re-exports; crate-private modules. |
| `src/vault.rs` | `Vault` lifecycle: create/open/unlock/lock, master password change, optional remember-device, repository methods on the single writer connection. |
| `src/crypto.rs` | Crate-private Argon2id KDF, XChaCha20-Poly1305 seal/open, `0x01` blob layout, AAD construction, `KdfParams`, export envelope crypto. |
| `src/keychain.rs` | Optional "remember this device" key in Windows Credential Manager wrapping the DEK; never stores the master password or unwrapped DEK; graceful failure. |
| `src/secret.rs` | Secret-bearing wrappers: redacted `Debug`, no `Display`, zeroize on drop. |
| `src/db.rs` | SQLite connection setup (foreign keys on), embedded migrations, row-mapping helpers. |
| `src/migrations/` | Forward-only schema migrations (currently `001_init.sql`). Never edit a shipped migration; add the next one. |
| `src/repo/` | One module per entity (`hosts`, `groups`, `keys`, `known_hosts`, `snippets`, `forwards`, `settings`, `mod`): SQL, sealing/unsealing, validation via `rustyterm-core`. |
| `src/transfer/` | Import/export v1: `envelope` (encode/decode/encrypt), `validate` (caps, schema, fingerprints), `plan` (natural-key diff and preview), `apply` (single transaction), `mod` (public API). |
| `src/error.rs` | `VaultError` types; user-correctable vs internal; never embeds secrets. |

The crate stays synchronous and free of SSH, UI and async runtime
dependencies. Callers run Argon2-heavy calls on a blocking thread.

## Required tests (evidence in the PR)

- Seal/open round trip (empty, small, multi-KiB); blob layout and length;
  two seals of the same plaintext use different nonces/ciphertexts.
- Wrong key, modified version/nonce/ciphertext/tag, and swapped AAD (wrong
  vault, table, record or field) fail authentication with no plaintext.
- Wrong master password fails generically; password change keeps the DEK,
  stores a fresh salt and fresh wrapper nonce, and old password stops working.
- Lock zeroizes/drops the DEK; every repository call returns `Locked`; no
  secret is cached between calls; explicit lock disables keychain unlock.
- Migration test from the previous schema version; fresh schema matches
  `docs/data-formats.md`.
- Export v1 golden files (encrypted and plaintext), envelope AAD tamper tests,
  cap boundaries (16 MiB file, 50,000 records per type), invalid references,
  duplicate natural keys, fingerprint mismatches.
- Import plan/preview is secret-free; apply is all-or-nothing (rollback on
  failure); replace keeps local UUID/`created_at`; local-only records are
  never deleted; known-host conflicts keep local unless explicitly
  overwritten; property tests for natural-key planning.
- Redaction tests: `Debug` of secret types hides values; logs/errors never
  carry secrets.
- Synthetic keys and temp directories only. Never read `~/.ssh`, `.env*` or a
  real `%LOCALAPPDATA%\RustyTerm` vault/database from code, tests or examples.

## Compatibility rules

- Migrations are forward-only and transactional; opening an older vault must
  upgrade safely, and opening a newer schema must fail closed.
- Export envelope v1 (`rustyterm-export`), payload shape, natural keys and
  caps are normative in `docs/data-formats.md`. Changing them requires an ADR
  and a new version, not an edit to v1.
- Apply import inside one `BEGIN IMMEDIATE` transaction; validate and plan
  before any write; decrypted payloads are zeroized after commit/rollback.

## When to stop

Stop and ask when a change would alter KDF parameters, salt/nonce sizes, blob
format, AAD, key hierarchy, schema compatibility, export format, or host-key
trust rules; when a test would need real secrets or real hosts; or when a
gate cannot pass without weakening policy.
