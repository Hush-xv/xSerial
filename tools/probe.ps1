# Only synthetic in-window inputs. Does not use the system clipboard.
param([ValidateSet('A','B','C','C2')][string[]]$Modes=@('A','B','C','C2'),
 [ValidateSet('probe','jumps','hold')][string[]]$Tests=@('probe','jumps','hold'))
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot
$dir=Join-Path $root ("evidence/probe-"+(Get-Date -Format 'yyyyMMdd-HHmmssfff'))
New-Item -ItemType Directory -Path $dir | Out-Null
$exe=Join-Path $dir 'xserial-lab.exe'
Copy-Item -LiteralPath (Join-Path $root 'target/release/xserial-lab.exe') -Destination $exe
(Get-FileHash $exe).Hash | Set-Content "$dir/build.txt"
$dir
$failed=$false
foreach($case in $Tests){
 foreach($mode in $Modes){
  $params=switch ($case){
   'probe' {"$mode 10000 0 0 probe"}
   'jumps' {"$mode 1000000 0 0 jumps"}
   'hold' {"$mode 1000000 60 3 append hold"}
  }
  $stem="$dir/$case-$mode"
  $p=Start-Process -FilePath $exe -ArgumentList $params -PassThru -Wait -RedirectStandardOutput "$stem.txt" -RedirectStandardError "$stem.err"
  $output=@(Get-Content "$stem.txt")
  $ok=$p.ExitCode -eq 0
  switch($case){
   'probe' {
    $lines=@($output | Where-Object {$_ -match '^stage=(drag|away|back|cross_screen|jump_5000|toggle) '})
    $ranges=@($lines | ForEach-Object {if($_ -match 'source=(\d+\.\.\d+) exact=true selected_bytes=([1-9]\d*) '){$Matches[1]}})
    $ok=$ok -and $ranges.Count -eq 45 -and $ranges[0] -eq $ranges[1] -and $ranges[0] -eq $ranges[2] -and $lines[1].Contains('first=Some(400)') -and $lines[2].Contains('first=Some(0)') -and $lines[4].Contains('first=Some(5000)') -and (@($ranges[3..44] | Select-Object -Unique).Count -eq 1)
   }
   'jumps' {$ok=$ok -and ($output -join ' ').Contains(' errors=0 ') -and ($output -join ' ').Contains('model_jumps=1000 ')}
   'hold' {$ok=$ok -and ($output -join ' ').Contains('hold_samples=60 mismatches=0 ')}
  }
  "$params exit=$($p.ExitCode) ok=$ok" | Tee-Object -FilePath "$dir/result.txt" -Append
  if(!$ok){$failed=$true}
 }
}
if($failed){throw 'Probe failed. See individual results.'}
