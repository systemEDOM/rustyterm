#Requires -Version 5.1
<#
.SYNOPSIS
Prepares GitHub repository settings for secure RustyTerm releases.

.DESCRIPTION
Configures, in this order:
  * immutable releases (GitHub API 2026-03-10),
  * private vulnerability reporting (SECURITY.md points here),
  * Dependabot alerts + automated security fixes,
  * secret scanning and push protection,
  * least-privilege Actions permissions (read-only default workflow token,
    selected actions allowlist for the SHA-pinned actions used by this repo),
  * the protected `release` environment with a required reviewer restricted
    to `v*` tags,
  * the `UPDATE_SIGNING_KEY` environment secret (only when -SigningKeyPath is
    supplied; the seed is read from the offline key file, never printed),
  * branch/tag rulesets: `protect-main` (PR + CI checks, no force-push/delete;
    repository administrators may bypass for the initial push/emergencies) and
    `protect-release-tags` (no update/force-push/delete of refs/tags/v*, no
    bypass actors),
  * CodeQL/CODEOWNERS/actions notes (the workflows/CODEOWNERS files live in
    the repository; CodeQL default setup is intentionally NOT enabled because
    code scanning uses .github/workflows/codeql.yml).

By default this script is a DRY RUN: it reads repository state and prints the
planned changes without mutating anything. Pass -Apply to execute them.

The script requires an existing repository and a `gh` login with admin access
(`gh auth login`). Creating the repository or pushing the first commit/tag is
still a human decision and is NOT done here.

The repository should be PUBLIC: artifact attestations, secret scanning and
push protection are free for public repositories. For private repositories
some of these steps may be unavailable and the script will fail clearly.

.PARAMETER Repo
owner/repo (default: systemEDOM/rustyterm).

.PARAMETER ReviewerLogin
GitHub login of the required reviewer for the `release` environment
(default: systemEDOM, the maintainer account).

.PARAMETER SigningKeyPath
Path to the offline key JSON containing `private_seed_base64url` (43-char
unpadded base64url Ed25519 seed) and optionally `public_x_hex`. The value is
passed to `gh secret set UPDATE_SIGNING_KEY --env release` via stdin and is
never written to the console or to disk by this script.

.PARAMETER Apply
Apply the changes. Without this switch the script only prints what it would do.

