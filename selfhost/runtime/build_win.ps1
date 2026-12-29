param(
    [string]$OutLib = "$PSScriptRoot\build\eris_rt_self.lib"
)
$ErrorActionPreference = "Stop"

$OutDir = Split-Path -Parent $OutLib
if (-not (Test-Path $OutDir)) {
    New-Item -ItemType Directory -Path $OutDir | Out-Null
}

$SyncObj = Join-Path $OutDir "sync_shim.obj"
$AbiObj  = Join-Path $OutDir "rt_abi.obj"
$OsObj   = Join-Path $OutDir "rt_os.obj"
$WasmObj = Join-Path $OutDir "wasm_host.obj"
$NetObj  = Join-Path $OutDir "rt_net.obj"

clang -O2 -Wall -D_CRT_SECURE_NO_WARNINGS -c "$PSScriptRoot\sync_shim.c" -o $SyncObj
clang -O2 -Wall -D_CRT_SECURE_NO_WARNINGS -c "$PSScriptRoot\rt_abi.c" -o $AbiObj
clang -O2 -Wall -D_CRT_SECURE_NO_WARNINGS -c "$PSScriptRoot\rt_os.c" -o $OsObj
clang -O2 -Wall -D_CRT_SECURE_NO_WARNINGS -c "$PSScriptRoot\wasm_host.c" -o $WasmObj
clang -O2 -Wall -D_CRT_SECURE_NO_WARNINGS -c "$PSScriptRoot\rt_net.c" -o $NetObj

if (Test-Path $OutLib) { Remove-Item $OutLib -Force }
if (Get-Command llvm-lib -ErrorAction SilentlyContinue) {
    llvm-lib "/out:$OutLib" $SyncObj $AbiObj $OsObj $WasmObj $NetObj
} else {
    lib "/out:$OutLib" $SyncObj $AbiObj $OsObj $WasmObj $NetObj
}

Remove-Item $SyncObj, $AbiObj, $OsObj, $WasmObj, $NetObj -Force -ErrorAction SilentlyContinue
Write-Host "Built $OutLib"
