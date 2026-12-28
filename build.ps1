[CmdletBinding()]
param([switch]$TestWindow,[switch]$SkipBundle)
$ErrorActionPreference='Stop'
Set-Location -LiteralPath $PSScriptRoot
$env:CARGO_INCREMENTAL='0'
if(!$env:CARGO_TARGET_DIR){$env:CARGO_TARGET_DIR=Join-Path $PSScriptRoot 'target'}
$release=Join-Path $env:CARGO_TARGET_DIR 'release'
function Invoke-Checked {
    $exe=$args[0]
    $arguments=$args[1..($args.Count-1)]
    & $exe @arguments
    if($LASTEXITCODE -ne 0){throw "Ошибка сборки $exe ($LASTEXITCODE)"}
}
function Require-BuildTool($exe,$id) {
    if(Get-Command $exe -ErrorAction SilentlyContinue){return}
    Invoke-Checked winget.exe install --exact --id $id --accept-source-agreements --accept-package-agreements
    $env:Path=[Environment]::GetEnvironmentVariable('Path','Machine')+';'+[Environment]::GetEnvironmentVariable('Path','User')
    if(!(Get-Command $exe -ErrorAction SilentlyContinue)){throw "Перезапустите терминал после установки $id"}
}
Require-BuildTool 'node.exe' 'OpenJS.NodeJS.LTS'
Require-BuildTool 'cargo.exe' 'Rustlang.Rustup'
$vs=Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Microsoft Visual Studio\Installer\vswhere.exe'
if(!(Test-Path $vs) -or !(& $vs -products '*' -prerelease -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath)){
    Invoke-Checked winget.exe install --exact --id Microsoft.VisualStudio.2022.BuildTools --override '--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended' --accept-package-agreements --accept-source-agreements
}
Invoke-Checked npm.cmd ci --no-fund --no-audit
Invoke-Checked npm.cmd ci --prefix companion --ignore-scripts --no-audit --no-fund
Invoke-Checked "$PSScriptRoot\companion\node_modules\node-win-x64\bin\node.exe" --test tests/voice.mjs
Invoke-Checked node.exe --test tests/manual.mjs
Invoke-Checked cargo.exe test --release --locked -p ps5-vlm-agent
Invoke-Checked cargo.exe build --release --locked -p ps5-vlm-agent
if($SkipBundle){
    Invoke-Checked npm.cmd run build
    Invoke-Checked cargo.exe build --release --locked -p sakura-desktop --features custom-protocol
    Copy-Item -LiteralPath scripts -Destination $release -Recurse -Force
}else{
    & "$PSScriptRoot\node_modules\.bin\tauri.cmd" build --bundles nsis '--' --locked
    if($LASTEXITCODE -ne 0){throw 'Ошибка сборки NSIS'}
    $setup=Get-ChildItem -Path "$release\bundle\nsis\*.exe" | Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if(!$setup){throw 'Установщик не создан'}
    New-Item -ItemType Directory -Force -Path artifacts | Out-Null
    Copy-Item -LiteralPath $setup.FullName -Destination artifacts\PS5-VLM-Agent-Setup.exe -Force
    Copy-Item -Path "$release\PS5-VLM-Agent.exe","$release\sakura-cli.exe" -Destination artifacts -Force
    Copy-Item -LiteralPath companion -Destination artifacts -Recurse -Force
    Copy-Item -LiteralPath scripts -Destination artifacts -Recurse -Force
    Copy-Item -Path config.toml,README.md,LICENSE -Destination artifacts -Force
}
if($TestWindow){Invoke-Checked npm.cmd run test:ui}