.EXAMPLE
pwsh -NoProfile -File scripts/setup-github-repo.ps1
pwsh -NoProfile -File scripts/setup-github-repo.ps1 -Apply -SigningKeyPath C:\path\release-signing-key.json
#>
[CmdletBinding()]
param(
    [string]$Repo = 'systemEDOM/rustyterm',
    [string]$ReviewerLogin = 'systemEDOM',
    [string]$SigningKeyPath,
    [switch]$Apply
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Write-Step {
    param([string]$Message)
    Write-Host ""
    Write-Host "== $Message" -ForegroundColor Cyan
}

function Write-Plan {
    param([string]$Message)
    Write-Host "   [dry-run] $Message"
}

function Invoke-Gh {
    param(
        [Parameter(Mandatory = $true)][string[]]$GhArgs,
        [string]$InputText,
        [switch]$Capture
    )
    if ($null -ne $InputText) {
        $output = $InputText | & gh @GhArgs 2>&1
    }
    else {
        $output = & gh @GhArgs 2>&1
    }
    $code = $LASTEXITCODE
    if ($code -ne 0) {
        $detail = ($output | Out-String).Trim()
        throw "gh $($GhArgs -join ' ') failed (exit $code): $detail"
    }
    if ($Capture) {
        return (($output | Out-String).Trim())
    }
    return $output
}

function Invoke-GhApi {
    param(
        [Parameter(Mandatory = $true)][ValidateSet('GET', 'POST', 'PUT', 'PATCH', 'DELETE')][string]$Method,
        [Parameter(Mandatory = $true)][string]$Endpoint,
        [string]$Body,
        [string[]]$ExtraHeaders = @(),
        [string]$Description = '',
        [switch]$Capture
    )
    $ghArgs = @('api', '--method', $Method, $Endpoint, '--header', 'Accept: application/vnd.github+json')
    foreach ($header in $ExtraHeaders) {
        $ghArgs += @('--header', $header)
    }
    if ($PSBoundParameters.ContainsKey('Body') -and $null -ne $Body) {
        $ghArgs += @('--input', '-')
    }
    if (-not $Apply -and $Method -ne 'GET') {
        $label = if ($Description) { $Description } else { "$Method $Endpoint" }
        Write-Plan $label
        if (-not [string]::IsNullOrEmpty($Body)) {
            Write-Host "             body: $Body" -ForegroundColor DarkGray
        }
        return $null
    }
    $captureOutput = $Capture.IsPresent -and $Apply
    if ($null -ne $Body) {
        return (Invoke-Gh -GhArgs $ghArgs -InputText $Body -Capture:$captureOutput)
    }
    return (Invoke-Gh -GhArgs $ghArgs -Capture:$captureOutput)
}

function ConvertTo-JsonBody {
    param([Parameter(Mandatory = $true)]$Value)
    return ($Value | ConvertTo-Json -Depth 12 -Compress)
}

function Get-RulesetList {
    if (-not $Apply) {
        # Read-only call is safe during a dry run; failure means rulesets cannot be listed yet.
        try {
            return (Invoke-Gh -GhArgs @('api', '--header', 'Accept: application/vnd.github+json', "repos/$Repo/rulesets?includes_parents=false") -Capture | ConvertFrom-Json)
        }
        catch {
            return @()
        }
    }
    return (Invoke-Gh -GhArgs @('api', '--header', 'Accept: application/vnd.github+json', "repos/$Repo/rulesets?includes_parents=false") -Capture | ConvertFrom-Json)
}

function Set-Ruleset {
    param(
        [Parameter(Mandatory = $true)]$Payload,
        [Parameter(Mandatory = $true)][string]$Description
    )
    $name = [string]$Payload.name
    $existing = $null
    try {
        $list = Get-RulesetList
        if ($null -ne $list) {
            $existing = @($list | Where-Object { $_.name -eq $name }) | Select-Object -First 1
        }
    }
    catch {
        $existing = $null
    }
    $body = ConvertTo-JsonBody $Payload
    if ($null -ne $existing -and $null -ne $existing.id) {
        [void](Invoke-GhApi -Method 'PUT' -Endpoint "repos/$Repo/rulesets/$($existing.id)" -Body $body -Description "$Description (update ruleset '$name', id $($existing.id))")
    }
    else {
        [void](Invoke-GhApi -Method 'POST' -Endpoint "repos/$Repo/rulesets" -Body $body -Description "$Description (create ruleset '$name')")
    }
}

function Resolve-SigningSeed {
    param([Parameter(Mandatory = $true)][string]$Path)
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        throw "Signing key file not found: $Path"
    }
    $raw = Get-Content -LiteralPath $Path -Raw
    $key = $raw | ConvertFrom-Json
    $seedProp = $key.PSObject.Properties['private_seed_base64url']
    if ($null -eq $seedProp -or $null -eq $seedProp.Value) {
        throw "Signing key file does not contain private_seed_base64url"
    }
    $seed = [string]$seedProp.Value
    if ($seed -notmatch '^[A-Za-z0-9_-]{43}$') {
        throw "private_seed_base64url must be 43 unpadded base64url characters (32-byte Ed25519 seed)"
    }

    # Cross-check the key file's public key against the key embedded in the updater.
    $verifyPath = Join-Path (Split-Path -Parent $PSScriptRoot) 'crates\rustyterm-updater\src\verify.rs'
    if (Test-Path -LiteralPath $verifyPath -PathType Leaf) {
        $verifySource = Get-Content -LiteralPath $verifyPath -Raw
        $match = [regex]::Match($verifySource, 'RELEASE_SIGNING_PUBKEY_HEX\s*:\s*&str\s*=\s*"([0-9a-f]{64})"')
        if ($match.Success) {
            $embedded = $match.Groups[1].Value
            $publicProp = $key.PSObject.Properties['public_x_hex']
            if ($null -ne $publicProp -and $null -ne $publicProp.Value) {
                $publicHex = ([string]$publicProp.Value).Trim().ToLowerInvariant()
                if ($publicHex -ne $embedded) {
                    throw "Signing key file public_x_hex does not match RELEASE_SIGNING_PUBKEY_HEX in verify.rs; refusing to use it"
                }
            }
        }
    }

    return $seed
}

