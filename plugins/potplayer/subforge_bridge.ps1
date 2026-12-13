<#
.SYNOPSIS
    SubForge Watch-and-Translate bridge helper for PotPlayer on Windows.
.DESCRIPTION
    Connects to the local SubForge HTTP API (default http://127.0.0.1:47823),
    triggers priority LiveWatch transcription/translation for the specified media file,
    periodically sends playhead updates, and prints live subtitle readiness updates
    while PotPlayer auto-reloads the sidecar subtitle file.
.EXAMPLE
    .\subforge_bridge.ps1 -MediaPath "D:\Videos\lecture.mp4" -TargetLang "zh" -LaunchPotPlayer
#>

[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$MediaPath,

    [string]$TargetLang = "zh",

    [string]$ServerUrl = "http://127.0.0.1:47823",

    [int]$StartSeconds = 0,

    [int]$PollSeconds = 2,

    [switch]$LaunchPotPlayer,

    [string]$PotPlayerPath = ""
)

$ErrorActionPreference = "Stop"

function Resolve-PotPlayer {
    param([string]$ExplicitPath)
    if ($ExplicitPath -and (Test-Path $ExplicitPath)) {
        return $ExplicitPath
    }
    $candidates = @(
        "$env:ProgramFiles\DAUM\PotPlayer\PotPlayerMini64.exe",
        "$env:ProgramFiles\DAUM\PotPlayer\PotPlayer64.exe",
        "${env:ProgramFiles(x86)}\DAUM\PotPlayer\PotPlayerMini.exe"
    )
    foreach ($c in $candidates) {
        if (Test-Path $c) {
            return $c
        }
    }
    return $null
}

$resolvedMedia = (Resolve-Path $MediaPath).Path
Write-Host "[SubForge] Connecting to $ServerUrl ..." -ForegroundColor Cyan

try {
    $health = Invoke-RestMethod -Uri "$ServerUrl/api/health" -Method Get -TimeoutSec 3
    Write-Host "[SubForge] Engine online (version $($health.version))" -ForegroundColor Green
}
catch {
    Write-Error "SubForge engine is not reachable at $ServerUrl. Start SubForge desktop app or run 'subforge serve'."
    exit 1
}

$potProcess = $null
if ($LaunchPotPlayer) {
    $exe = Resolve-PotPlayer -ExplicitPath $PotPlayerPath
    if (-not $exe) {
        Write-Warning "PotPlayer executable not found automatically; pass -PotPlayerPath to launch it."
    }
    else {
        Write-Host "[SubForge] Launching PotPlayer: $exe" -ForegroundColor Cyan
        $potProcess = Start-Process -FilePath $exe -ArgumentList "`"$resolvedMedia`"" -PassThru
    }
}

$mediaId = $null
$lastReady = -1
$elapsedMs = [int64]($StartSeconds * 1000)
$stopwatch = [System.Diagnostics.Stopwatch]::StartNew()

Write-Host "[SubForge] Watch-and-translate active for: $resolvedMedia (Ctrl+C to stop)" -ForegroundColor Cyan

try {
    $first = $true
    while ($true) {
        if ($potProcess -and $potProcess.HasExited) {
            Write-Host "[SubForge] PotPlayer exited. Stopping bridge." -ForegroundColor Yellow
            break
        }

        $positionMs = $elapsedMs + $stopwatch.ElapsedMilliseconds
        $payload = @{
            media_id    = $mediaId
            media_path  = $resolvedMedia
            position_ms = $positionMs
            target_lang = $TargetLang
            auto_start  = $first
        } | ConvertTo-Json -Compress

        try {
            $resp = Invoke-RestMethod `
                -Uri "$ServerUrl/api/watch/playhead" `
                -Method Post `
                -ContentType "application/json" `
                -Body $payload `
                -TimeoutSec 5

            $first = $false
            if ($resp.media_id) {
                $mediaId = $resp.media_id
            }

            if ($resp.ready_segments -ne $lastReady) {
                $lastReady = $resp.ready_segments
                $subInfo = if ($resp.subtitle_path) { $resp.subtitle_path } else { "(preparing...)" }
                Write-Host ("[SubForge] Status={0} | Ready={1} lines | File={2}" -f $resp.status, $resp.ready_segments, $subInfo) -ForegroundColor Green
            }

            if ($resp.status -eq "completed") {
                Write-Host "[SubForge] Full subtitle ready at $($resp.subtitle_path)" -ForegroundColor Green
                break
            }
        }
        catch {
            Write-Warning "[SubForge] Sync warning: $($_.Exception.Message)"
        }

        Start-Sleep -Seconds $PollSeconds
    }
}
finally {
    $stopwatch.Stop()
}
