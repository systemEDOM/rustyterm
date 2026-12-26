# ADR-0004 — Import/export: natural-key merge with a known-host conflict exception

- **Status:** Accepted
- **Date:** 2026-12-25
- **Related:** [data-formats.md](../data-formats.md) §3–§7 · [security.md](../security.md) §11 · [PRD.md](../PRD.md) §5.8

## Context

Users need to move RustyTerm data between machines, keep encrypted backups, and merge hosts/keys from another vault without losing local work. The format must work between vaults that generated unrelated UUIDs, and imports must never silently destroy trust or data.

Requirements:

- Portable export file with its own password, independent of the source vault's master password.
- Deterministic matching between imported records and local records.
- No deletion of local-only records.
- Secrets must be preserved where the imported file lacks them or where local material is more complete.
- A changed server host key must never silently replace a trusted key.
- Import must be previewable before any write and atomic on apply.

## Decision

### Format

- Envelope `rustyterm-export` version 1, JSON, encrypted by default (one-off Argon2id key + XChaCha20-Poly1305, AAD binds the header). Plaintext export exists only behind an explicit warning and checkbox.
- Exports include groups, hosts (optional password), SSH keys (private key + optional passphrase), known hosts, snippets and port-forwarding rules. Settings, workspace state, jump chains, local UUIDs and timestamps are excluded.

### Natural keys

Records match by normalized business identity, never by label or UUID:

| Record | Natural key |
|---|---|
| Host | normalized hostname + port + lowercase username |
| Group / Snippet | trimmed, case-folded name |
| SSH key | `SHA256:` fingerprint of the public key |
| Known host | normalized hostname + port + key type |
| Port forward | host natural key + kind + lowercase bind host + bind port |

References inside the file use natural keys: host → key fingerprint and group name; port forward → host triple.

### Validation before planning

The whole import fails validation (nothing applied) for oversized files (16 MiB), more than 50,000 records per type, unsupported format/version, unknown fields, duplicate natural keys inside the file, fingerprint/public-key/private-key mismatches, invalid records, or references that resolve neither in the file nor in the local vault (host's key fingerprint, host's group, forward's host). Known-host entries whose natural key appears twice in the file are duplicates and rejected; conflicts are defined only against local entries.

### Plan and apply

- Every record is classified as **New** (insert), **Replace** (update existing), **Skip** (identical, no write) or **Conflict** (known-host exception below).
- Replace keeps the local UUID and `created_at` and updates `updated_at`; New allocates a fresh UUID and timestamps. Local-only records are never modified or deleted.
- **Existing SSH key fingerprint:** local private key material and passphrase are always kept. Imported private material for an existing fingerprint is ignored; at most name/public-key text metadata is updated.
- **Host password:** an imported non-null password replaces the local sealed password; an absent/null password keeps the local password (or leaves a new host without one). A non-null imported password forces Replace because equality cannot be checked without exposing secrets.
- **Known-host conflict exception:** if a local entry has the same host/port/key type but a different fingerprint, the entry is a Conflict. Default is **keep local**, reported in the summary; replacing requires an explicit per-import checkbox ("Replace conflicting known hosts"). Mismatched keys are never treated as ordinary Replace.
- Preview and summary are secret-free.
- Apply runs in a single SQLite `BEGIN IMMEDIATE` transaction in dependency order (groups → keys → known hosts → hosts → snippets → forwards), recomputes the plan against current state, and commits all or rolls back all.

## Consequences

### Positive

- Renaming a host locally does not create a duplicate on the next import; merges work across unrelated vaults.
- Local key material and local trust survive imports unless the user explicitly opts into replacing known hosts.
- All-or-nothing apply with a preview gives predictable results; repeated import of the same file is idempotent (second run is all Skip, plus kept-local conflicts).
- References are validated, so imported hosts and forwards cannot point at missing records.

### Negative / costs

- Natural keys are heuristics: two hosts that differ only by label are the same host by definition, and users cannot import both under one natural key. A true "duplicate but intentionally different" host cannot exist in one vault.
- A file with duplicate natural keys or unresolved references is rejected entirely rather than partially imported.
- Hosts exported without passwords (or from a vault where the password was absent) do not clear existing local passwords on import; clearing requires editing locally.
- Forward natural keys are derived from the host's current natural key, so editing a host's hostname/username/port changes its forwards' identity on a later import.
- Settings and jump chains are not exported in v1; moving them requires re-creating them (a v2 format change would be required).

### Neutral

- Known-host conflicts can be overwritten only via the explicit import option; the connection flow itself never offers to replace a mismatched key.

## Alternatives considered

| Alternative | Why rejected |
|---|---|
| Match by UUID | UUIDs are per-vault; imports into another vault would duplicate everything or require UUID rewriting |
| Match by label | Labels are user-edited display names; collisions and accidental overwrites |
| Last-write-wins for everything | Would let an old export silently replace a changed server key and overwrite local key material |
| Wipe-and-replace import | Deletes local-only data; unacceptable for backups and merges |
| Per-record conflict dialogs | Too much UI complexity for v1; a single explicit opt-in for known hosts covers the only security-sensitive conflict |
| Include settings and workspace in export | Workspace references local state and has no meaning on another machine; settings are device preferences; jump chains need a portable format decision |

## Review trigger

Changing natural-key components, conflict defaults, key-material preservation or the plan/apply transaction model requires a new export format version, updated golden fixtures and a superseding ADR.
