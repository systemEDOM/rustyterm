## Summary

<!-- What does this PR change and why? Link the PLAN.md task (e.g. `M1-02`) and any issue (`Closes #123`). -->

## What changed

<!-- Bullet list of the concrete changes. Keep it scoped to one logical change. -->

-

## How verified

<!-- Commands you ran and their real results. Paste the relevant output, not just "tests pass". Note anything skipped and why. -->

```text
just fmt-check   ->
just clippy      ->
just test        ->
just deny        ->
```

## UI evidence

<!-- UI changes only: headless evidence from `cargo run -p rustyterm -- --snap target/ui/<name>.png` and `--tree` output for structure/accessibility changes. Screenshots belong in docs/assets/ or docs/design/. Write N/A if not a UI change. -->

N/A

## Security and secrets impact

<!-- Address: plaintext secrets at rest or in logs, crypto/AAD/nonces/KDF, host-key verification, import/export format, SFTP paths, forwarding binds, new dependencies or skills. Write "None" only after checking. -->

- [ ] No real credentials, private keys, vaults, exports, generated DBs or logs from real hosts are included; tests use synthetic keys in temp directories.
- [ ] Security-sensitive change (vault crypto, secret storage/logging, host-key verification, import/export, SFTP paths, forwarding): reviewed against `.opencode/skills/rustyterm-vault-review/SKILL.md` and approved by a second reviewer.

## Docs updated

- [ ] `PLAN.md` status and evidence
- [ ] `CHANGELOG.md` (user-visible changes)
- [ ] Canonical docs in `docs/` (behavior, schema, format or commands changed) and/or a new ADR (existing ADRs are immutable)
- [ ] Not needed (explain briefly)

## Checklist

- [ ] One logical change; no drive-by refactors; stayed inside the agreed scope.
- [ ] Tests added or updated for the change; no tests or CI checks were weakened.
- [ ] Workspace gates run locally (`just ci`, or the subset that applies) and CI is expected to pass.
- [ ] Branch named `feat/…`, `fix/…`, `docs/…`, `chore/…` or `test/…`; commits use an imperative summary.
- [ ] AI-assisted work disclosed below (tool, parts touched, human reviewer).
- [ ] Pinned Rune rev was not changed in this PR (bumps are a dedicated PR; see `.opencode/skills/rustyterm-rune/SKILL.md`).

<!-- AI disclosure: e.g. "AI-assisted: analysis and initial implementation with <tool>; reviewed and verified by @handle." Write "Human only" if not applicable. -->

## Para ti (Rust)

<!-- 3–6 líneas en español: qué cambió en este PR y un concepto de Rust que vale la pena aprender. Sin jerga innecesaria. -->

- Qué cambió:
- Concepto de Rust:
