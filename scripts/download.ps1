function Get-Binary($name,$url,$hash,$signer='') {
    New-Item -ItemType Directory -Force -Path $cache | Out-Null
    $filename=if($hash){[IO.Path]::GetFileName(([uri]$url).AbsolutePath)}else{($name -replace '[^a-z0-9]','')+'.exe'}
    $dest=Join-Path $cache $filename
    for($attempt=1;$attempt -le 3;$attempt++){
        try{
            if(!$hash -or !(Test-Path -LiteralPath $dest) -or (Get-FileHash -LiteralPath $dest).Hash -ne $hash){
                Write-Status $name busy "Загрузка, попытка $attempt"
                $req=[Net.HttpWebRequest]::Create($url)
                $req.UserAgent='Sakura/2.0'
                $req.Timeout=30000
                $resp=$req.GetResponse()
                try{
                    $stream=$resp.GetResponseStream()
                    $file=[IO.File]::Create("$dest.part")
                    try{
                        $buf=New-Object byte[] 131072
                        $watch=[Diagnostics.Stopwatch]::StartNew()
                        $report=0
                        while(($n=$stream.Read($buf,0,$buf.Length)) -gt 0){
                            $file.Write($buf,0,$n)
                            if($watch.ElapsedMilliseconds -ge $report){
                                $speed=[math]::Round($file.Length/1MB/[math]::Max(0.01,$watch.Elapsed.TotalSeconds),1)
                                $size=[math]::Round($file.Length/1MB,1)
                                $progress=if($resp.ContentLength -gt 0){"$([int](100*$file.Length/$resp.ContentLength))%"}else{''}
                                Write-Status $name busy "$progress  $size МБ • $speed МБ/с"
                                $report=$watch.ElapsedMilliseconds+500
                            }
                        }
                    }finally{$file.Dispose();$stream.Dispose()}
                }finally{$resp.Dispose()}
                if($hash -and (Get-FileHash -LiteralPath "$dest.part").Hash -ne $hash){throw 'SHA-256 не совпадает'}
                Move-Item -LiteralPath "$dest.part" -Destination $dest -Force
            }
            $sig=Get-AuthenticodeSignature -LiteralPath $dest
            if($signer -and ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notmatch $signer)){throw "Подпись не подтверждена ($signer)"}
            if($sig.Status -notin 'NotSigned','Valid' -and $dest.EndsWith('.exe')){throw 'Ошибка подписи'}
            return $dest
        } catch {
            if($attempt -eq 3){throw}
            Start-Sleep -Seconds $attempt
        }
    }
}
function Install-Program($name,$pkg,$publisher,$arguments){
    $exe=Get-Binary $name $pkg.url $pkg.sha $publisher
    $params=@{FilePath=$exe;Wait=$true;PassThru=$true}
    if($arguments){$params.ArgumentList=$arguments}
    Write-Status $name busy 'Ожидание установщика'
    $proc=Start-Process @params
    if($proc.ExitCode -eq 3010){throw 'Нужна перезагрузка'}
    if($proc.ExitCode -ne 0){throw "Код установки $($proc.ExitCode)"}
}
