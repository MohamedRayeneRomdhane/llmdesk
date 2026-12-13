# Builds the files for a release into target\dist: a zip that works from any folder, and its checksum.
#   package.ps1 [-SkipBuild] [-Sign <thumbprint>]
# -Sign needs a code signing certificate in your Windows certificate store (Cert:\CurrentUser\My). It also asks a
# timestamp server on the internet, so that the signature stays valid after the certificate ends.
param([switch]$SkipBuild, [string]$Sign, [string]$TimestampServer = 'http://timestamp.digicert.com')
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
Push-Location $root
try {
    if (-not $SkipBuild) {
        # Otherwise the program would contain the names of the folders it was built in.
        $cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
        $flags = "'--remap-path-prefix=$root=llmdesk', '--remap-path-prefix=$cargo=cargo'"
        cargo build --release --locked --config "target.x86_64-pc-windows-msvc.rustflags=[$flags]"
        if ($LASTEXITCODE) { throw 'The build failed.' }
    }
    # Set CARGO_TARGET_DIR to a folder in the project to build while LLMDesk is open.
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    $exe = "$target\release\llmdesk.exe"
    # dev-tools can play scripted input. It must never reach users.
    if ([Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes("$root\$exe")).Contains('unknown argument')) {
        throw 'This is a development build. Run without -SkipBuild.'
    }
    if ([Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes("$root\$exe")).Contains($root)) {
        throw 'The program contains the name of this folder. Run without -SkipBuild.'
    }
    $version = (Get-Item $exe).VersionInfo.ProductVersion
    $name = "LLMDesk-$version-windows-x64"
    $folder = "target\dist\$name"
    if (Test-Path $folder) { Remove-Item -Recurse -Force $folder }
    New-Item -ItemType Directory -Force $folder | Out-Null
    Copy-Item $exe, LICENSE-MIT, LICENSE-APACHE, scripts\package\* $folder
    if ($Sign) {
        $certificate = Get-Item -LiteralPath "Cert:\CurrentUser\My\$Sign"
        $options = @{ Certificate = $certificate; HashAlgorithm = 'SHA256'; TimestampServer = $TimestampServer }
        $signature = Set-AuthenticodeSignature -FilePath "$folder\llmdesk.exe" @options
        if ($signature.Status -ne 'Valid') { throw "The program could not be signed: $($signature.StatusMessage)" }
    }
    # The pictures stay in the repository.
    $readme = [IO.File]::ReadAllText("$root\README.md") -replace '(?m)^(!\[|\*All pictures).*\r?\n\r?\n', ''
    [IO.File]::WriteAllText("$root\$folder\README.md", $readme)
    python scripts\licences.py "$folder\THIRD-PARTY-LICENSES.txt"
    if ($LASTEXITCODE) { throw 'The licences need a look.' }
    $zip = "target\dist\$name.zip"
    Compress-Archive -Path $folder -DestinationPath $zip -Force
    $hash = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
    Set-Content "$zip.sha256" "$hash  $name.zip" -Encoding ascii
    '{0}  {1:n1} MB  {2}' -f $zip, ((Get-Item $zip).Length / 1MB), $hash
} finally { Pop-Location }