# ---------------------------------------------------------------------------
# Preflight (read-only)
# ---------------------------------------------------------------------------
Write-Step "Preflight"
if (-not (Get-Command gh -ErrorAction SilentlyContinue)) {
    throw "GitHub CLI (gh) not found on PATH. Install it and run 'gh auth login'."
}
[void](Invoke-Gh -GhArgs @('auth', 'status') -Capture)

$repoInfoJson = Invoke-Gh -GhArgs @('api', '--header', 'Accept: application/vnd.github+json', "repos/$Repo") -Capture
$repoInfo = $repoInfoJson | ConvertFrom-Json
$visibility = [string]$repoInfo.visibility
$isPrivate = $false
if ($null -ne $repoInfo.PSObject.Properties['private']) {
    $isPrivate = [bool]$repoInfo.private
}
if ($isPrivate -or $visibility -ne 'public') {
    Write-Warning "Repository $Repo is not public (visibility=$visibility). Free secret scanning, push protection and artifact attestations need a public repository; some steps may fail until it is public."
}
if ($null -ne $repoInfo.PSObject.Properties['permissions'] -and $null -ne $repoInfo.permissions.PSObject.Properties['admin'] -and -not [bool]$repoInfo.permissions.admin) {
    throw "The authenticated gh user does not have admin permission on $Repo."
}
Write-Host "   repository: $Repo (visibility=$visibility, default branch=$([string]$repoInfo.default_branch))"
if ($Apply) {
    Write-Host "   mode: APPLY (mutating GitHub settings)" -ForegroundColor Yellow
}
else {
    Write-Host "   mode: DRY RUN (use -Apply to execute changes)" -ForegroundColor Yellow
}

# Validate the signing key before mutating anything, but never echo the seed.
$signingSeed = $null
if ($SigningKeyPath) {
    $signingSeed = Resolve-SigningSeed -Path $SigningKeyPath
    Write-Host "   signing key: loaded from $SigningKeyPath and checked against embedded public key (value not displayed)" -ForegroundColor DarkGray
}
else {
    Write-Host "   signing key: not supplied; the UPDATE_SIGNING_KEY secret step will be skipped (use -SigningKeyPath)" -ForegroundColor Yellow
}

$reviewerId = Invoke-Gh -GhArgs @('api', '--header', 'Accept: application/vnd.github+json', "users/$ReviewerLogin", '--jq', '.id') -Capture
if ($reviewerId -notmatch '^[0-9]+$') {
    throw "Could not resolve GitHub user id for reviewer '$ReviewerLogin'"
}
Write-Host "   release environment reviewer: $ReviewerLogin (id $reviewerId)"

# ---------------------------------------------------------------------------
# 1. Immutable releases
# ---------------------------------------------------------------------------
Write-Step "Immutable releases"
[void](Invoke-GhApi -Method 'PUT' -Endpoint "repos/$Repo/immutable-releases" -ExtraHeaders @('X-GitHub-Api-Version: 2026-03-10') -Description 'enable immutable releases (locks published tags and assets)')

# ---------------------------------------------------------------------------
# 2. Vulnerability reporting + Dependabot + secret scanning
# ---------------------------------------------------------------------------
Write-Step "Security features"
[void](Invoke-GhApi -Method 'PUT' -Endpoint "repos/$Repo/private-vulnerability-reporting" -Description 'enable private vulnerability reporting (GitHub Security Advisories)')
[void](Invoke-GhApi -Method 'PUT' -Endpoint "repos/$Repo/vulnerability-alerts" -Description 'enable Dependabot vulnerability alerts')
[void](Invoke-GhApi -Method 'PUT' -Endpoint "repos/$Repo/automated-security-fixes" -Description 'enable Dependabot automated security updates')

$securityBody = ConvertTo-JsonBody @{
    security_and_analysis = @{
        secret_scanning                 = @{ status = 'enabled' }
        secret_scanning_push_protection = @{ status = 'enabled' }
    }
}
[void](Invoke-GhApi -Method 'PATCH' -Endpoint "repos/$Repo" -Body $securityBody -Description 'enable secret scanning and push protection')

