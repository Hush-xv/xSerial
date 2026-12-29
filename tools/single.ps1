# Independent single-source processes. No GUI or serial backend.
param([switch]$Concurrent)
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot
$dir=Join-Path $root ("evidence/single-"+(Get-Date -Format 'yyyyMMdd-HHmmssfff'))
New-Item -ItemType Directory -Path $dir | Out-Null
$exe=Join-Path $dir 'simulate.exe'
Copy-Item -LiteralPath (Join-Path $root 'target/release/simulate.exe') -Destination $exe
(Get-FileHash $exe).Hash | Set-Content "$dir/build.txt"
"Concurrent=$Concurrent" | Set-Content "$dir/method.txt"
$dir
$jobs=@()
foreach($rate in 0..3){
 foreach($mode in 'uniform','burst'){
  $argsForRun="300 single=$rate"
  if($mode -eq 'burst'){$argsForRun+=' burst'}
  $stem="$dir/$rate-$mode"
  $proc=Start-Process -WindowStyle Hidden -FilePath $exe -ArgumentList $argsForRun -PassThru -RedirectStandardOutput "$stem.log" -RedirectStandardError "$stem.err"
  $jobs+=@([PSCustomObject]@{Stem=$stem;Process=$proc;Expected=@(11520,92160,300000,600000)[$rate]*300})
  if(!$Concurrent){$proc.WaitForExit()}
 }
}
$failed=$false
foreach($job in $jobs){
 $job.Process.WaitForExit()
 $end=Get-Content "$($job.Stem).log" -Tail 1
 $ok=$job.Process.ExitCode -eq 0 -and $end.Contains("generated: $($job.Expected), verified: $($job.Expected), recorded: 0, dropped: 0, gap_count: 0,")
 "$($job.Stem) exit=$($job.Process.ExitCode) ok=$ok $end" | Tee-Object -FilePath "$dir/result.txt" -Append
 if(!$ok){$failed=$true}
}
if($failed){throw 'See result.txt'}
