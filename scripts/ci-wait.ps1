# Wait for the GitHub Actions run of a commit and print the result.
# Usage: powershell -File scripts/ci-wait.ps1 [commit]   (default: HEAD)
param([string]$Commit = 'HEAD', [int]$TimeoutMin = 30)

$ErrorActionPreference = 'Stop'
$repo = 'sayalighate/easy-calll'
$sha = (git rev-parse $Commit).Trim()
$api = "https://api.github.com/repos/$repo"
$deadline = (Get-Date).AddMinutes($TimeoutMin)

do {
    $runs = (Invoke-RestMethod "$api/actions/runs?head_sha=$sha&per_page=10").workflow_runs
    $pending = @($runs | Where-Object { $_.status -ne 'completed' })
    if ($runs -and -not $pending) { break }
    Start-Sleep 20
} while ((Get-Date) -lt $deadline)

if (-not $runs) { Write-Output "No CI run for $sha"; exit 2 }
$failed = $false
foreach ($run in $runs) {
    $jobs = (Invoke-RestMethod "$api/actions/runs/$($run.id)/jobs").jobs
    foreach ($job in $jobs) {
        $state = if ($job.conclusion) { $job.conclusion } else { $job.status }
        Write-Output ("{0,-28} {1}" -f $job.name, $state)
        if ($job.conclusion -notin @('success', 'skipped')) {
            $failed = $true
            $failedSteps = $job.steps | Where-Object { $_.conclusion -eq 'failure' } | ForEach-Object name
            if ($failedSteps) { Write-Output "  failed step: $($failedSteps -join ', ')" }
            $checkId = ($job.check_run_url -split '/')[-1]
            $notes = Invoke-RestMethod "$api/check-runs/$checkId/annotations"
            foreach ($n in $notes) {
                Write-Output "  $($n.path):$($n.start_line) $($n.annotation_level): $($n.message)"
            }
        }
    }
    Write-Output "run: $($run.html_url)"
}
if ($failed) { exit 1 } else { Write-Output 'CI_OK'; exit 0 }
