[CmdletBinding()]
param(
    [string]$Output = (Join-Path $PSScriptRoot '..\dist'),
    [string]$Cache = (Join-Path $PSScriptRoot '..\dist\cache')
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
function Get-VerifiedPackage([string]$File, [string]$Url, [string]$Digest) {
    $Path = Join-Path $Cache $File
    if (!(Test-Path -LiteralPath $Path -PathType Leaf)) {
        Invoke-WebRequest -Uri $Url -OutFile $Path -TimeoutSec 120
    }
    if ((Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash -ne $Digest) {
        throw "SHA256 mismatch for $File"
    }
    return $Path
}
Push-Location -LiteralPath (Join-Path $PSScriptRoot '..')
try {
    $Output = (New-Item -ItemType Directory -Force -Path $Output).FullName
    $Cache = (New-Item -ItemType Directory -Force -Path $Cache).FullName
    $SetupPackage = Get-VerifiedPackage 'tools.innosetup.7.1.1.zip' 'https://api.nuget.org/v3-flatcontainer/tools.innosetup/7.1.1/tools.innosetup.7.1.1.nupkg' '116cc1548c861f2f9bb9aef9b3017ed834e49804b6435853a8b6ba2e8f76ba67'
    $CorePackage = Get-VerifiedPackage 'sing-box-1.14.9.zip' 'https://github.com/SagerNet/sing-box/releases/download/v1.14.9/sing-box-1.14.9-windows-amd64.zip' '51fe912f6b357aca1863a747e9e521603c922fdc1557eecbef5f1271186c76f1'
    $XrayPackage = Get-VerifiedPackage 'Xray-windows-64-v26.11.9.zip' 'https://github.com/XTLS/Xray-core/releases/download/v26.11.9/Xray-windows-64.zip' '1262522266337b824f07beb8e1375786b437683b3890105469088f8e17e0a69d'
    $ZapPackage = Get-VerifiedPackage 'zapret-discord-youtube-2.0.0.zip' 'https://github.com/Flowseal/zapret-discord-youtube/releases/download/2.0.0/zapret-discord-youtube-2.0.0.zip' 'd684dd566ff286a4c4fc5615e06455058859f01e98142e2853468a9509ac3d70'
    $GPL = Get-VerifiedPackage 'GPL-3.0.txt' 'https://www.gnu.org/licenses/gpl-3.0.txt' '3972dc9744f6499f0f9b2dbf76696f2ae7ad8af9b23dde66d6af86c9dfb36986'
    $Tools = Join-Path $Cache 'innocompiler'
    Expand-Archive -LiteralPath $SetupPackage -DestinationPath $Tools -Force
    $Compiler = Join-Path $Tools 'tools\ISCC.exe'
    foreach ($Binary in $Compiler, (Join-Path $Tools 'tools\ISCmplr.dll')) {
        if ((Get-AuthenticodeSignature -FilePath $Binary).Status -ne 'Valid') {throw 'Inno Setup signature verification failed'}
    }
    cargo.exe build --locked --release
    if ($LASTEXITCODE -ne 0) {throw 'Cargo build failed'}
    cargo.exe test --locked --release
    if ($LASTEXITCODE -ne 0) {throw 'Tests failed'}
    $Project = cargo.exe metadata --format-version 1 --locked | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) {throw 'Failed to read cargo metadata'}
    $Version = ($Project.packages | Where-Object id -eq $Project.resolve.root).version
    if ($Version -notmatch '^\d+\.\d+\.\d+$') {throw 'Unexpected application version'}
    $Stage = (New-Item -ItemType Directory -Path (Join-Path $Cache ([guid]::NewGuid().ToString('N')))).FullName
    $Licenses = (New-Item -ItemType Directory -Path (Join-Path $Stage 'licenses')).FullName
    # Take only the reviewed runtime files. No service installers, command
    # scripts, update tools or general-purpose interception lists.
    $XrayArchive = [IO.Compression.ZipFile]::OpenRead($XrayPackage)
    try {
        [IO.Compression.ZipFileExtensions]::ExtractToFile($XrayArchive.GetEntry('xray.exe'), (Join-Path $Stage 'xray.exe'))
        [IO.Compression.ZipFileExtensions]::ExtractToFile($XrayArchive.GetEntry('LICENSE'), (Join-Path $Licenses 'Xray-core.txt'))
    } finally { $XrayArchive.Dispose() }
    $ZapArchive = [IO.Compression.ZipFile]::OpenRead($ZapPackage)
    try {
        foreach ($Line in Get-Content -LiteralPath 'assets\zapret-2.0.0.sha256') {
            if ($Line -cnotmatch '^([a-f0-9]{64})  ((bin|lua)/[a-zA-Z0-9_.-]+)$') { throw 'Invalid Zapret manifest' }
            $Digest = $Matches[1]
            $Relative = $Matches[2]
            $Destination = Join-Path $Stage "zapret\$Relative"
            [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($Destination))
            $Entry = $ZapArchive.GetEntry("zapret-discord-youtube-2.0.0/$Relative")
            [IO.Compression.ZipFileExtensions]::ExtractToFile($Entry, $Destination)
            if ((Get-FileHash -LiteralPath $Destination).Hash -ne $Digest) { throw "Invalid Zapret component $Relative" }
        }
    } finally { $ZapArchive.Dispose() }
    Copy-Item -LiteralPath 'assets\zapret-NOTICE.txt' -Destination (Join-Path $Licenses 'zapret.txt')
    $Archive = [IO.Compression.ZipFile]::OpenRead($CorePackage)
    try {
        foreach ($File in 'sing-box.exe','libcronet.dll','LICENSE') {
            $Entry = $Archive.GetEntry("sing-box-1.14.9-windows-amd64/$File")
            $Destination = if($File -eq 'LICENSE'){Join-Path $Licenses 'sing-box.txt'}else{Join-Path $Stage $File}
            [IO.Compression.ZipFileExtensions]::ExtractToFile($Entry, $Destination)
        }
    } finally { $Archive.Dispose() }
    Copy-Item -LiteralPath (Join-Path $Project.target_directory 'release\panel.exe') -Destination (Join-Path $Stage 'Panel.exe')
    Copy-Item -LiteralPath '.\README.md' -Destination $Stage
    Copy-Item -LiteralPath $GPL -Destination (Join-Path $Licenses 'GPL-3.0.txt')
    Copy-Item -LiteralPath '.\fonts\LICENSE.txt' -Destination (Join-Path $Licenses 'Inter.txt')
    Copy-Item -LiteralPath '.\assets\emoji-NOTICE.txt' -Destination (Join-Path $Licenses 'emoji-NOTICE.txt')
    Copy-Item -LiteralPath '.\assets\fluent-LICENSE.txt' -Destination (Join-Path $Licenses 'fluent.txt')
    Copy-Item -LiteralPath '.\assets\routes-NOTICE.txt' -Destination (Join-Path $Licenses 'routes.txt')
    [IO.File]::WriteAllText((Join-Path $Licenses 'DB-IP.txt'), "IP Geolocation by DB-IP (https://db-ip.com)`r`nIP to Country Lite, converted to binary format by utopia-geo`r`nhttps://db-ip.com/db/download/ip-to-country-lite`r`nCC BY 4.0 https://creativecommons.org/licenses/by/4.0/")
    $Notices = [Text.StringBuilder]::new()
    foreach ($Package in ($Project.packages | Where-Object source | Sort-Object name)) {
        $Dir = Split-Path -LiteralPath $Package.manifest_path
        $Files = @(Get-ChildItem -LiteralPath $Dir -File | Where-Object Name -Match '^(LICEN|COPYING|NOTICE)')
        if (!$Files.Count) {throw "License not found for $($Package.name)"}
        [void]$Notices.AppendLine("======== $($Package.name) $($Package.version) ========")
        foreach ($File in $Files) {[void]$Notices.AppendLine([IO.File]::ReadAllText($File.FullName))}
    }
    [IO.File]::WriteAllText((Join-Path $Licenses 'rust.txt'), $Notices.ToString())
    & $Compiler '/Q' "/DVersion=$Version" "/DPayload=$Stage" "/O$Output" (Join-Path $PSScriptRoot 'panel.iss')
    if ($LASTEXITCODE -ne 0) {throw 'Inno Setup failed'}
    $FileName = "Panel-$Version-setup-x64.exe"
    $Hash = (Get-FileHash -LiteralPath (Join-Path $Output $FileName)).Hash.ToLowerInvariant()
    [IO.File]::WriteAllText((Join-Path $Output 'SHA256SUMS.txt'), "$Hash  $FileName"+[char]10)
    Write-Output "Build $Stage"
    Write-Output "SHA256 $Hash"
} finally { Pop-Location }
