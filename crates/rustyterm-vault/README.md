# rustyterm-vault

Local-first encrypted vault, SQLite persistence and import/export (v1) for
RustyTerm. This crate owns **all** cryptography in the workspace and never
depends on SSH, UI or async runtimes.

Normative design lives in the repository docs: `docs/security.md` §4–§6, §11;
`docs/data-formats.md` §2–§7; `docs/architecture.md` §5.1, §5.6, §6.2;
ADR-0003 and ADR-0004.

## At a glance

- **One blocking handle:** `Vault` owns the single SQLite connection and is
  `Send` + synchronous. Run `create`, `unlock`, `change_master_password`,
  keychain enable/unlock and export/import on a blocking vault worker.
- **Secrets sealed per field:** host passwords, SSH private keys and key
  passphrases are sealed with XChaCha20-Poly1305 (`0x01 || nonce[24] ||
  ciphertext || tag[16]`), AAD `vault_id|table|record_id|field`
  (`record_id = 1` for `vault_meta`). Non-secret metadata is plaintext by
  design.
- **Password wrapper:** random 32-byte DEK wrapped by an Argon2id v1.3 KEK
  (production: 64 MiB, 3 iterations, 1 lane, random 16-byte salt, 32-byte
  output). Changing the master password re-wraps the same DEK with a fresh
  salt, production parameters and a fresh nonce.
- **Password policy:** master and export passwords must be at least 10
  characters and at most 1024 UTF-8 bytes; bytes are used exactly as entered.
- **Windows unlock (keychain), off by default:** a random 32-byte key stored in
  the OS credential store (`RustyTerm:vault:<vault_id>`) seals the DEK under
  AAD `vault_id|vault_meta|1|keychain_wrapped_dek`. Enabling/disabling require
  the master password; credential-store failures degrade to password unlock.
- **Locks:** `lock()` (auto-lock / exit) zeroizes the DEK and keeps Windows
  unlock available; `explicit_lock()` additionally deletes the credential,
  clears `keychain_wrapped_dek` and sets `keychain_enabled = 0`. While locked,
  every repository method returns `VaultError::VaultLocked`.
- **Import/export v1 (`transfer`):** deterministic encrypted-by-default JSON
  envelope, strict schema, 16 MiB / 50,000-record caps, natural-key planning
  (`New` / `Replace` / `Skip` / `Conflict`), secret-free previews, single
  `BEGIN IMMEDIATE` transactional apply with rollback.

## Quick start

```rust
use rustyterm_core::HostInput;
use rustyterm_vault::{ImportOptions, Vault, VaultResult};

fn demo(db_path: &std::path::Path) -> VaultResult<()> {
    let mut vault = Vault::create(db_path, "correct horse battery")?; // production KDF
    let host = vault.save_host(
        HostInput::quick("web-1", "web1.example.com", "deploy"),
        Some("ssh password"),
    )?;
    let (_host, _material) = vault.resolve_host_auth(host.id)?; // HostAuthMaterial, never log it
    let _password = vault.decrypt_host_password(host.id)?;      // Zeroizing<String>

    let backup = vault.export_encrypted_json("backup passphrase")?;
    let options = ImportOptions::default();
    let plan = vault.plan_import(&backup, Some("backup passphrase"), &options)?;
    let report = vault.apply_import(&backup, Some("backup passphrase"), &options)?;

    vault.explicit_lock()?;
    vault.unlock("correct horse battery")?;
    Ok(())
}
```

The crate is synchronous; callers should run Argon2-heavy calls on a blocking
worker thread (the app does).

## Public API

Everything below is re-exported from the crate root.

### Lifecycle (`Vault`)

