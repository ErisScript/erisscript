param(
    [string]$InstallDir = "$env:LOCALAPPDATA\ErisScript"
)
$ErrorActionPreference = "Stop"

Write-Host "Installing ErisScript to $InstallDir"
New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null

foreach ($sub in @("bin", "lib", "std", "include", "selfhost")) {
    $dst = Join-Path $InstallDir $sub
    if (Test-Path $dst) { Remove-Item -Recurse -Force $dst }
    $src = Join-Path $PSScriptRoot $sub
    if (Test-Path $src) { Copy-Item -Recurse -Force $src $dst }
}

$binDir = Join-Path $InstallDir "bin"
$rtLib  = Join-Path $InstallDir "lib\eris_rt_self.lib"

$userPath = [Environment]::GetEnvironmentVariable("Path", "User")
if (-not ($userPath -split ";" | Where-Object { $_ -eq $binDir })) {
    [Environment]::SetEnvironmentVariable("Path", "$binDir;$userPath", "User")
    Write-Host "Added $binDir to User PATH."
}
[Environment]::SetEnvironmentVariable("ERIS_RUNTIME", $rtLib, "User")
Write-Host "Set ERIS_RUNTIME=$rtLib"
Write-Host "Installed! Restart your terminal to use 'eris'."
