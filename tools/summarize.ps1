param([Parameter(Mandatory)][string]$Run)
$ErrorActionPreference='Stop'
$root=(Resolve-Path -LiteralPath $Run).Path
$files=Get-ChildItem -LiteralPath $root -Filter '*.csv' -File
foreach($file in $files){
 $stem=Join-Path $root $file.BaseName
 $timing=[ordered]@{case=$file.BaseName}
 foreach($token in ((Get-Content -LiteralPath "$stem.txt" -Raw) -split '\s+')){
  if($token -match '^([a-z0-9_]+)=(.+)$'){$timing[$Matches[1]]=$Matches[2]}
 }
 if(!$timing.Contains("callback_intervals")){throw "Missing data for $stem"}
 $samples=@(Import-Csv -LiteralPath $file.FullName)
 if($samples.Count -lt 2){throw "Insufficient samples for $stem"}
 $final=$samples[-1]
 $span=[double]$timing.callback_intervals/[double]$timing.mean_hz*1000
 $active=@($samples | Where-Object {[long]$_.elapsed_ms -ge ([long]$final.elapsed_ms-$span)})
 if($active.Count -lt 2){throw "Insufficient active samples for $stem"}
 $first=$active[0]
 $timing.privatePeakMiB=[Math]::Round((($active | Measure-Object private_bytes -Maximum).Maximum/1MB),1)
 $timing.workingPeakMiB=[Math]::Round((($active | Measure-Object working_set -Maximum).Maximum/1MB),1)
 $timing.meanCores=[Math]::Round((([long]$final.cpu_ms-[long]$first.cpu_ms)/([long]$final.elapsed_ms-[long]$first.elapsed_ms)),3)
 $timing.samples=$active.Count
 [PSCustomObject]$timing
}
