# Geometric probes for native GPUI list items and the raw selection anchor.
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot
$dir=Join-Path $root ("evidence/reflow-"+(Get-Date -Format 'yyyyMMdd-HHmmssfff'))
New-Item -ItemType Directory -Path $dir | Out-Null
$exe=Join-Path $dir 'xserial-lab.exe'
Copy-Item -LiteralPath (Join-Path $root 'target/release/xserial-lab.exe') -Destination $exe
(Get-FileHash $exe).Hash | Set-Content "$dir/build.txt"
$dir
$failed=$false
foreach($n in 65536,1048576,16777216,0){
 $modes=if($n){'B','C2'}else{'C2'}
 foreach($m in $modes){
  $params=if($n){"$m 10000 0 0 long=$n reflow"}else{'C2 1000000 0 0 mixed reflow'}
  $stem="$dir/$m-$n"
  $p=Start-Process $exe -ArgumentList $params -Wait -PassThru -RedirectStandardOutput "$stem.txt" -RedirectStandardError "$stem.err"
  $lines=@(Get-Content "$stem.txt")
  $ok=$p.ExitCode -eq 0 -and $lines.Count -gt 0 -and $lines[-1].StartsWith('end mode=')
  if($m -eq 'B'){
    $ok=$ok -and $lines[-1] -match ' x=-([0-9.]+) limit=([0-9.]+) ' -and [double]$Matches[1] -gt 0 -and $Matches[1] -eq $Matches[2]
  }else{
    $wide=@($lines | Where-Object {$_ -match '^width=900 .* ok=true$'})
    $narrow=@($lines | Where-Object {$_ -match '^width=450 .* ok=true$'})
    $ok=$ok -and $wide.Count -eq 40 -and $narrow.Count -eq 20 -and @($wide|Select-Object -Unique).Count -eq 1 -and @($narrow|Select-Object -Unique).Count -eq 1
  }
  "$params exit=$($p.ExitCode) ok=$ok" | Tee-Object -FilePath "$dir/result.txt" -Append
  if(!$ok){$failed=$true}
 }
}
if($failed){throw 'See individual reflow results.'}
