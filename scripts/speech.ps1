
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Root,[switch]$Tts)
$ErrorActionPreference='Stop'
[Console]::OutputEncoding=New-Object Text.UTF8Encoding($false)
[Net.ServicePointManager]::SecurityProtocol=[Net.SecurityProtocolType]::Tls12
$ProgressPreference='SilentlyContinue'
function Get-Archive($url,$file,$hash){
    if(!(Test-Path -LiteralPath $file) -or (Get-FileHash -LiteralPath $file).Hash -ne $hash){
        Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $file
    }
    if((Get-FileHash -LiteralPath $file).Hash -ne $hash){throw 'SHA-256 mismatch'}
    Expand-Archive -LiteralPath $file -DestinationPath $runtime -Force
}
function Invoke-Pip {
    & $python -m pip install --no-cache-dir --disable-pip-version-check --no-input --only-binary=:all: @args
    if($LASTEXITCODE){throw 'pip failed. Check network and free space.'}
}
try {
    $Root=$Root -replace '^\\\\\?\\(?=[A-Za-z]:)',''
    $drive=[IO.DriveInfo]::new([IO.Path]::GetPathRoot([IO.Path]::GetFullPath($Root)))
    if($Tts -and !(Test-Path "$Root\python\Lib\site-packages\torch\lib\torch_cpu.dll") -and $drive.AvailableFreeSpace -lt 5GB){throw 'Choose a disk with at least 5 GB free'}
    if($drive.AvailableFreeSpace -lt 450MB){throw 'Choose a disk with at least 450 MB free'}
    $runtime=Join-Path $Root 'python'
    $python=Join-Path $runtime 'python.exe'
    $temp=Join-Path $Root 'tmp'
    New-Item -ItemType Directory -Path $runtime,$temp -Force | Out-Null
    $env:TEMP=$temp
    $env:TMP=$temp
    Get-Archive 'https://www.python.org/ftp/python/3.12.10/python-3.12.10-embed-amd64.zip' "$temp\python.zip" '4ACBED6DD1C744B0376E3B1CF57CE906F9DC9E95E68824584C8099A63025A3C3'
    Set-Content -Path "$runtime\python312._pth" -Value @('python312.zip','.','Lib\site-packages','import site') -Encoding ascii
    Get-Archive 'https://files.pythonhosted.org/packages/44/3c/d717024885424591d5376220b5e836c2d5293ce2011523c9de23ff7bf068/pip-25.3-py3-none-any.whl' "$temp\pip.zip" '9655943313a94722b7774661c21049070f6bbb0a1516bf02f7c8d5d9201514cd'
    Invoke-Pip 'setuptools==80.9.0' 'wheel==0.45.1'
    & $python -m pip install --no-cache-dir --disable-pip-version-check --no-input --no-build-isolation 'srt==3.5.3'
    if($LASTEXITCODE){throw 'srt installation failed'}
    Invoke-Pip 'sounddevice==0.5.2' 'requests>=2.32.5' 'tqdm==4.67.1' 'websockets==15.0.1' 'numpy==2.2.6'
    Invoke-Pip --no-deps 'vosk==0.3.45'
    if($Tts){
        Invoke-Pip --index-url https://download.pytorch.org/whl/cpu 'torch==2.8.0+cpu'
        & $python -c 'import torch; assert torch.ones(1).item()==1'
        if($LASTEXITCODE){throw 'PyTorch CPU check failed'}
    }
    & $python -c 'import sounddevice, vosk, numpy; vosk.SetLogLevel(-1); sounddevice.query_devices()'
    if($LASTEXITCODE){throw 'Vosk / PortAudio check failed'}
    Set-Content -LiteralPath "$Root\speech-installed" -Value (Test-Path "$runtime\Lib\site-packages\torch\lib\torch_cpu.dll") -Encoding ascii
    Write-Output 'OK'
}catch{
    [Console]::WriteLine($_.Exception.Message)
    exit 1
}
