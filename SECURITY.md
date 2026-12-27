# Security Policy — RustyTerm

RustyTerm stores SSH passwords and private keys, so security reports are taken
seriously. Thank you for reporting responsibly.

## Supported versions

| Version | Status | Security fixes |
|---|---|---|
| 0.2.x | Supported (`v0.2.0` was the first release; `v0.2.1` is current) | Best effort while pre-1.0 |
| < 0.2 | Never released | Not supported |

`v0.2.1` is the current patch release and `0.2.x` is the only supported line: fixes land on
`main` and in the next release, and no older line receives backports.

The vault cryptography has **not** had an external audit. The design and threat
model are documented in [docs/security.md](docs/security.md); reports showing a
gap between that document and the code are especially valuable.

## Verifying releases

Release artifacts are built in CI from a reviewed tag, signed with the offline
release key (`SHA256SUMS.txt.sig`, Ed25519 over the exact `SHA256SUMS.txt`),
verified before publishing, and published from a draft with build-provenance
attestations. Immutable releases are enabled so published tags and assets
cannot be changed. Release binaries in v0.2 are **not** Authenticode-signed or
notarized (SmartScreen/Gatekeeper may warn). Once a release exists, verify a
download with `SHA256SUMS.txt` + the embedded public key and
`gh attestation verify <asset> --repo systemEDOM/rustyterm`. Never trust a
manifest or binary from an unofficial mirror.

## Reporting a vulnerability

**Do not open a public issue, pull request or discussion for a vulnerability.**

Report privately through GitHub Security Advisories (private vulnerability
reporting) for this repository:

<https://github.com/systemEDOM/rustyterm/security/advisories/new>

If that form is unavailable, contact the maintainer
[@systemEDOM](https://github.com/systemEDOM) on GitHub to agree on a private
channel before sharing details.

Please include:

- affected commit or version and platform;
- a description of the issue and its impact;
- minimal reproduction steps or a proof of concept;
- any suggested fix or mitigation.

**Never include real credentials, private keys, `vault.db` files, exports, logs
or screenshots from your real usage.** Use synthetic keys and a throwaway vault
created for the report, and redact hostnames and usernames.

## In scope

- **Vault cryptography** in `crates/rustyterm-vault`: Argon2id parameters and
  salt handling, XChaCha20-Poly1305 sealing/opening, nonce generation or reuse,
  AAD construction and binding, DEK wrapping, master-password change, keychain
  (Windows Credential Manager) wrapper, optional session-log encryption.
- **Secret handling**: plaintext secrets at rest, in logs, error messages,
  previews, `Debug`/`Display` output, or memory surviving lock.
- **Host-key verification**: TOFU flow, mismatch handling, verification of every
  jump hop, known-host identity matching, and any bypass.
- **Import/export**: envelope parsing and validation, caps, fingerprint checks,
  natural-key planning, transaction/rollback and merge semantics.
- **SFTP path handling**: path traversal, `.part` handling, overwrite behavior,
  local destination handling.
- **Port forwarding**: bind address defaults, non-loopback exposure,
  listener/connection lifecycle, dynamic SOCKS5 handling if shipped.
- **Repository and agent guardrails**: ways contribution tooling, CI or skills
  could leak secrets or bypass the gates.

## Out of scope

- A compromised host, OS, administrator account or keylogger; malware or another
  process running as the same Windows user while the vault is unlocked.
- Memory forensics, crash dumps, swap/hibernation, and the limits of best-effort
  zeroization.
- Plaintext metadata in `vault.db` (hostnames, usernames, labels, notes,
  snippets, known hosts, settings). This is documented, not a bug — see
  [docs/security.md](docs/security.md).
- Master-password loss: there is no recovery, backdoor or escrow by design.
- First-connection (TOFU) attacks: RustyTerm shows the fingerprint and requires
  explicit confirmation but cannot prove the server is the one you intended.
- Social engineering, physical attacks, coercion and denial of service from
  local processes.
- Vulnerabilities in third-party dependencies, the Rune UI toolkit or remote SSH
  servers that the project does not control. Report those upstream; we pick up
  fixed versions. If how RustyTerm uses a dependency turns it into a RustyTerm
  vulnerability, that is in scope.
- Behavior listed as accepted residual risk in
  [docs/security.md](docs/security.md) §3.2.

## Safe harbor

We will not pursue legal action or support legal action against researchers
who:

- act in good faith and avoid privacy violations, data destruction and
  disruption of services;
- test only against their own accounts, systems and data, or with permission
  from the owner;
- stop testing and report promptly after finding a vulnerability;
- give us a reasonable opportunity to fix the issue before public disclosure.

## What to expect

RustyTerm is a volunteer, single-maintainer project. Response is best effort,
with no guaranteed SLA:

- we aim to acknowledge a report within a few days;
- we will confirm the report, ask for anything we need, and share a fix plan
  and disclosure timeline with you;
- credit is given in the advisory and CHANGELOG unless you prefer otherwise.

Please do not disclose publicly until a fix is released or we agree on a
disclosure date.
