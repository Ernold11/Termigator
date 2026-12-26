# Builds KDE's Qt Quick Controls style org.kde.breeze (qqc2-breeze-style, LGPL) with Termigator's
# patch (packaging\windows\qqc2-breeze-style.patch), against KDE Craft's Qt 6 / KF6:
#   <Out>\inst                  installed: lib\qml\org\kde\breeze, lib\plugins\kf6\kirigami\platform
#   <Out>\src\<name-version>    the patched sources (its LICENSES go into the installer)
#   <Out>\src-archive           KDE's tarball and the patch, for the sources archive
#   <Out>\step<n>.log           the output of each step (unpack, patch, build)
# Called by scripts\make-windows-installer.ps1.
#
#   powershell -ExecutionPolicy Bypass -File scripts\build-breeze-style.ps1 -Craft C:\CraftRoot -Out <dir>
#
# Needs: MSVC Build Tools, git, CMake and Ninja (Visual Studio's, Craft's or any on PATH), KDE Craft
# with extra-cmake-modules, kguiaddons, kirigami, kcolorscheme, kconfig, kiconthemes and
# kwindowsystem, and network access for the first run.
param(
    [Parameter(Mandatory = $true)][string]$Craft,
    [Parameter(Mandatory = $true)][string]$Out
)
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"  # Windows PowerShell downloads far slower with the bar

$name = "qqc2-breeze-style-6.8.4"
$url = "https://download.kde.org/stable/plasma/6.8.4/$name.tar.xz"
$sha256 = "a98c73fd3b958110c092a69094d87992bcb72a420d14ad778993d5727c0cdfd4"
$patch = Join-Path (Split-Path -Parent $PSScriptRoot) "packaging\windows\qqc2-breeze-style.patch"

$Out = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
$archive = Join-Path $Out "src-archive"
$src = Join-Path $Out "src"
$inst = Join-Path $Out "inst"
foreach ($dir in $src, $inst, (Join-Path $Out "build")) {
    if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
}
New-Item -ItemType Directory -Force $archive, $src | Out-Null

$vcvars = Get-ChildItem "${env:ProgramFiles(x86)}\Microsoft Visual Studio\*\*\VC\Auxiliary\Build\vcvars64.bat",
                        "$env:ProgramFiles\Microsoft Visual Studio\*\*\VC\Auxiliary\Build\vcvars64.bat" -ErrorAction SilentlyContinue |
          Sort-Object FullName | Select-Object -Last 1
if (-not $vcvars) { throw "vcvars64.bat (MSVC Build Tools) not found" }

# ---- download
$tarball = Join-Path $archive "$name.tar.xz"
function Good { (Test-Path $tarball) -and (Get-FileHash $tarball -Algorithm SHA256).Hash -eq $sha256 }
# download.kde.org picks a mirror per request and one may be down: ask again.
for ($try = 1; -not (Good) -and $try -le 5; $try++) {
    try { Invoke-WebRequest -UseBasicParsing -UserAgent "termigator-release-build" -Uri $url -OutFile $tarball }
    catch { Write-Warning "$url : $_"; Start-Sleep -Seconds (5 * $try) }
}
if (-not (Good)) { throw "$url : download failed or wrong SHA-256" }
Copy-Item -Force $patch $archive

# A step inside a .cmd with vcvars64.bat, its output in <Out>\step<n>.log: a file per step, as
# Windows may still hold the last step's (a virus scan) when the next one starts.
$step = 0
function Run($what, $lines) {
    $script:step++
    $log = Join-Path $Out "step$step.log"
    $script = @("@echo off",
                "call `"$($vcvars.FullName)`" >nul || exit /b 1",
                "set `"PATH=$Craft\bin;$Craft\dev-utils\bin;%PATH%`"") + $lines
    Set-Content -Path (Join-Path $Out "step$step.cmd") -Value $script -Encoding Default
    Push-Location $Out
    try { cmd /c ".\step$step.cmd > step$step.log 2>&1" } finally { Pop-Location }
    if ($LASTEXITCODE -ne 0) { throw "$what failed ($log):`n$((Get-Content $log -Tail 40) -join "`n")" }
}

# ---- unpack and patch
Run "unpacking $tarball" @("cd src || exit /b 1", "cmake -E tar xf `"$tarball`"")
$tree = Join-Path $src $name
$theme = Join-Path $tree "style\impl\Theme.qml"
$before = (Get-FileHash $theme).Hash
# Below a git repository `git apply` silently skips paths: keep git from finding one above the tree.
Run "applying $patch" @("set `"GIT_CEILING_DIRECTORIES=$src`"", "cd `"src\$name`" || exit /b 1",
                        "git -c core.autocrlf=false apply --verbose `"$patch`"")
if ((Get-FileHash $theme).Hash -eq $before) { throw "the patch did not change $theme" }

# ---- build and install
$cmakeArgs = "-G Ninja -S `"src\$name`" -B build -DCMAKE_BUILD_TYPE=Release -DBUILD_TESTING=OFF " +
             "-DCMAKE_C_COMPILER=cl -DCMAKE_CXX_COMPILER=cl " +  # not a MinGW gcc found on PATH
             "`"-DCMAKE_PREFIX_PATH=$($Craft -replace '\\', '/')`" `"-DCMAKE_INSTALL_PREFIX=$($inst -replace '\\', '/')`""
Run "building $name" @("where cmake || (echo CMake not found & exit /b 1)",
                       "where ninja || (echo Ninja not found & exit /b 1)",
                       "cmake $cmakeArgs || exit /b 1",
                       "cmake --build build || exit /b 1",
                       "cmake --install build")
foreach ($f in "lib\qml\org\kde\breeze\qmldir", "lib\plugins\kf6\kirigami\platform\org.kde.breeze.dll") {
    if (-not (Test-Path (Join-Path $inst $f))) { throw "$name did not install $inst\$f ($Out\step$step.log)" }
}
