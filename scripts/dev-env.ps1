# Dot-source this file in a PowerShell shell before running cargo/just commands:
#   . .\scripts\dev-env.ps1
# It refreshes PATH from the user/machine environment so tools installed with Scoop
# (rustup GNU, MinGW binutils, NASM, just) are visible to shells started before install.
$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
$machinePath = [Environment]::GetEnvironmentVariable('Path', 'Machine')
$env:Path = "$userPath;$machinePath"
if (-not $env:CARGO_TERM_PROGRESS_WHEN) { $env:CARGO_TERM_PROGRESS_WHEN = 'never' }
