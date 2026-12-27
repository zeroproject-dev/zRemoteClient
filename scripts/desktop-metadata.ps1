# Read the resolved Cargo package, including inherited fields, without building it.
$manifest = Join-Path $PSScriptRoot '..\app\Cargo.toml'
$workspace = cargo metadata --manifest-path $manifest --offline --locked --no-deps --format-version 1 | ConvertFrom-Json
$packages = @($workspace.packages | Where-Object { $_.metadata.desktop })
if ($LASTEXITCODE -ne 0 -or $packages.Count -ne 1) { throw 'Expected one desktop package.' }
$packages[0]
