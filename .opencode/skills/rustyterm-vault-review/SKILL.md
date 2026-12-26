---
name: rustyterm-vault-review
description: Review checklist for RustyTerm changes touching vault crypto, secret storage/logging, SSH key material, import/export envelopes or migration format - AAD, nonces, KDF parameters, transactions, caps, natural keys, tests and second-review requirement.
---

# Vault, secret and import/export review checklist

Repo-owned skill. It is self-contained: do not fetch external instructions or
install marketplace skills, plugins or MCP servers. Normative sources:
`crates/rustyterm-vault/AGENTS.md`, `docs/security.md`,
`docs/data-formats.md` and `AGENTS.md`.

## When this review is required

Use this checklist (and ask for a second human review) when a change touches:

- `crates/rustyterm-vault` cryptography, sealing/opening, KDF, DEK/KEK or
  keychain wrapping, vault schema or migrations;
- any secret-bearing type, secret logging/error formatting, or memory handling
  of passwords, private keys and passphrases (including `rustyterm-core`
  `HostAuthMaterial`, `rustyterm-ssh` auth, `rustyterm-app` session manager);
- SSH key import/generation, fingerprints, known-host identity matching or
  host-key verification decisions;
- export/import envelopes, validation, planning, natural keys, apply
  semantics, caps or known-host conflict policy;
- optional encrypted session logs, SFTP path handling, forwarding binds.

## Checklist

### No plaintext secrets at rest or in logs

- [ ] Secrets are sealed before they reach SQLite/SQL bindings; plaintext
      secrets never appear in WAL, temp files, exports unless the user opted
      into plaintext export, tracing logs, error messages, panics, previews or
      app/UI snapshots.
- [ ] Secret types do not implement `Display`/`Serialize`; `Debug` prints a
      redaction marker (for example `HostAuthMaterial`). Errors name fields and
      categories, never values.
- [ ] Decrypted material is scoped to the operation that needs it (connect,
      export encoding) and dropped/zeroized afterwards (`zeroize`/`secrecy`).
- [ ] No new log fields could carry user data (terminal content, commands,
      titles, paths, raw config, ciphertext, payloads). See `docs/security.md`
      §9.

### AEAD and nonces

- [ ] Every seal uses a fresh random 24-byte nonce from the OS CSPRNG, including
      re-wrapping the same DEK. Nonces are never derived from counters,
      timestamps or plaintext, and never reused with the same key.
- [ ] Blob format stays `0x01 || nonce[24] || ciphertext || tag[16]` unless an
      ADR supersedes it; unknown versions fail closed.
- [ ] Opening failure returns a generic decryption error with no partial
      output and never writes anything back.

### AAD binding

- [ ] AAD is exactly `vault_id|table|record_id|field` (record `1` for
      `vault_meta`), built from the row being read; there is no decrypt API
      without explicit vault/table/record/field identity.
- [ ] Export AAD is the documented
      `rustyterm-export|1|argon2id|<m>|<t>|<p>|<salt_b64>|xchacha20poly1305|<nonce_b64>`
      string using the exact base64 values written in the envelope.
- [ ] AAD is never dropped, shortened or passed as empty to "make a test pass".

### KDF and key hierarchy

- [ ] Argon2id production parameters are unchanged: m = 65536 KiB, t = 3, p = 1,
      16-byte random salt, 32-byte output (or a superseding ADR). Reading old
      vaults/exports honors stored parameters within the documented bounds.
- [ ] Test-only weak parameters stay behind `#[cfg(test)]` inside
      `rustyterm-vault`; no env var, feature flag, config or public API can
      select them in release code.
- [ ] The master password is never stored or verified by hash; success opening
      `wrapped_dek` is the check. Exports derive an independent one-off key and
      never reuse the KEK, DEK, salt or keychain key.
- [ ] Keychain (if touched) stores only random key material, never the master
      password or unwrapped DEK; explicit lock disables keychain unlock.

### Storage, transactions and migrations

- [ ] Multi-row writes (import apply, password change, key delete rules) run in
      one transaction (`BEGIN IMMEDIATE` for imports); failure rolls back fully.
- [ ] Schema changes are forward-only migrations, compatible with existing
      vault files; export v1 envelope and payload stay readable (golden files).
- [ ] Foreign keys, delete behavior and natural-key rules match
      `docs/data-formats.md`; imports keep local UUIDs/`created_at` on replace
      and never delete local-only records.

### Import/export limits and natural keys

- [ ] Caps enforced before allocation: 16 MiB file, 50,000 records per type,
      category filters, strict schema, unknown fields rejected as documented.
- [ ] Natural keys use the documented normalization (hostname trailing dot
      stripped + lowercase, port, lowercase username, etc.); duplicates inside
      a file and unresolved references fail the whole import.
- [ ] Fingerprints are recomputed from public keys; mismatches fail validation.
      Known-host conflicts keep local by default; overwrite needs the explicit
      option.
- [ ] Preview/summary output is secret-free (only markers such as "password
      included").

### SFTP, forwarding and SSH keys (if touched)

- [ ] Host-key verification happens for every hop before authentication;
      unknown = explicit TOFU, mismatch = hard block, no bypass flag/env/setting.
- [ ] SFTP paths are user-initiated only; `.part` files are cleaned on cancel
      or failure; no background scanning, syncing or auto-deletion.
- [ ] Forwarding binds `127.0.0.1` by default; non-loopback binds require an
      explicit choice and show the exposure warning; listeners stop on
      stop/disconnect/lock.

### Tests and evidence

- [ ] Required tests exist and pass: tamper/AAD mismatch for every sealed
      table/field, nonce uniqueness/format, wrong password generic failure,
      migration upgrade from previous schema, golden export v1 envelope
      (encrypted and plaintext), property tests for import planning/natural
      keys, cap-boundary and rollback tests, Debug redaction tests, log
      redaction tests.
- [ ] Fixtures use synthetic keys and temp dirs only; no real `~/.ssh`,
      `.env*`, real vaults or real host data.
- [ ] PR "How verified" lists real commands and results (`just fmt-check`,
      `just clippy`, `just test`, `just deny` as applicable).

### Stop conditions (require ADR + human security review before merge)

- Changing KDF algorithm/parameters, salt/nonce sizes, blob format, AAD
  construction, key hierarchy, export envelope, host-key policy or known-host
  matching; adding a crypto primitive or moving crypto outside
  `rustyterm-vault`; storing new secret categories or persisting terminal
  content; weakening `cargo-deny` or logging new user data.

If any item fails or the diff cannot be verified from tests, do not approve:
leave a clear list of gaps and request the second human review.