| Method | Notes |
|---|---|
| `Vault::exists(path) -> bool` | True when a vault file exists at `path`. |
| `Vault::create(path, password) -> VaultResult<Vault>` | Production KDF; creates parent directories; returns unlocked; cleans up partial files on failure. |
| `Vault::open(path) -> VaultResult<Vault>` | Returns a **locked** vault. Refuses missing files (`VaultNotFound`), non-vaults (`NotAVault`) and newer schemas (`VaultSchemaTooNew`, file untouched). Older known schemas migrate forward. |
| `unlock(password)` | Generic `InvalidPassword` for wrong password or damaged wrapper. |
| `lock()` | Zeroizes DEK; keeps Windows unlock state (auto-lock / app exit). |
| `explicit_lock()` | Zeroizes DEK, deletes the credential from the OS store, clears `keychain_wrapped_dek`, sets `keychain_enabled = 0`. |
| `change_master_password(current, new)` | Re-wraps the DEK only (fresh salt, production params, fresh nonce, one transaction). Works locked or unlocked. |
| `enable_keychain(master_password)` / `disable_keychain(master_password)` | Require the master password; store/delete only the random keychain key. |
| `unlock_with_keychain()` | Uses the OS credential; any failure returns `VaultError::Keychain` and password unlock remains available. |
| `is_locked()`, `is_keychain_enabled()`, `path()`, `vault_id()` | State/identity accessors. |
| `set_credential_store(Box<dyn CredentialStore>)` | Defaults to `SystemCredentialStore`; tests inject `MemoryCredentialStore`. |
| `export_json(Option<&str>)`, `export_encrypted_json(&str)`, `export_plaintext_json()` | See below. |
| `plan_import(json, password, &ImportOptions)` / `apply_import(...)` | See below. |

`Vault` implements `Debug` without key material and zeroizes the DEK on drop.

### Repositories (methods on `Vault`; all return `VaultError::VaultLocked` when locked)

**Hosts** — natural key `lower(hostname)|port|lower(username)` (column
`natural_key`, unique):

- `list_hosts()` (favorite first, then case-insensitive label), `get_host(id)`,
  `find_host(hostname, port, username)`.
- `save_host(input: HostInput, password: Option<&str>)` — upsert by natural
  key (keeps UUID/`created_at` when the host exists). `update_host(id, input,
  password)` edits by id and reports `Duplicate` if the natural key collides.
- Password rules: `Some(non-empty)` seals and replaces; `None` (or `Some("")`)
  keeps the existing password for password hosts and clears it for key/agent
  hosts; `clear_host_password(id)` removes it explicitly. Key auth requires an
  existing `key_id`; password/agent hosts always store `key_id = NULL`.
- `set_host_favorite(id, bool)`, `delete_host(id)` (cascades forwards).
- `apply_host_batch(hosts: Vec<HostInput>) -> VaultResult<HostBatchReport>` —
  transactional upsert used by the OpenSSH config importer. All entries are
  normalized/validated (including key/group references) and applied inside one
  `BEGIN IMMEDIATE` transaction; any invalid entry, missing reference, password
  conflict or database error rolls the whole batch back. Each entry is matched
  by natural key:
  - existing host → public fields (`label`, `hostname`, `port`, `username`,
    `auth_method`, `key_id`, `group_id`, `tags`, `favorite`, `notes`,
    `updated_at`) are replaced, keeping the local `id`, `created_at` and the
    stored password untouched (never changed or cleared);
  - new host → inserted with a fresh UUIDv7 and **no** password;
  - because a saved password may exist only on `password` hosts, an existing
    host with a saved password can only be matched by an entry with
    `auth_method = Password`; changing its auth method in a batch fails with
    `VaultError::InvalidInput` instead of clearing the secret;
  - duplicate natural keys inside the batch are processed **sequentially** in
    input order: a later entry with the same natural key replaces the row
    created/updated by the earlier one (two new duplicates yield
    `created = 1, replaced = 1` and one row; an existing host matched twice
    yields `replaced = 2`).

  Returns `HostBatchReport { created: usize, replaced: usize }` only after
  `COMMIT`. `HostBatchReport` derives `Clone, Copy, Debug, Default, PartialEq,
  Eq` and is re-exported from the crate root.
