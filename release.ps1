# Publishes the installer that GitHub built from prod, signed for the updater with the key on
# this PC. Installed copies offer it within a day, so this stops at anything unexpected.
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value

git fetch --quiet origin prod
if ($LASTEXITCODE -ne 0) { throw 'Could not fetch prod' }
$commit = git rev-parse origin/prod
if ((git rev-parse HEAD) -ne $commit -or (git status --porcelain)) {
    throw 'Check out prod as it is on GitHub first, with nothing changed'
}

# Anything above this version in the changelog, such as "Unreleased", is in prod too, and would
# go out without a word.
$changes = ((Get-Content CHANGELOG.md -Raw -Encoding UTF8) -split '(?m)^## ')[1]
if (-not "$changes".StartsWith("v$version ")) { throw "CHANGELOG.md does not start with v$version" }

$run = gh run list --workflow build.yml --branch prod --commit $commit --status success --json databaseId --jq '.[0].databaseId'
if (-not $run) { throw "GitHub has not built $commit yet, or it failed there" }

$release = "$PSScriptRoot\dist\release"
Remove-Item $release -Recurse -ErrorAction Ignore
gh run download $run --name thermal-eye-installer --dir $release
if ($LASTEXITCODE -ne 0) { throw "Could not download the installer of run $run" }

$installer = "$release\ThermalEyeSetup-$version.exe"
cargo run --quiet --example release_signing -- sign $installer $version "$release\update.json"
if ($LASTEXITCODE -ne 0) { throw 'Could not sign the installer' }

# Each change on one line, because a release page breaks lines wherever the text does.
$changes = ($changes -split '\r?\n', 2)[1].Trim() -replace '\r?\n +(?=\S)', ' '
$notes = @"
## What's changed

$changes

If you already have Thermal Eye, it will offer this update by itself, or you can use **Check now** in Settings.

## New to Thermal Eye?

Download ``ThermalEyeSetup-$version.exe`` below and run it. Windows may say it protected your PC, so choose **More info**, then **Run anyway**. See the [README](https://github.com/H3katonkheir/thermal-eye#installing) for what it adds to your PC, including a note for FACEIT players.
"@
# Not Set-Content, because the one in Windows PowerShell starts the file with a mark.
[IO.File]::WriteAllText("$release\notes.md", $notes)
gh release create "v$version" $installer "$release\update.json" --target $commit --title "Thermal Eye $version" --notes-file "$release\notes.md"
if ($LASTEXITCODE -ne 0) { throw 'Could not publish the release' }
