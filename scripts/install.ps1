[CmdletBinding()]
param([string]$DataDir = "$env:LOCALAPPDATA\dev.angelodeved.sakura",[string]$Agent,[switch]$CheckOnly)
$ErrorActionPreference='Stop'
[Console]::OutputEncoding = New-Object Text.UTF8Encoding($false)
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
$ProgressPreference='SilentlyContinue'
# Windows PowerShell 5.1 providers cannot resolve verbatim drive paths.
$DataDir=$DataDir -replace '^\\\\\?\\(?=[A-Za-z]:)',''
$Agent=$Agent -replace '^\\\\\?\\(?=[A-Za-z]:)',''
$scriptDir=$PSScriptRoot -replace '^\\\\\?\\(?=[A-Za-z]:)',''
$packages=Get-Content -Raw -LiteralPath "$scriptDir\packages.json" | ConvertFrom-Json
$runtime=Join-Path $DataDir 'runtime'
$cache=Join-Path $DataDir 'downloads'
$script:failed=0
function Write-Status($name,$state,$message) {
    [Console]::WriteLine("$name|$state|$message")
}
. "$scriptDir\download.ps1"
function Test-Component($name,[scriptblock]$test,[scriptblock]$fix){
    try{
        $ok=& $test
        if($name -eq 'NVIDIA' -and $ok -like '*Vulkan'){Write-Status $name info $ok;return}
        if(!$ok -and !$CheckOnly -and $fix){& $fix; $ok=& $test}
        if(!$ok){throw 'Компонент недоступен'}
        Write-Status $name ok $ok
    }catch{
        Write-Status $name error $_.Exception.Message
        $script:failed=1
    }
}
function Test-Engine{
    $exe=Join-Path $runtime 'llama-server.exe'
    if(!(Test-Path -LiteralPath $exe)){return}
    try{
        $ErrorActionPreference="Continue"
        $output=& $exe --version 2>&1 | Out-String
        if($LASTEXITCODE -ne 0){return}
        $devices=& $exe --list-devices 2>&1 | Out-String
        if($LASTEXITCODE -eq 0 -and $devices -match '(CUDA|Vulkan)\d+'){return 'Сервер и GPU доступны'}
    }catch{return}
}
function Install-Engine([string[]]$parts){
    $new=Join-Path $DataDir ([guid]::NewGuid().ToString())
    foreach($part in $parts){
        $pkg=$packages.$part
        $zip=Get-Binary "llama.cpp" $pkg.url $pkg.sha
        Expand-Archive -LiteralPath $zip -DestinationPath $new -Force
    }
    New-Item -ItemType Directory -Force -Path $runtime | Out-Null
    Get-ChildItem -Path $new -File -Recurse | Where-Object {$_.Extension -in '.dll','.exe'} | Copy-Item -Destination $runtime -Force
    if(!(Test-Engine)){throw 'Не удалось запустить GPU-бэкенд. Проверьте драйвер видеокарты'}
}
if(!$CheckOnly){
    New-Item -ItemType Directory -Force -Path $DataDir | Out-Null
}
Test-Component 'WebView2' {
    if($Agent -and [Environment]::GetEnvironmentVariable('WEBVIEW2_USER_DATA_FOLDER')){return 'Окно WebView2 работает'}
    $wv=Get-ChildItem -Path "$([Environment]::GetFolderPath('ProgramFilesX86'))\Microsoft\EdgeWebView\Application\*\msedgewebview2.exe","$env:LOCALAPPDATA\Microsoft\EdgeWebView\Application\*\msedgewebview2.exe" -ErrorAction SilentlyContinue | Select-Object -First 1
    if($wv){return $wv.VersionInfo.FileVersion}
} {
    Install-Program 'WebView2' @{url='https://go.microsoft.com/fwlink/p/?LinkId=2124703'} 'Microsoft Corporation' '/silent /install'
}
Test-Component 'Visual C++ x64' {
    if((Test-Path "$env:windir\System32\vcruntime140_1.dll") -and (Test-Path "$env:windir\System32\msvcp140.dll")){return 'Библиотеки доступны'}
} {
    Install-Program 'Visual C++ x64' @{url='https://aka.ms/vs/17/release/vc_redist.x64.exe'} 'Microsoft Corporation' '/install /quiet /norestart'
}
Write-Status 'Подключение' info 'Выберите клиент и проверьте его на вкладке «Подключение»'
Test-Component 'NVIDIA' {
    $gpu=Get-CimInstance Win32_VideoController | Where-Object Name -Like '*NVIDIA*' | Select-Object -First 1
    if(!$gpu -or $gpu.ConfigManagerErrorCode){return 'NVIDIA не обнаружена. Резервный вариант — Vulkan'}
    return "$($gpu.Name) • $($gpu.DriverVersion)"
} $null
Test-Component 'llama.cpp' {Test-Engine} {
    $drive=[IO.DriveInfo]::new([IO.Path]::GetPathRoot([IO.Path]::GetFullPath($DataDir)))
    if($drive.AvailableFreeSpace -gt 4GB -and (Test-Path "$env:windir\System32\nvcuda.dll")){
        try{Install-Engine @('runtime','cuda');return}catch{Write-Status 'llama.cpp' busy 'Пробую Vulkan'}
    }
    if($drive.AvailableFreeSpace -lt 500MB){throw 'Освободите 500 МБ на диске приложения'}
    Install-Engine @('vulkan')
}
$voiceCfg=Join-Path $DataDir 'voice.json'
$speech=Join-Path $DataDir 'speech'
if(Test-Path $voiceCfg){
    $saved=Get-Content -LiteralPath $voiceCfg -Raw -Encoding UTF8 | ConvertFrom-Json
    if($saved.root){$speech=$saved.root}
}
if(Test-Path "$speech\speech-installed"){
    $tts=(Get-Content "$speech\speech-installed" -First 1) -eq 'True'
    Test-Component 'Речь' {
        $py=Join-Path $speech 'python\python.exe'
        if(Test-Path $py){
            $code='import vosk, sounddevice; sounddevice.query_devices()'
            if($tts){$code+='; import torch; assert torch.ones(1).item()==1'}
            & $py -B -c $code
            if(!$LASTEXITCODE){return 'Библиотеки доступны'}
        }
    } {
        & "$scriptDir\speech.ps1" -Root $speech -Tts:$tts | Out-Null
    }
}else{
    Write-Status 'Речь' info 'Установка по выбору на вкладке «Голос»'
}
$botRoot=Join-Path (Split-Path -Parent $scriptDir) 'companion'
if(Test-Path "$botRoot\main.mjs"){
    Test-Component 'Discord' {
        Push-Location -LiteralPath $botRoot
        try {
            & "$botRoot\node_modules\node-win-x64\bin\node.exe" -e "require('discord.js');require('@discordjs/voice');require('@snazzah/davey');require('opusscript');"
            if(!$LASTEXITCODE){return 'Discord Voice, DAVE и Opus доступны'}
            throw 'Переустанови Sakura для восстановления встроенного бота'
        }finally{ Pop-Location }
    } $null
}else{
    Write-Status 'Discord' info 'Модуль доступен в сборке для Windows'
}
Write-Status 'GGUF' info 'Локальные файлы выбираются вручную'
exit $script:failed