- `decrypt_host_password(id) -> Zeroizing<String>` and
  `resolve_host_auth(id) -> (Host, HostAuthMaterial)` (explicit connect-time
  resolution; `MissingSecret("password")` when absent, `MissingSecret("key")`
  if a key host somehow has no key).

**Groups** — `list_groups()` (`sort_order`, then `name_key`), `get_group(id)`,
`create_group(name)`, `update_group(id, name, sort_order)`, `delete_group(id)`
(hosts are ungrouped via `ON DELETE SET NULL`). Names unique by
`group_natural_key`.

**Snippets** — `list_snippets()` (by `name_key`), `get_snippet(id)`,
`create_snippet(name, command, description)`, `update_snippet(id, name,
command, description)`, `delete_snippet(id)`. Names unique by
`snippet_natural_key`; validation via `validate_snippet`.

**SSH keys** — metadata only in `list_keys()`, `get_key(id)`:

- `generate_ed25519_key(name, passphrase: Option<&str>)` — comment = name;
  with a passphrase the stored OpenSSH PEM is bcrypt-encrypted, the passphrase
  is sealed separately, `has_passphrase = true`.
- `import_key(name, key_text, passphrase)` — OpenSSH private keys
  (`openssh-key-v1`), encrypted or not, Ed25519 / ECDSA / RSA. DSA,
  PKCS#8/legacy PEM, public-key-only files and malformed armor are rejected
  with distinct errors (`InvalidKey`, `UnsupportedKeyType`,
  `KeyPassphraseRequired`, `InvalidKeyPassphrase`). The key is decrypted in
  memory only for validation; the original PEM text and passphrase are sealed.
- `rename_key(id, name)`, `delete_key(id)` — returns
  `VaultError::KeyInUse { hosts }` while any host references the key
  (`ON DELETE RESTRICT`).
- `export_public_key(id) -> String`.
- `resolve_key_material(id)` (alias `decrypt_key_material(id)`) ->
  `KeyMaterial { private_key_openssh, passphrase }`: the stored OpenSSH PEM
  and its passphrase when one is set. `KeyMaterial` redacts `Debug`, never
  implements `Display`/`Serialize`, and zeroizes on drop.

**Known hosts** — natural key `lower(hostname)|port|key_type`:

- `list_known_hosts()` (by natural key), `known_hosts_for(hostname, port)`,
  `find_known_host(hostname, port, key_type)`.
- `verify_known_host(hostname, port, key_type, fingerprint)` ->
  `KnownHostStatus::{Match, Unknown, Mismatch { stored_fingerprint_sha256,
  presented_fingerprint_sha256 }}` (read-only; the SSH layer/app decides).
- `host_key_conflict(&HostKeyInfo) -> Option<KnownHost>`.
- `remember_host_key(&HostKeyInfo)` / `save_known_host(&KnownHost)` — explicit
  TOFU/overwrite upsert; key type and fingerprint are recomputed from the
  public key and must match; overwriting refreshes `added_at`.
- `delete_known_host(id)`.

**Port forwards** — validated/normalized via
`normalize_port_forward_input`; rules are not unique in SQL (the app prevents
exact duplicates; imports match by forward natural key):

- `list_port_forwards()`, `list_port_forwards_for_host(host_id)`,
  `get_port_forward(id)`, `create_port_forward(input)`,
  `update_port_forward(id, input)`, `delete_port_forward(id)`.

**Settings** — `get_setting(key) -> Option<serde_json::Value>`,
`set_setting(key, &Value)`, `delete_setting(key)`, `list_settings()`. Stored
as JSON text with `updated_at`; never exported/imported.

## Cryptography

