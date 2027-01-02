# Installs a Commonshell setup .exe (for this user, silently) and checks the installed app:
#  1. It is the version tauri.conf.json names.
#  2. It starts and stays up in an empty data folder, and counts nothing: no install ID,
#     no outbox. Usage counts are off until the person turns them on.
#  3. With -TaggedEvent: turned on, it sends its app_opened to Analite (site
#     commonshell-desktop) and the outbox empties. This is a real event: its install ID
#     starts with a0d17e57, the prefix of our own test sends, so it can be left out of counts.
# Used by .github/workflows/windows-installer.yml.
param([Parameter(Mandatory)][string]$Setup, [switch]$TaggedEvent)
$ErrorActionPreference = 'Stop'

$version = (Get-Content "$PSScriptRoot/../../apps/desktop/src-tauri/tauri.conf.json" -Raw | ConvertFrom-Json).version
$install = Start-Process $Setup -ArgumentList '/S' -Wait -PassThru
if ($install.ExitCode -ne 0) { throw "the installer exited with $($install.ExitCode)" }
$exe = "$env:LOCALAPPDATA\Commonshell\Commonshell.exe"
if (-not (Test-Path $exe)) { throw "not installed: $exe" }
$got = (Get-Item $exe).VersionInfo.ProductVersion
if ($got -ne $version) { throw "installed version '$got', expected '$version'" }
Write-Host "1. installed $got"

$data = Join-Path ([IO.Path]::GetTempPath()) "cs-smoke-$([guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory $data | Out-Null
$env:COMMONSHELL_HOME = $data

# Runs the app until $Done is true or $Seconds pass. Throws if the app stops by itself.
function Run-App([int]$Seconds, [scriptblock]$Done = { $false }) {
  $app = Start-Process $exe -PassThru
  try {
    for ($i = 0; $i -lt $Seconds; $i++) {
      Start-Sleep 1
      if ($app.HasExited) { throw "the app stopped after $i s (exit code $($app.ExitCode))" }
      if (& $Done) { return $true }
    }
    return $false
  } finally {
    # The whole tree: WebView2 runs as child processes.
    if (-not $app.HasExited) { taskkill /PID $app.Id /T /F | Out-Null }
  }
}

Run-App 30 | Out-Null
if (-not (Get-ChildItem $data)) { throw "the app wrote nothing to its data folder: did it start?" }
foreach ($file in 'telemetry/install-id', 'telemetry/outbox.jsonl') {
  if (Test-Path "$data/$file") { throw "counted before anyone turned it on: $file" }
}
Write-Host '2. ran for 30 s and counted nothing'

if ($TaggedEvent) {
  New-Item -ItemType Directory "$data/telemetry" -Force | Out-Null
  $id = 'a0d17e57' + [guid]::NewGuid().ToString('N').Substring(8)
  [IO.File]::WriteAllText("$data/telemetry/install-id", $id)
  [IO.File]::WriteAllText("$data/telemetry.json", '{"opted_in":true}')
  $outbox = "$data/telemetry/outbox.jsonl"
  # Written on start, and emptied only once Analite has accepted the batch.
  $sent = Run-App 60 { (Test-Path $outbox) -and ((Get-Item $outbox).Length -eq 0) }
  if (-not $sent) { throw 'the event was not accepted by Analite within 60 s' }
  Write-Host "3. turned on: app_opened was accepted by Analite, install ID $id"
}
exit 0
