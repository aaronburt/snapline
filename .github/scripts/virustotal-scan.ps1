$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

if (-not $env:VT_API_KEY) {
    Write-Host '::warning::VT_API_KEY is not set, skipping the VirusTotal scan.'
    exit 0
}

$api = 'https://www.virustotal.com/api/v3'
$headers = @{ 'x-apikey' = $env:VT_API_KEY }
$maxDirectUpload = 32MB
$pollSeconds = 20
$timeoutMinutes = 20

$files = @(Get-ChildItem -Path $env:RUNNER_TEMP -File -Filter "Snapline_$($env:RELEASE_VERSION)_x64*" | Sort-Object Name)
if ($files.Count -eq 0) {
    throw "No release assets found for $env:RELEASE_VERSION."
}

function Send-ToVirusTotal([System.IO.FileInfo]$file) {
    $url = "$api/files"
    if ($file.Length -gt $maxDirectUpload) {
        $url = (Invoke-RestMethod -Uri "$api/files/upload_url" -Headers $headers).data
    }
    $raw = curl.exe --silent --show-error --fail-with-body --request POST --header "x-apikey: $env:VT_API_KEY" --form "file=@$($file.FullName)" $url
    return ($raw | ConvertFrom-Json).data.id
}

function Wait-ForAnalysis([string]$analysisId) {
    $deadline = (Get-Date).AddMinutes($timeoutMinutes)
    while ($true) {
        $analysis = Invoke-RestMethod -Uri "$api/analyses/$analysisId" -Headers $headers
        if ($analysis.data.attributes.status -eq 'completed') {
            return $analysis.data.attributes.stats
        }
        if ((Get-Date) -gt $deadline) {
            return $null
        }
        Start-Sleep -Seconds $pollSeconds
    }
}

$rows = foreach ($file in $files) {
    $sha256 = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    $link = "https://www.virustotal.com/gui/file/$sha256"
    $result = 'scan pending'
    try {
        $analysisId = Send-ToVirusTotal $file
        $stats = Wait-ForAnalysis $analysisId
        if ($stats) {
            $flagged = [int]$stats.malicious + [int]$stats.suspicious
            $engines = $flagged + [int]$stats.harmless + [int]$stats.undetected
            $result = "$flagged / $engines flagged"
        }
    }
    catch {
        Write-Host "::warning::VirusTotal scan of $($file.Name) failed: $($_.Exception.Message)"
        $result = 'scan failed'
    }
    Write-Host "$($file.Name): $result $link"
    "| [$($file.Name)]($link) | $result |"
}

$section = @('## VirusTotal', '', '| File | Result |', '| --- | --- |') + $rows
$body = (gh release view $env:RELEASE_TAG --json body --jq '.body') -join "`n"
$body = [regex]::Replace($body, '(?s)\s*## VirusTotal.*$', '')
$notes = Join-Path $env:RUNNER_TEMP 'release-notes.md'
Set-Content -LiteralPath $notes -Value ($body.TrimEnd() + "`n`n" + ($section -join "`n") + "`n") -Encoding utf8
gh release edit $env:RELEASE_TAG --notes-file $notes