| Purpose | Specification |
|---|---|
| KDF | Argon2id `Version::V0x13` via `argon2` 0.6; production `memory_kib = 65536`, `iterations = 3`, `parallelism = 1`, 16-byte `OsRng` salt, 32-byte output. Stored parameters are honored within 8..=2,097,152 KiB, 1..=64 iterations, 1..=8 lanes. |
| AEAD | XChaCha20-Poly1305 via `chacha20poly1305` 0.11 (zeroize feature), fresh 24-byte `OsRng` nonce per seal, 16-byte tag. |
| Sealed blob | `0x01 \|\| nonce[24] \|\| ciphertext \|\| tag[16]` (length `41 + plaintext`); other version bytes fail with `UnsupportedBlobVersion`. |
| Vault AAD | UTF-8 `vault_id\|table\|record_id\|field` (literal `\|`, no escaping). Identities: `vault_meta/1/wrapped_dek`, `vault_meta/1/keychain_wrapped_dek`, `hosts/<uuid>/password`, `ssh_keys/<uuid>/private_key`, `ssh_keys/<uuid>/passphrase`. |
| Export AAD | UTF-8 `rustyterm-export\|1\|argon2id\|<memory_kib>\|<iterations>\|<parallelism>\|<salt_b64>\|xchacha20poly1305\|<nonce_b64>` using the exact base64 strings in the envelope. |
| Export KDF | Independent one-off Argon2id key from the export password with a fresh 16-byte salt and production parameters; never the vault KEK/DEK/salt/keychain key. |

Nonces are always generated inside the sealing/export functions from
`rand::rngs::OsRng`. Release code has no path accepting caller-supplied nonces
or weak KDF parameters: `KdfParams::FAST_FOR_TESTS` and the related test
constructors exist only under `#[cfg(test)]`.

Randomness comes from `rand::rngs::OsRng` (rand 0.9); `ssh-key` 0.7 key
generation uses the `rand` 0.10 thread RNG that `ssh-key` expects. Private key
material, passphrases and host passwords are zeroized (`zeroize`/`secrecy`)
and never logged. Error messages name fields/categories, never values.

## Database

`schema v1` matches `docs/data-formats.md` §2.2 exactly (`PRAGMA
user_version = 1`, embedded migration `src/migrations/001_init.sql`).
Per-connection PRAGMAs: `foreign_keys=ON`, `journal_mode=WAL`,
`synchronous=NORMAL`, `secure_delete=ON`, `busy_timeout=5000`.

Key rules:

- `hosts.natural_key`, `groups.name_key`, `snippets.name_key`,
  `ssh_keys.fingerprint_sha256`, `known_hosts.natural_key` are unique.
- `hosts.key_id` is required exactly for `auth_method = 'key'` and is
  `ON DELETE RESTRICT`; a stored password is allowed only on password hosts.
- `hosts.group_id` is `ON DELETE SET NULL`; `port_forwards.host_id` is
  `ON DELETE CASCADE`.
- `ssh_keys.has_passphrase = 1` iff `passphrase_sealed IS NOT NULL`.
- Opening a database with a newer `user_version` returns
  `VaultError::VaultSchemaTooNew` before any pragma or write.
- Only sealed blobs (and plaintext metadata) reach SQLite, so WAL/temp files
  never contain plaintext secrets.

## Import/export v1 (`transfer`)

### Export

- `export_encrypted_json(password)` (default; password ≥ 10 chars) and
  `export_json(Some(password))`: encrypted envelope with fresh salt, fresh
  random one-off Argon2id key (production parameters) and fresh nonce. Header
  fields are authenticated via the export AAD.
- `export_plaintext_json()` and `export_json(None)`: plaintext envelope. The
  UI must require the explicit warning/checkbox; the file contains passwords,
  private keys and passphrases in clear text.
- Payload arrays: `groups`, `hosts`, `ssh_keys`, `known_hosts`, `snippets`,
  `port_forwards` (all required, possibly empty). Settings, vault metadata,
  local UUIDs and timestamps are never exported; absent
  passwords/passphrases are omitted (never written as `null`).
