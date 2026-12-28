# Gives a Windows CI machine a made-up second display. It installs a driver: not for a computer in use.
$ErrorActionPreference = "Stop"
if (!$env:CI) { throw "Only for CI" }
$dir = Join-Path $env:RUNNER_TEMP "display"
New-Item -ItemType Directory $dir | Out-Null

function Get-Release($address, $hash) {
  $name = [IO.Path]::GetFileNameWithoutExtension($address)
  $zip = Join-Path $dir "$name.zip"
  Invoke-WebRequest "https://github.com/$address" -OutFile $zip
  if ((Get-FileHash $zip).Hash -ne $hash) { throw "$name is not the expected file" }
  Expand-Archive $zip (Join-Path $dir $name)
  Join-Path $dir $name
}

$driver = Get-Release "VirtualDrivers/Virtual-Display-Driver/releases/download/26.12.3/VirtualDisplayDriver-x64.Driver.Only.zip" `
  "9238068c6288e05445381e7bfb111d71e1a554d44f5f9293d5156d181c83c066"
$tool = Get-Release "nefarius/nefcon/releases/download/v1.21.1/nefcon_v1.21.1.zip" `
  "28292f4b1417484db6ad23c47ffc18ea99d3de3bdb3bbbe60c8ed11703a3780a"
$files = Get-ChildItem $driver -Recurse -File
$files.FullName
$inf = ($files | Where-Object Name -eq "MttVDD.inf").FullName
$settings = $files | Where-Object Name -eq "vdd_settings.xml"
if ($settings) {
  New-Item -ItemType Directory C:\VirtualDisplayDriver -Force | Out-Null
  Copy-Item $settings.FullName C:\VirtualDisplayDriver
}
foreach ($catalog in $files | Where-Object Extension -eq ".cat") {
  $publisher = (Get-AuthenticodeSignature $catalog.FullName).SignerCertificate
  $store = [Security.Cryptography.X509Certificates.X509Store]::new("TrustedPublisher", "LocalMachine")
  $store.Open("ReadWrite")
  $store.Add($publisher)
  $store.Close()
}
$nefcon = (Get-ChildItem $tool -Recurse -Filter nefconc.exe | Where-Object FullName -match "x64").FullName
& $nefcon --create-device-node --hardware-id Root\MttVDD --class-name Display --class-guid 4d36e968-e325-11ce-bfc1-08002be10318
pnputil /add-driver $inf /install
Start-Sleep 5
DisplaySwitch.exe /extend
Start-Sleep 5
Get-PnpDevice -Class Display, Monitor | Format-Table -AutoSize
Add-Type -AssemblyName System.Windows.Forms
[System.Windows.Forms.Screen]::AllScreens | Format-Table DeviceName, Bounds, Primary