# ---------------------------------------------------------------------------
# 3. Actions permissions (least privilege)
# ---------------------------------------------------------------------------
Write-Step "GitHub Actions permissions"
[void](Invoke-GhApi -Method 'PUT' -Endpoint "repos/$Repo/actions/permissions" -Body (ConvertTo-JsonBody @{ enabled = $true; allowed_actions = 'selected'; sha_pinning_required = $true }) -Description 'set selected-actions policy with full-SHA pinning required (disable unlisted actions)')

$selectedActions = ConvertTo-JsonBody @{
    github_owned_allowed = $true
    verified_allowed     = $false
    patterns_allowed     = @(
        'dtolnay/rust-toolchain@*',
        'Swatinem/rust-cache@*',
        'taiki-e/install-action@*',
        'github/codeql-action@*'
    )
}
[void](Invoke-GhApi -Method 'PUT' -Endpoint "repos/$Repo/actions/permissions/selected-actions" -Body $selectedActions -Description 'allowlist the third-party actions this repository uses')

$workflowPermissions = ConvertTo-JsonBody @{
    default_workflow_permissions     = 'read'
    can_approve_pull_request_reviews = $false
}
[void](Invoke-GhApi -Method 'PUT' -Endpoint "repos/$Repo/actions/permissions/workflow" -Body $workflowPermissions -Description 'default GITHUB_TOKEN to read-only and stop Actions approving PRs')

# ---------------------------------------------------------------------------
# 4. Protected release environment + deployment tag policy
# ---------------------------------------------------------------------------
Write-Step "Protected 'release' environment"
$environmentBody = ConvertTo-JsonBody @{
    prevent_self_review    = $false
    reviewers              = @(@{ type = 'User'; id = [int64]$reviewerId })
    deployment_branch_policy = @{
        protected_branches     = $false
        custom_branch_policies = $true
    }
}
[void](Invoke-GhApi -Method 'PUT' -Endpoint "repos/$Repo/environments/release" -Body $environmentBody -Description "create/update 'release' environment with required reviewer $ReviewerLogin and custom deployment policies")

$hasTagPolicy = $false
if ($Apply) {
    $policiesRaw = Invoke-Gh -GhArgs @('api', '--header', 'Accept: application/vnd.github+json', "repos/$Repo/environments/release/deployment-branch-policies") -Capture
    $policies = $policiesRaw | ConvertFrom-Json
    if ($null -ne $policies -and $null -ne $policies.branch_policies) {
        foreach ($policy in @($policies.branch_policies)) {
            if ([string]$policy.name -eq 'v*' -and [string]$policy.type -eq 'tag') {
                $hasTagPolicy = $true
            }
        }
    }
}
if ($hasTagPolicy) {
    Write-Host "   deployment policy: tag v* already present"
}
else {
    $tagPolicyBody = ConvertTo-JsonBody @{ name = 'v*'; type = 'tag' }
    [void](Invoke-GhApi -Method 'POST' -Endpoint "repos/$Repo/environments/release/deployment-branch-policies" -Body $tagPolicyBody -Description "restrict 'release' deployments to tags matching v*")
}

# ---------------------------------------------------------------------------
# 5. UPDATE_SIGNING_KEY environment secret (never printed)
# ---------------------------------------------------------------------------
Write-Step "Signing secret on the 'release' environment"
if ($null -ne $signingSeed) {
    if ($Apply) {
        # `gh secret set` reads the value from stdin; the trailing newline is
        # trimmed by gh (and by scripts/sign-release.mjs before validation).
        $secretArgs = @('secret', 'set', 'UPDATE_SIGNING_KEY', '--env', 'release', '--repo', $Repo)
        $secretOutput = $signingSeed | & gh @secretArgs 2>&1
        $secretExit = $LASTEXITCODE
        $signingSeed = $null
        if ($secretExit -ne 0) {
            $detail = ($secretOutput | Out-String).Trim()
            throw "gh secret set UPDATE_SIGNING_KEY failed (exit $secretExit): $detail"
        }
        Write-Host "   UPDATE_SIGNING_KEY set on environment 'release' (value not displayed)" -ForegroundColor Green
    }
    else {
        Write-Plan "set UPDATE_SIGNING_KEY on environment 'release' from $SigningKeyPath (value not displayed)"
        $signingSeed = $null
    }
}
else {
    Write-Warning "UPDATE_SIGNING_KEY was not set. Add it in Settings -> Environments -> release -> Environment secrets (or rerun with -SigningKeyPath <offline-key.json>) before tagging a release."
}