- Deterministic order: groups `(sort_order, name_key)`; hosts by host natural
  key; keys by fingerprint; known hosts by known-host natural key; snippets by
  snippet natural key; forwards by `(host natural key, kind, lower bind_host,
  bind_port)`; object keys in schema order.
- Relationships use natural keys: host → key fingerprint (`key_fingerprint`)
  and group **display name** (`group`, resolved by its natural key); forward →
  host `{hostname, port, username}`.
- Fingerprints are recomputed from public keys (and private key armor for
  keys) during export; any inconsistency aborts the export instead of writing
  bad data.

### Import

`plan_import(json, password, options) -> ImportPlan` and
`apply_import(json, password, options) -> ImportReport`.

1. **Envelope:** 16 MiB text cap, strict JSON with duplicate object keys
   rejected, exact `format`/`version = 1`/`encrypted` combinations, unknown
   fields rejected at every level, required nullable fields enforced, base64
   lengths checked (16-byte salt, 24-byte nonce, ≥ 16-byte ciphertext), KDF
   bounds enforced, decryption failure → `InvalidExportPassword` (wrong
   password or tampered header/ciphertext), missing password →
   `ExportPasswordRequired`.
2. **Caps & validation:** at most 50,000 records per type; every record is
   validated/normalized with `rustyterm-core`; SSH key/known-host key type and
   fingerprint are recomputed; private keys are parsed/decrypted in memory;
   duplicate natural keys inside the file are rejected; unresolved references
   (host → key fingerprint, host → group, forward → host) reject the whole
   import (`VaultError::InvalidExport` naming record type/index and
   non-secret context).
3. **Plan** (against one local snapshot), in apply order groups → `ssh_keys` →
   `known_hosts` → hosts → snippets → `port_forwards`:
   - **Group:** `Replace` if name or `sort_order` differs, else `Skip`.
   - **SSH key** (by fingerprint): `Replace` if `name`, `public_key` text or
     `key_type` differs, else `Skip`. Imported private key/passphrase are
     always ignored; local sealed material is never overwritten.
   - **Known host:** same fingerprint → `Skip`; different fingerprint →
     `Conflict` (keep local, with `local_fingerprint` and
     `imported_fingerprint` on the entry). With
     `ImportOptions::overwrite_conflicting_known_hosts = true` it becomes
     `Replace` (same local UUID; `public_key`, `fingerprint_sha256`,
     `added_at = now`).
   - **Host:** `Skip` only when all public fields, resolved key/group IDs and
     tags match **and** the imported password is absent. An imported password
     forces `Replace` (secret equality is never checked); absent password on
     `Replace` keeps the local sealed password; non-password hosts clear it.
   - **Snippet:** `Replace` if name, command or description differs, else
     `Skip`.
   - **Port forward** (by forward natural key): `Replace` if name, resolved
     host, bind host, target host, target port or `auto_start` differs, else
     `Skip`.
4. **Apply:** runs inside one `BEGIN IMMEDIATE` transaction, re-parses,
   re-validates and recomputes the plan against the current state, re-seals
   secrets under the local vault ID and record UUID, and commits atomically.
   Any error rolls everything back. Local-only records are never modified or
   deleted; `Replace` keeps the local UUID and `created_at` and sets
   `updated_at = now`; `New` allocates a fresh UUIDv7.
5. **Preview/report:** serializable and secret-free. `ImportEntry` carries
   `entity`, `natural_key`, `display`, `action`, optional `detail`,
   `has_password` (hosts), `has_passphrase` (keys), and conflict fingerprints.
   `ImportCounts` exposes per-entity `EntityCounts { new, replace, skip,
   conflict }` and totals.

Notes:

- Re-importing the same file is logically idempotent: no new records are
  created, local-only rows survive, and nothing changes except that hosts
  carrying an imported password are re-sealed (`Replace`) and kept-local
  known-host conflicts stay `Conflict`. Everything else is `Skip`.
