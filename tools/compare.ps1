param([ValidateRange(1,120)][int]$Seconds=120,[ValidateRange(0,30)][int]$Warmup=30,[ValidateRange(1,3)][int]$Rounds=3,[switch]$Static,[switch]$Mark,[switch]$Flow,
 [ValidateSet('A','B','C','C2','empty','HEX')][string[]]$Modes,
 [ValidateRange(10000,1000000)][int]$Rows=1000000,
 [string]$Binary,[switch]$Burst,[switch]$Reserve)
$ErrorActionPreference='Stop'
if($Reserve -and !$Binary){throw '-Reserve is for archived contiguous builds only. Supply -Binary.'}
$root=Split-Path $PSScriptRoot
$dir=Join-Path $root ("evidence/compare-"+(Get-Date -Format 'yyyyMMdd-HHmmssfff'))
New-Item -ItemType Directory -Path $dir | Out-Null
$exe=Join-Path $dir 'xserial-lab.exe'
if(!$Binary){$Binary=Join-Path $root 'target/release/xserial-lab.exe'}
Copy-Item -LiteralPath $Binary -Destination $exe
(Get-FileHash $exe).Hash | Set-Content "$dir/build.txt"
$dir
foreach($round in 1..$Rounds){
 $order=if($Modes){$Modes}else{@('ABC','BCA','CAB')[$round-1].ToCharArray()}
 foreach($candidate in $order){
  $mode=if($Flow -and $candidate -eq 'C'){'C2'}else{[string]$candidate}
  $stem="$dir/$round-$mode"
  $params="$mode $Rows $Seconds $Warmup"
  if(!$Static){$params+=' append'}
  if($Burst -and !$Static){$params+=' burst'}
  if($Reserve -and !$Static){$params+=' reserve'}
  if($Mark){$params+=' mark'}
  Add-Content "$dir/workload.txt" "$round $params"
  $process=Start-Process -FilePath $exe -ArgumentList $params -PassThru -RedirectStandardOutput "$stem.txt" -RedirectStandardError "$stem.err"
  $clock=[Diagnostics.Stopwatch]::StartNew()
  $samples=[Collections.Generic.List[string]]::new()
  $samples.Add('elapsed_ms,private_bytes,working_set,cpu_ms,handles,threads')
  while(!$process.WaitForExit(1000)){
    $process.Refresh()
    if($process.HasExited){break}
    $samples.Add( (@($clock.ElapsedMilliseconds,$process.PrivateMemorySize64,$process.WorkingSet64,[long]$process.TotalProcessorTime.TotalMilliseconds,$process.HandleCount,$process.Threads.Count) -join ',') )
  }
  $samples | Set-Content "$stem.csv"
  if($process.ExitCode -ne 0){throw "exit $($process.ExitCode), see $stem.err"}
  $summary=Get-Content "$stem.txt"
  if(!$summary){throw "Missing metrics for $stem"}
  $summary
 }
}