# ---------------------------------------------------------------------------
# 6. Rulesets: main branch + release tags
# ---------------------------------------------------------------------------
Write-Step "Rulesets"
$mainRuleset = @{
    name          = 'protect-main'
    target        = 'branch'
    enforcement   = 'active'
    conditions    = @{ ref_name = @{ include = @('refs/heads/main'); exclude = @() } }
    rules         = @(
        @{ type = 'deletion' }
        @{ type = 'non_fast_forward' }
        @{
            type       = 'pull_request'
            parameters = @{
                required_approving_review_count   = 0
                dismiss_stale_reviews_on_push     = $true
                require_code_owner_review         = $false
                require_last_push_approval        = $false
                required_review_thread_resolution = $true
            }
        }
        @{
            type       = 'required_status_checks'
            parameters = @{
                strict_required_status_checks_policy = $true
                required_status_checks             = @(
                    @{ context = 'lint (fmt, clippy, deny)' }
                    @{ context = 'test (windows-latest)' }
                    @{ context = 'test (ubuntu-latest)' }
                )
            }
        }
    )
    # Repository administrators (role id 5) may bypass the main-branch ruleset
    # for the initial push and emergencies; this also lets a solo maintainer
    # merge PRs that would otherwise require a second reviewer. The release-tag
    # ruleset below deliberately has NO bypass actors.
    bypass_actors = @(
        @{ actor_id = 5; actor_type = 'RepositoryRole'; bypass_mode = 'always' }
    )
}
Set-Ruleset -Payload $mainRuleset -Description 'protect main: PR + CI checks, block force-push/deletion (admin bypass)'

$tagRuleset = @{
    name          = 'protect-release-tags'
    target        = 'tag'
    enforcement   = 'active'
    conditions    = @{ ref_name = @{ include = @('refs/tags/v*'); exclude = @() } }
    rules         = @(
        @{ type = 'deletion' }
        @{ type = 'non_fast_forward' }
        @{ type = 'update' }
    )
    bypass_actors = @()
}
Set-Ruleset -Payload $tagRuleset -Description 'protect release tags: block update/force-push/deletion'

# ---------------------------------------------------------------------------
# Summary
# ---------------------------------------------------------------------------
Write-Step "Next steps"
$summary = @'
- Repository code scanning uses .github/workflows/codeql.yml (Rust, build-mode none).
  Do not enable CodeQL "default setup" alongside it (they conflict).
- CODEOWNERS lives in .github/CODEOWNERS. Required approving reviews are 0 in
  `protect-main` and repository administrators may bypass it (needed for the
  initial push and a solo maintainer's own PRs after CI); enable "Require review
  from Code Owners" (and a required reviewer count) when more maintainers join.
  Never bypass CI, and keep the `release` reviewer required. The release-tag
  ruleset has no bypass actors by design.
- Keep the offline signing key outside the repository and backed up; rotate by
  publishing a bridge release signed with the old key (docs/DEVELOPMENT.md).
- Tag only reviewed commits on main; never move or delete a published release tag.
- After a release is published and immutable, users can verify downloads with:
    gh attestation verify <asset> --repo {REPO}
    (plus SHA256SUMS.txt + SHA256SUMS.txt.sig with the embedded Ed25519 key)
- This script does not create the GitHub repository, push commits, create tags,
  or publish releases; those remain human checkpoints.
'@
Write-Host ($summary.Replace('{REPO}', $Repo))
if (-not $Apply) {
    Write-Host ""
    Write-Host "DRY RUN complete. Re-run with -Apply (and optionally -SigningKeyPath) to apply." -ForegroundColor Yellow
}
