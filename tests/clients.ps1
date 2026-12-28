# Offline checks for the two allowed GitHub release layouts. Never run an installer.
$ErrorActionPreference='Stop'
$client=Join-Path $PSScriptRoot '..\scripts\clients.ps1'
function Invoke-RestMethod($Uri,$Headers,$TimeoutSec){
    if($Uri -cne "https://api.github.com/repos/$expectedRepo/releases/latest"){throw "Unexpected repository $Uri"}
    return $fixture
}
foreach($choice in 'chiaki','ps5upload'){
    if($choice -eq 'chiaki'){
        $expectedRepo='chiaki-ng/chiaki-ng'
        $filename='chiaki-ng-win_x64-MSYS2-installer.exe'
    }else{
        $expectedRepo='phantomptr/ps5upload'
        $filename='PS5Upload-99.0.1-win-x64-setup.exe'
    }
    $asset=@{name=$filename;digest=('sha256:'+('a'*64));browser_download_url="https://github.com/$expectedRepo/releases/download/v99.0.1/$filename"}
    $fixture=@{tag_name='v99.0.1';draft=$false;prerelease=$false;assets=@($asset)}
    $data=(& $client -Provider $choice -Action check) | ConvertFrom-Json
    if($data.latest -ne '99.0.1'){throw "Valid $choice release rejected $($data.error)"}
    foreach($case in 'digest','browser_download_url','name','prerelease','draft','tag_name'){
        $target=if($asset.ContainsKey($case)){$asset}else{$fixture}
        $prev=$target[$case]
        $target[$case]='invalid'
        $data=(& $client -Provider $choice -Action check) | ConvertFrom-Json
        if(!$data.error){throw "Accepted invalid $case in $choice"}
        $target[$case]=$prev
    }
    Write-Output "$choice release metadata checks passed"
}
exit 0
