# Install the same MSVC runtime and headers in CI and in the NSIS package job.
$ErrorActionPreference = 'Stop'
choco install -y --no-progress pkgconfiglite
if ($LASTEXITCODE -ne 0) { throw "Failed to install pkgconfiglite" }

$base = 'https://gstreamer.freedesktop.org/data/pkg/windows/1.26.11/msvc'
$packages = [ordered]@{
    'gstreamer-1.0-msvc-x86_64-1.26.11.msi' = '31cbc21fa0950b5c1e79c80959b2799805cb05a7a35953a13a9f790776137605'
    'gstreamer-1.0-devel-msvc-x86_64-1.26.11.msi' = 'af0a0720692052aaf5fb0cf2847ef34a87016ef0f914328d516f049e6c86f587'
}
function Find-GStreamer {
    Get-ChildItem 'C:\Program Files\gstreamer' -Recurse -Filter gstreamer-1.0.pc -ErrorAction SilentlyContinue | Select-Object -First 1
}
$pc = Find-GStreamer
if (!$pc) {
    foreach ($name in $packages.Keys) {
        $file = Join-Path $env:RUNNER_TEMP $name
        Write-Host "$(Get-Date -Format T) Downloading $name"
        curl.exe -fsSL --retry 3 "$base/$name" -o $file
        if ($LASTEXITCODE -ne 0 -or (Get-FileHash $file -Algorithm SHA256).Hash -ne $packages[$name]) {
            throw "Failed to fetch and verify $name"
        }
        Write-Host "$(Get-Date -Format T) Installing $name"
        $process = Start-Process msiexec.exe -ArgumentList "/i ""$file"" /qn /norestart ADDLOCAL=ALL" -PassThru -Wait
        if ($process.ExitCode -notin 0,3010) { throw "Installing $name failed with $($process.ExitCode)" }
    }
    $pc = Find-GStreamer
}
if (!$pc) { throw "GStreamer development files missing" }
$root = $pc.Directory.Parent.Parent.FullName
"$root\bin" >> $env:GITHUB_PATH
"PKG_CONFIG_PATH=$($pc.DirectoryName)" >> $env:GITHUB_ENV
"GSTREAMER_ROOT=$root" >> $env:GITHUB_ENV
