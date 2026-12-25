# Print the part of CHANGELOG.md for one version. Stops when there is none.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Version)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$found = $false
$notes = foreach ($line in Get-Content -Encoding utf8 -LiteralPath (Join-Path (Split-Path -Parent $PSScriptRoot) 'CHANGELOG.md')) {
    if ($line -match '^## +(\S+)') { $found = $Matches[1] -ceq $Version }
    elseif ($found) { $line }
}
$text = ($notes -join "`n").Trim()
if (-not $text) { throw "CHANGELOG.md has nothing under '## $Version'. Add what changed first." }
$text
