param([string]$DataDir = "$env:LOCALAPPDATA\dev.angelodeved.sakura",[string]$Agent)
$scriptDir=$PSScriptRoot -replace '^\\\\\?\\(?=[A-Za-z]:)',''
& "$scriptDir\install.ps1" -DataDir $DataDir -Agent $Agent -CheckOnly
exit $LASTEXITCODE
