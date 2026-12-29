# Sync the working tree to the build server and run checks there.
# Usage: powershell -File scripts/remote-test.ps1 [cargo args...]   (default: test)
# Env: EASYCALL_HOST (default vinay@129.203.159.77), EASYCALL_KEY (default ~/.ssh/easycall_ed25519)
param([Parameter(ValueFromRemainingArguments = $true)][string[]]$CargoArgs)

$ErrorActionPreference = 'Stop'
$hostName = if ($env:EASYCALL_HOST) { $env:EASYCALL_HOST } else { 'vinay@129.203.159.77' }
$key = if ($env:EASYCALL_KEY) { $env:EASYCALL_KEY } else { "$env:USERPROFILE\.ssh\easycall_ed25519" }
$remoteDir = 'easy-call-build'
if (-not $CargoArgs) { $CargoArgs = @('test') }

$root = Split-Path -Parent $PSScriptRoot
$archive = Join-Path $env:TEMP 'easy-call-src.tar'
$ssh = @('-i', $key, '-o', 'BatchMode=yes')

# Tracked + untracked (not ignored) files only, so target/ never travels.
Push-Location $root
try {
    $files = git ls-files --cached --others --exclude-standard | Where-Object { Test-Path $_ }
    $list = Join-Path $env:TEMP 'easy-call-files.txt'
    [IO.File]::WriteAllLines($list, [string[]]$files)
    tar -cf $archive -T $list
} finally { Pop-Location }

scp @ssh -q $archive "${hostName}:/tmp/easy-call-src.tar"
if ($LASTEXITCODE) { throw 'scp failed' }

# Low priority and one compile job so other services on the host are not starved.
$cmd = "set -e; mkdir -p ~/$remoteDir; cd ~/$remoteDir; " +
       "find . -mindepth 1 -maxdepth 1 ! -name target -exec rm -rf {} +; " +
       "tar -mxf /tmp/easy-call-src.tar; " +
       "CARGO_BUILD_JOBS=1 nice -n 19 ~/.cargo/bin/cargo $($CargoArgs -join ' ') 2>&1"
# Remote output is merged into stdout; don't let PowerShell treat stderr as fatal.
$ErrorActionPreference = 'Continue'
ssh @ssh $hostName $cmd
$code = $LASTEXITCODE
Write-Output "REMOTE_EXIT=$code"
exit $code
