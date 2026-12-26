# ADR-0003 — Local vault: hybrid encryption over plaintext SQLite

- **Status:** Accepted
- **Date:** 2026-12-25
- **Related:** [security.md](../security.md) §4–§6 · [data-formats.md](../data-formats.md) §2–§3 · [architecture.md](../architecture.md) §6.2

## Context

RustyTerm stores hosts, groups, SSH keys, known hosts, snippets, port-forwarding rules and settings in a local SQLite database (`vault.db`). Some fields are secrets: host passwords, SSH private keys and key passphrases. Everything else is metadata (labels, hostnames, usernames, notes, snippet commands, public keys, settings).

Requirements:

- Secrets must be unreadable at rest without the master password, including in copies of `vault.db` and its SQLite WAL.
- The vault must be portable across Windows machines through an export file that has its own password.
- Unlock must be usable interactively on a desktop (memory-hard KDF without freezing the UI).
- Password changes should be cheap and safe.
- The design must be auditable, pure Rust where possible, and build cleanly on Windows without native crypto/SQLCipher build systems.
- Optional convenience unlock via Windows Credential Manager must never store the master password.
- There is no recovery mechanism.

## Decision

Use **plaintext SQLite with per-field authenticated encryption** and a wrapped random data-encryption key ("hybrid encryption"):

1. **Storage:** `rusqlite` 0.43 (bundled SQLite) with `rusqlite_migration` 2.9. Metadata columns are plaintext, documented as such in the UI and docs. No SQLCipher in v0.1/v0.2.
2. **Key hierarchy:**
   - Master password → **KEK** via Argon2id (version 0x13), production parameters `m = 64 MiB`, `t = 3`, `p = 1`, 16-byte random salt, 32-byte output.
   - Random 32-byte **DEK** generated at vault creation.
   - `wrapped_dek = XChaCha20-Poly1305(DEK, key = KEK, 24-byte random nonce)`, stored in `vault_meta` together with the KDF parameters and salt.
3. **Per-field sealing:** secret fields are sealed with the DEK using XChaCha20-Poly1305, a fresh 24-byte random nonce per seal, and blob format `0x01 || nonce || ciphertext || tag`. AAD is `vault_id|table|record_id|field` (UTF-8), binding each blob to its vault, table, record and column.
4. **Password change:** verify the current password, derive a new KEK with a new salt, re-wrap the same DEK, update the wrapper in one transaction. Per-field blobs are not re-encrypted.
5. **Optional Windows Credential Manager unlock (off by default):** RustyTerm generates a random keychain key, stores it in Windows Credential Manager under a target derived from `vault_id`, and stores `keychain_wrapped_dek` sealed by that key in `vault_meta`. The master password is never stored. Enabling requires the master password. Explicit lock (and disabling) deletes the credential and clears the wrapper; auto-lock keeps it available.
6. **No recovery:** there is no escrow, recovery key or backdoor. Losing the master password (and, if disabled, the keychain path) loses the vault.
7. **Exports:** encrypted exports never reuse the vault salt, KEK, DEK or keychain key. Each export derives a one-off key with Argon2id from a dedicated export password and a fresh salt; the envelope header is authenticated as AAD.
8. **Crypto location:** all primitives, blob formats, AAD construction and key handling live only in `crates/rustyterm-vault`. Test-only weak KDF parameters are compiled only under `#[cfg(test)]` and are unreachable from the public API.

## Consequences

### Positive

- No native crypto build dependency (no SQLCipher, OpenSSL); `rusqlite` bundled SQLite builds with the standard Rust toolchain.
- Per-field AAD detects moved, replayed or swapped blobs across fields, rows, tables and vaults, not just tampered pages.
- Metadata stays queryable and sortable in SQL (search, tags, filtering, natural-key uniqueness) without decrypting the whole database.
- Master password rotation is a single small transaction.
- Export passwords are independent from the vault password and from each other.

### Negative / costs

- **Metadata is not confidential.** Hostnames, usernames, labels, notes, snippet commands, public keys, known-host entries, settings and the fact that a host has a password are visible in the file. This must be stated in onboarding and Settings and is part of the threat model.
- Every path that writes a secret field must seal it correctly and every read must use the right AAD; this is enforced by keeping sealing inside the vault crate and testing AAD binding per field.
- While the vault is unlocked, the DEK and decrypted values necessarily exist in process memory; protection against a compromised OS session is out of scope.
- SQLite WAL/journal files contain sealed blobs and plaintext metadata; they never contain plaintext secrets, but they do contain metadata.

### Neutral

- A future decision to encrypt metadata, or to adopt SQLCipher/page encryption, requires a new ADR. It cannot be added as a "minor tweak" because it changes the on-disk format and threat model.

## Alternatives considered

| Alternative | Why rejected |
|---|---|
| SQLCipher with a password-derived key | Native build complexity on Windows; page-level encryption still requires the same key-management and export design; while unlocked every page is readable anyway, so it does not replace per-field care; adds no protection for the "unlocked process" case that is already out of scope |
| Plaintext SQLite | Fails the core requirement that secrets are sealed at rest |
| OS-only protection (DPAPI / Credential Manager encrypting the vault) | Ties the vault to one Windows account, blocks portable encrypted exports with their own password, and still needs a key hierarchy |
| Encrypting every column, including metadata | Much higher complexity (per-row indexes, search, uniqueness) for a threat (metadata privacy) the product does not claim in v0.2 |
| Encrypting the whole file with a password-derived key | Full-file rewrites for every change, no SQL migrations on the clear schema, same unlocked-memory exposure; export still needs its own design |

## Review trigger

Any change to KDF parameters, salt/nonce sizes, blob format, AAD construction, key hierarchy, keychain wrapping or export encryption requires an ADR and security review (`security.md` §14).
