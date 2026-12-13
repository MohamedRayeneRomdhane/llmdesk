# Runs the probe and adds GPU memory, which only Windows counters expose.
# Build first: cargo build --release --features llmdesk/dev-tools
#   measure.ps1 [-Tabs 3] [-Exe <path>] [-Name probe] [-Background] [-NoAgents]
# -Background keeps the window behind others. -NoAgents hides running Claude sessions from it.
param([string]$Exe = "$PSScriptRoot\..\target\release\llmdesk.exe", [string]$Name = 'probe', [int]$Tabs = 3,
    [switch]$Background, [switch]$NoAgents)

$Exe = (Resolve-Path $Exe).Path
$out = Join-Path (Split-Path $Exe) "$Name.json"
Remove-Item $out -ErrorAction SilentlyContinue
# Keeps the measured window away from your own tabs and settings.
$env:LLMDESK_DATA = Join-Path (Split-Path $Exe) "$Name-data"
if ($NoAgents) { $env:CLAUDE_CONFIG_DIR = New-Item -ItemType Directory -Force (Join-Path $env:LLMDESK_DATA 'claude') }
$list = @('--tabs', $Tabs, '--probe', "`"$out`"")
if ($Background) { $list += '--background' }
$p = Start-Process $Exe -ArgumentList $list -PassThru
if ($NoAgents) { Remove-Item env:CLAUDE_CONFIG_DIR }
Remove-Item env:LLMDESK_DATA

# Sample during the idle step, which runs from about 3 s to 13 s.
Start-Sleep 7
$gpu = @{}
foreach ($kind in 'Dedicated Usage', 'Shared Usage') {
    $c = Get-Counter "\GPU Process Memory(pid_$($p.Id)_*)\$kind" -ErrorAction SilentlyContinue
    $gpu[$kind] = ($c.CounterSamples | Measure-Object CookedValue -Sum).Sum / 1MB
}
$gl = ($p.Modules | Where-Object ModuleName -match '^(nvoglv|ig\w*icd|atio6axx|opengl32)' | ForEach-Object ModuleName) -join ', '
$deadline = (Get-Date).AddSeconds(70)
while (-not (Test-Path $out) -and (Get-Date) -lt $deadline -and -not $p.HasExited) { Start-Sleep -Milliseconds 300 }
Start-Sleep -Milliseconds 300
if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }
if (-not (Test-Path $out)) { Write-Output "${Name}: no result"; exit 1 }

$r = Get-Content $out -Raw | ConvertFrom-Json
$r | Add-Member gpu_dedicated_mb ([math]::Round($gpu['Dedicated Usage'], 1))
$r | Add-Member gpu_shared_mb ([math]::Round($gpu['Shared Usage'], 1))
$r | Add-Member gl_modules $gl
"== $Name"
($r | Format-List | Out-String).Trim()
