# Only the offline lab is launched. The binary preflights and monitors disk space.
param([ValidateSet(60,1800)][int]$Seconds=60)
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot
$dir=Join-Path $root ("evidence/c03-"+(Get-Date -Format 'yyyyMMdd-HHmmssfff'))
New-Item -ItemType Directory -Path $dir | Out-Null
$exe=Join-Path $dir 'xserial-lab.exe'
Copy-Item -LiteralPath (Join-Path $root 'target/release/xserial-lab.exe') -Destination $exe
(Get-FileHash $exe).Hash | Set-Content "$dir/build.txt"
$dir
$proc=Start-Process $exe -ArgumentList "trial $Seconds" -PassThru -RedirectStandardOutput "$dir/result.txt" -RedirectStandardError "$dir/diagnostic.err"
$clock=[Diagnostics.Stopwatch]::StartNew()
'elapsed_ms,private_bytes,working_set,cpu_ms,handles,threads,bytes_on_disk' | Set-Content "$dir/process.csv"
$folder=$null
while(!$proc.WaitForExit(1000)){
 $proc.Refresh()
 if($proc.HasExited){break}
 if(!$folder){
  $line=Get-Content "$dir/result.txt" -First 1
  if($line -match 'folder=(.+)$'){
   $candidate=(Resolve-Path -LiteralPath $Matches[1]).Path
   if((Split-Path $candidate) -ne (Join-Path $root evidence) -or (Split-Path $candidate -Leaf) -notmatch '^trial-\d+$'){throw 'Unexpected recording folder'}
   $folder=$candidate
  }
 }
 $total=0
 if($folder){$total=[long](Get-ChildItem -LiteralPath $folder -Filter '*.bin' -File | Measure-Object Length -Sum).Sum}
 @($clock.ElapsedMilliseconds,$proc.PrivateMemorySize64,$proc.WorkingSet64,[long]$proc.TotalProcessorTime.TotalMilliseconds,$proc.HandleCount,$proc.Threads.Count,$total) -join ',' | Add-Content "$dir/process.csv"
}
$proc.WaitForExit()
$lines=@(Get-Content "$dir/result.txt")
$cycles=$Seconds/60
$bytes=[long]$Seconds*600000
$payload=[long]($bytes/2)
$replay=@($lines | Where-Object {$_ -match "^replay port=[0-3] first=$payload bytes=$payload OK$"} | Select-Object -Unique)
$good=@($lines | Where-Object {$_ -match "^live port=[0-3] Metrics .*generated: $bytes, verified: $bytes, recorded: $payload, dropped: 0, gap_count: 0,"})
$complete=@($lines | Where-Object {$_ -match "^trial_end .*cycles=$cycles failures=0 "})
$lines | Select-Object -Last 10
if($proc.ExitCode -ne 0 -or $complete.Count -ne 1 -or $good.Count -ne 4 -or $replay.Count -ne 4){throw "Trial incomplete, exit=$($proc.ExitCode). See $dir"}
$disk=[long](Get-ChildItem -LiteralPath $folder -Filter '*.bin' -File | Measure-Object Length -Sum).Sum
if($disk -ne 4*$payload){throw "Size mismatch $disk"}
"data_checks=OK bytes=$disk cycles=$cycles presentation=unverified" | Tee-Object -FilePath "$dir/checks.txt"