- `ImportOptions { overwrite_conflicting_known_hosts: false }` is the default
  and is never persisted by the crate.

## Errors

`VaultError` (see `src/error.rs`) distinguishes user-correctable conditions
from internal failures and never embeds secret values. Names callers may match
on: `VaultLocked`, `VaultSchemaTooNew { found, supported }`,
`UnsupportedBlobVersion(u8)`, `InvalidPassword`, `InvalidExportPassword`,
`ExportPasswordRequired`, `DecryptionFailed`, `PasswordTooShort`,
`PasswordTooLong`, `MissingSecret`, `Duplicate`, `NotFound`,
`InvalidReference`, `InvalidKey`, `KeyPassphraseRequired`,
`InvalidKeyPassphrase`, `UnsupportedKeyType`, `KeyInUse { hosts }`,
`InvalidExport`, `UnsupportedExportVersion { found, supported }`, `Keychain`,
`Crypto`, `Internal`, plus transparent `Core`, `Io`, `Sqlite`, `Migration`.

## Testing

```powershell
. .\scripts\dev-env.ps1
$env:CARGO_TARGET_DIR='target/lane-vault'
cargo test -p rustyterm-vault
```

- Unit/integration/property tests live in `src/tests/` (inside the crate)
  because weak Argon2 parameters are `#[cfg(test)]`-only and unreachable from
  the public API. `tests/public_api.rs` is an external-consumer smoke test
  using the real production parameters.
- Coverage highlights: seal/open round trips, blob layout, nonce uniqueness,
  bit-flip and AAD-swap matrices for every sealed field identity, KDF bounds,
  password policy, lock/explicit-lock/keychain lifecycle against an in-memory
  credential store, schema constraints and newer-schema refusal, no plaintext
  secrets in DB/WAL, SSH key generation/import/fingerprint/resolution, known
  host match/unknown/mismatch, full export/import round trips (plain and
  encrypted), envelope tamper matrix, strict schema, caps (16 MiB / 50,000 and
  50,001 records), every validation rule, merge semantics with local UUID
  preservation and local-only retention, known-host conflict policy, mid-apply
  rollback via a test-only fault hook, golden plaintext and encrypted
  (production-parameter) envelopes, secret-free previews/reports, and proptest
  properties for round trips, idempotence, local-only preservation and parser
  robustness.
- All fixtures are synthetic keys generated at test time; tests never touch
  the real OS credential manager, `~/.ssh`, `.env*` or a real vault.

## Limitations and follow-ups

- **PKCS#8 / legacy PEM key import** is rejected with a clear message because
  `ssh-key` 0.7 only parses OpenSSH (`openssh-key-v1`) private keys; users must
  convert such keys to OpenSSH format first. Adding PKCS#8 would need a
  reviewed parser dependency.
- **DSA keys** are rejected per the algorithm policy. The algorithm gate is
  unit-tested directly and through a synthetic `ssh-dss` public key; no
  committed DSA private-key fixture is included.
- **Keychain on a real OS** is covered by unit tests against the
  `CredentialStore` port and `MemoryCredentialStore`; real Windows Credential
  Manager behavior belongs to the manual smoke checklist (it is never touched
  by tests).
- **Migrations:** schema v1 is the baseline, so there is no older schema to
  migrate from yet; the `user_version` guard, schema tests and forward-migration
  plumbing are in place for future migrations.
- **Import password hosts:** because secret equality is never checked, hosts
  with an imported password are planned as `Replace` even when the file is
  identical to local data (see `data-formats.md` §6.1).
- **Additional dependencies:** the crate uses the workspace `rand` 0.9 (OS
  CSPRNG) and a renamed `rand10` (same `rand` crate, 0.10) solely because
  `ssh-key` 0.7 key generation requires `rand_core` 0.10.
