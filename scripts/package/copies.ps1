# Takes back the copies of projects that conversations worked in, before the app's data is deleted.
# Work that was not merged stays in the project as a branch. Used by install.ps1.

# Returns whether all copies are gone.
function Remove-ProjectCopies([string]$Data, [switch]$DryRun) {
    $clean = $true
    foreach ($copy in @(Get-ChildItem -LiteralPath (Join-Path $Data 'copies') -Directory -ErrorAction SilentlyContinue)) {
        # What is left of one that was already removed.
        if ($copy.Name -like '*.removed') { continue }
        if ($DryRun) { Write-Host "would: take back the project copy $($copy.FullName)"; continue }
        $problem = Remove-ProjectCopy $copy.FullName
        if ($problem) {
            Write-Warning "The project copy $($copy.FullName) is still there: $problem"
            $clean = $false
        }
    }
    $clean
}

function Remove-ProjectCopy([string]$Copy) {
    # What Git says on the error stream must not end the script.
    $ErrorActionPreference = 'Continue'
    if (-not (Get-Command git -ErrorAction SilentlyContinue)) { return 'Git was not found.' }
    if (-not (Test-Path -LiteralPath (Join-Path $Copy '.git'))) { return 'it does not belong to a project. Look into it and delete it yourself.' }
    $repository = git -C $Copy rev-parse --path-format=absolute --git-common-dir
    if ($LASTEXITCODE) { return 'its project was not found. Look into it and delete it yourself.' }
    $branch = git -C $Copy symbolic-ref --quiet --short HEAD
    if ($LASTEXITCODE) { return 'it is not on a branch. Look into it and delete it yourself.' }
    $changes = git -C $Copy status --porcelain
    if ($LASTEXITCODE) { return 'Git could not read it.' }
    if ($changes) {
        git -C $Copy add --all
        if (-not $LASTEXITCODE) { git -C $Copy commit --quiet -m 'Work in LLMDesk' | Out-Null }
        if ($LASTEXITCODE) { return 'the work in it could not be committed.' }
    }
    git "--git-dir=$repository" worktree remove --force $Copy
    if ($LASTEXITCODE) { return 'a program may still use it.' }
    # Git refuses this while something would be lost. That is the point, so it is no error.
    cmd /c "git --git-dir=`"$repository`" branch --delete `"$branch`" >nul 2>nul"
    if ($LASTEXITCODE) { Write-Host "  Work that is not merged stays in the branch $branch of $(Split-Path $repository)" }
}
