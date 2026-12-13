<#
Installs LLMDesk for the current user. Needs no administrator, and changes neither the registry nor PATH.
You can also just start llmdesk.exe from any folder.

  install.cmd                       copy to %LOCALAPPDATA%\Programs\LLMDesk and add a Start menu entry
  install.cmd -To D:\Apps\LLMDesk   copy to another folder
  uninstall.cmd                     in the installed folder: remove the program, and ask about conversations

An update keeps your conversations and settings, which are in the folder "data" beside the program.
#>
param(
    [string]$To = (Join-Path $env:LOCALAPPDATA 'Programs\LLMDesk'),
    [string]$StartMenu = [Environment]::GetFolderPath('Programs'),
    [switch]$Remove,
    # Do not ask. Conversations are kept unless -RemoveData is there too.
    [switch]$Yes,
    [switch]$RemoveData
)
$ErrorActionPreference = 'Stop'
$files = 'llmdesk.exe', 'README.md', 'LICENSE-MIT', 'LICENSE-APACHE', 'THIRD-PARTY-LICENSES.txt', 'install.cmd', 'install.ps1', 'copies.ps1', 'uninstall.cmd'
$shortcut = Join-Path $StartMenu 'LLMDesk.lnk'

function Assert-Closed([string]$Folder) {
    $exe = Join-Path $Folder 'llmdesk.exe'
    if (Get-Process llmdesk -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe }) {
        throw 'LLMDesk is running. Close it first, then try again.'
    }
}

if ($Remove) {
    $folder = $PSScriptRoot
    Assert-Closed $folder
    if (-not $Yes) {
        if ((Read-Host "Remove LLMDesk from $folder? Type yes to continue") -ne 'yes') { 'Cancelled.'; exit }
        $RemoveData = (Read-Host 'Also delete your conversations and settings? Type yes to delete them') -eq 'yes'
    }
    $data = Join-Path $folder 'data'
    . (Join-Path $folder 'copies.ps1')
    if ($RemoveData -and -not (Remove-ProjectCopies $data)) { throw 'Stopped, so that no work is lost. Nothing else was removed.' }
    if (Test-Path -LiteralPath $shortcut) {
        # Only our own entry, not that of another copy.
        $target = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut).TargetPath
        if ($target -eq (Join-Path $folder 'llmdesk.exe')) { Remove-Item -LiteralPath $shortcut }
    }
    # Only what was installed. Anything else in this folder is not ours to delete.
    foreach ($file in $files) { Remove-Item -LiteralPath (Join-Path $folder $file) -ErrorAction SilentlyContinue }
    if ($RemoveData -and (Test-Path -LiteralPath $data)) { Remove-Item -LiteralPath $data -Recurse -Force }
    elseif (Test-Path -LiteralPath $data) { "Your conversations are still in $data" }
    Set-Location $env:TEMP
    if (-not (Get-ChildItem -LiteralPath $folder -Force)) { Remove-Item -LiteralPath $folder }
    'LLMDesk is removed.'
    exit
}

$To = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($To)
Assert-Closed $To
New-Item -ItemType Directory -Force $To | Out-Null
if ($To.TrimEnd('\') -ne $PSScriptRoot.TrimEnd('\')) {
    foreach ($file in $files) { Copy-Item -LiteralPath (Join-Path $PSScriptRoot $file) -Destination $To -Force }
}
$link = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut)
$link.TargetPath = Join-Path $To 'llmdesk.exe'
$link.WorkingDirectory = $To
$link.Description = 'Your AI agents in one place'
$link.Save()
"LLMDesk is installed in $To"
'You find it in the Start menu. To remove it, run uninstall.cmd in that folder.'
