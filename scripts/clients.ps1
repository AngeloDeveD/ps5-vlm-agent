[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('chiaki','ps5upload')][string]$Provider,
    [Parameter(Mandatory)][ValidateSet('local','check','install','open','support')][string]$Action,
    [string]$DataDir="$env:LOCALAPPDATA\dev.angelodeved.sakura",
    [string]$Agent
)
$ErrorActionPreference='Stop'
[Console]::OutputEncoding=New-Object Text.UTF8Encoding($false)
[Net.ServicePointManager]::SecurityProtocol=[Net.SecurityProtocolType]::Tls12
$ProgressPreference='SilentlyContinue'
$scriptDir=$PSScriptRoot -replace '^\\\\\?\\(?=[A-Za-z]:)',''
$cache=Join-Path ($DataDir -replace '^\\\\\?\\(?=[A-Za-z]:)','') 'downloads'
function Write-Status($name,$state,$message) { [Console]::Error.WriteLine("$name · $message") }
. "$scriptDir\download.ps1"
$remote=$Provider -eq 'ps5upload'
if($remote){
    $repo='phantomptr/ps5upload'
    $name='PS5Upload'
    $file='ps5upload-desktop.exe'
    $dirs=@("$env:LOCALAPPDATA\PS5Upload","$env:ProgramFiles\PS5Upload")
}else{
    $repo='chiaki-ng/chiaki-ng'
    $name='chiaki-ng'
    $file='chiaki.exe'
    $dirs=@("$env:ProgramFiles\chiaki-ng","$env:LOCALAPPDATA\Programs\chiaki-ng")
}
function Get-LocalClient {
    $roots=@('HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*','HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*','HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*')
    $entries=Get-ItemProperty -Path $roots -ErrorAction SilentlyContinue | Where-Object { $_.DisplayName -like "$name*" -and $_.InstallLocation }
    foreach($entry in $entries){
        $path=Join-Path $entry.InstallLocation.Trim('"') $file
        if(Test-Path -LiteralPath $path -PathType Leaf){return @{path=$path;version=[string]$entry.DisplayVersion}}
    }
    foreach($dir in $dirs){
        $path=Join-Path $dir $file
        if(Test-Path -LiteralPath $path -PathType Leaf){return @{path=$path;version=[string](Get-Item -LiteralPath $path).VersionInfo.ProductVersion}}
    }
    return @{path='';version=''}
}
function Get-ClientRelease {
    $release=Invoke-RestMethod -Uri "https://api.github.com/repos/$repo/releases/latest" -Headers @{'User-Agent'='Sakura/2.3.0'} -TimeoutSec 20
    $tag=$release.tag_name
    if($release.draft -or $release.prerelease -or $tag -cnotmatch '^v?\d+\.\d+\.\d+$'){throw 'Неизвестный формат релиза'}
    $version=$tag.TrimStart('v')
    $assetName=if($remote){"PS5Upload-$version-win-x64-setup.exe"}else{'chiaki-ng-win_x64-MSYS2-installer.exe'}
    $asset=@($release.assets | Where-Object name -CEQ $assetName)
    $url="https://github.com/$repo/releases/download/$tag/$assetName"
    if($asset.Count -ne 1 -or $asset[0].browser_download_url -cne $url -or $asset[0].digest -notmatch '^sha256:[0-9a-f]{64}$'){
        throw 'Нет проверяемого установщика Windows x64. Загрузка отменена'
    }
    return @{url=$url;sha=$asset[0].digest.Substring(7);version=$version}
}
function Test-Support {
    if($remote){
        $ffmpeg=Get-Command ffmpeg.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
        if(!$ffmpeg){return $false}
        & $ffmpeg.Source -version | Out-Null
        return ($LASTEXITCODE -eq 0)
    }
    if($Agent){
        $proc=Start-Process -FilePath ($Agent -replace '^\\\\\?\\(?=[A-Za-z]:)','') -ArgumentList '--probe-vigem' -PassThru -Wait -WindowStyle Hidden
        return ($proc.ExitCode -eq 0)
    }
    return ((Get-Service -Name ViGEmBus -ErrorAction SilentlyContinue).Status -eq 'Running')
}
try{
    $local=Get-LocalClient
    $latest=$null
    $upgrade=$false
    if($Action -in 'check','install'){
        $latest=Get-ClientRelease
        $upgrade=!$local.path -or ($local.version -match '^\d+\.\d+\.\d+(\.\d+)?$' -and [version]$latest.version -gt [version]$local.version)
        if($Action -eq 'install'){
            if(!$upgrade){throw 'Обновление не требуется или не удалось определить установленную версию'}
            Install-Program $name $latest '' ''
            $local=Get-LocalClient
            if(!$local.path -or [version]$local.version -lt [version]$latest.version){throw 'Не удалось подтвердить установку клиента'}
            $upgrade=$false
        }
    }elseif($Action -eq 'open'){
        if(!$local.path){throw 'Клиент не найден'}
        Start-Process -FilePath $local.path -WorkingDirectory (Split-Path -Parent $local.path)
    }elseif($Action -eq 'support' -and !(Test-Support)){
        if($remote){
            & winget.exe install --id Gyan.FFmpeg --exact --source winget --accept-source-agreements --accept-package-agreements --disable-interactivity | Out-Null
            if($LASTEXITCODE){throw 'Проверьте доступность winget и пакета Gyan.FFmpeg'}
        }else{
            $packages=Get-Content -Raw -LiteralPath "$scriptDir\packages.json" | ConvertFrom-Json
            Install-Program 'ViGEmBus' $packages.vigem 'Nefarius Software Solutions' ''
        }
    }
    $support=Test-Support
    @{installed=[bool]$local.path;version=$local.version;latest=$latest.version;upgrade=$upgrade;support=$support} | ConvertTo-Json -Compress
}catch{
    @{error=$_.Exception.Message} | ConvertTo-Json -Compress
    exit 1
}
