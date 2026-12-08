<#
.SYNOPSIS
Warp for Windows (EXPERIMENTAL, UNTESTED on real Windows): one-time setup.
Warp is a fork of larp (https://github.com/larpcity/larp), GPL-3.0-or-later.

.DESCRIPTION
The Windows counterpart of the Linux package's linux/setup.sh. It does the
parts of that setup that apply to Windows:

  - remembers your game folder (game-dir.txt beside this script);
  - downloads the same pinned third-party files from their makers
    (NVIDIA DLSS on NVIDIA cards, AMD FidelityFX on other cards, SDL3 for
    game pads), checks the SHA-256 of every file, and puts each one where
    larp.exe looks for it (bin\dlss, bin\fsr, bin\SDL3.dll);
  - only when you ask (-WithShaderReplace): upstream larp's replacement
    shaders, from upstream's own release, checked file by file.

It needs no administrator rights. It changes nothing in the registry or in
Windows, and writes only inside this folder (bin\, game-dir.txt and a
temporary setup-temp\ folder that it deletes again). It only reads your
game folder.

Not done here, because Windows already has it or this larp.exe does not use
it: Proton, winetricks and d3dcompiler_47.dll (Windows has its own), and
Microsoft's Agility SDK (this larp.exe has no D3D12SDKVersion export, so
Windows would ignore it).

A failed or changed download leaves that part off; the setup goes on, and
the game starts without it. Run the setup again later to retry.

.PARAMETER GameDir
The game folder (the one with game_scarlett_master.exe). Without it, the
saved folder is kept, or a folder picker opens.

.PARAMETER Check
Show what is set up, without changing anything.

.PARAMETER Gpu
auto (default), nvidia, amd or intel: which downloads apply (DLSS on
NVIDIA, FSR on the others).

.PARAMETER SkipDlss
Do not download NVIDIA's DLSS DLLs.

.PARAMETER SkipFsr
Do not download AMD's FidelityFX DLLs.

.PARAMETER SkipSdl
Do not download SDL3.dll (Warp then reads pads through XInput).

.PARAMETER WithShaderReplace
Also download upstream larp's compiled replacement shaders (ray traced
shadows and reflections). They are made from the game's own shaders, so
this package does not contain them. About 134 MB. Upstream reports they
can make the rare "device lost" hang more likely on NVIDIA; if you see it,
leave them off.

.EXAMPLE
setup.bat
.EXAMPLE
setup.bat -GameDir "D:\Games\YourGame" -WithShaderReplace
#>
[CmdletBinding()]
param(
    [string]$GameDir = '',
    [switch]$Check,
    [ValidateSet('auto', 'nvidia', 'amd', 'intel')]
    [string]$Gpu = 'auto',
    [switch]$SkipDlss,
    [switch]$SkipFsr,
    [switch]$SkipSdl,
    [switch]$WithShaderReplace
)

Set-StrictMode -Version 2.0
$ErrorActionPreference = 'Stop'
# Windows PowerShell 5.1 downloads many times slower while it draws a progress bar.
$ProgressPreference = 'SilentlyContinue'

# --- The pinned downloads ----------------------------------------------------
# The same URLs and SHA-256 values as linux/setup.sh of the Linux package
# (THIRD-PARTY.txt lists them). Each SHA-256 is of the file larp loads.
# Keep every value a plain literal: the release audit compares them with
# linux/setup.sh.

# NVIDIA DLSS 310.9.16 (NVIDIA RTX SDK licence), from NVIDIA's DLSS SDK repository.
$DlssVersion = '310.9.16'
$DlssBase = 'https://github.com/NVIDIA/DLSS/raw/v310.9.16/lib/Windows_x86_64/rel'
$DlssFiles = @(
    @{ Name = 'nvngx_dlss.dll';  Sha256 = 'd00b5b0ab29c3ca101b70c3a5ecb3a01b7ef33766a3383a28a18623083e6123e' },
    @{ Name = 'nvngx_dlssd.dll'; Sha256 = 'b49435ae346f227feafe7bbe937d88277ea0ee7323975ec06488f377fdb46cee' },
    @{ Name = 'nvngx_dlssg.dll'; Sha256 = '8d59d49b36410dd6b62fef2503a5871d347415bd85d943fa0848563a95dd50c7' }
)
# AMD FidelityFX SDK 2.4.0 signed DLLs (the SDK is MIT), from GPUOpen's repository.
$FsrBase = 'https://raw.githubusercontent.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/v2.4.0/Kits/FidelityFX/signedbin'
$FsrFiles = @(
    @{ Name = 'amd_fidelityfx_loader_dx12.dll';          Sha256 = 'e2191d3c0828be45eb8affd4e3ec0378f2293adc345b772a7170edcf3b021ecb' },
    @{ Name = 'amd_fidelityfx_upscaler_dx12.dll';        Sha256 = 'aad4fccccb29084a655f9a4f9f613bd22c8c03fb4a0f8840148cc6543b4ccace' },
    @{ Name = 'amd_fidelityfx_framegeneration_dx12.dll'; Sha256 = 'e6843252f58b0341a0d80f6a20bc0d840643ee95bc48c22cac08745344577bb6' }
)
# SDL 3.4.20 (zlib licence), the official Windows x64 build. Only SDL3.dll is
# taken from the zip and checked (the zip itself is not pinned).
$SdlVersion = '3.4.20'
$SdlUrl = 'https://github.com/libsdl-org/SDL/releases/download/release-3.4.20/SDL3-3.4.20-win32-x64.zip'
$SdlDllSha256 = '66844f10251cc1c10619ed5d8e4e3224f564900ee6d69ba87d63de782addae40'
# Upstream larp v1.2.3's compiled replacement shaders (opt-in): the
# bin/shader-replace folder of upstream's own v1.2.3 FULL zip. The zip's
# SHA-256, and the folder's manifest (the SHA-256 of the `sha256sum` lines of
# every file, sorted by path), as linux/setup.sh checks them.
$ShaderReplaceVersion = 'v1.2.3'
$ShaderReplaceUrl = 'https://github.com/larpcity/larp/releases/download/v1.2.3/larp-v1.2.3-windows-FULL.zip'
$ShaderReplaceZipSha256 = 'fe327978f17801c4fb8e0afb344db21d95fe9382c462578db70c8adf6fd37449'
$ShaderReplaceManifestSha256 = '8184ee01a49e00af9353e44278fcb3936f4407efaf4aa0ef08c5979590bb4a04'

# --- Folders -------------------------------------------------------------------
$Root = $PSScriptRoot
$Bin = Join-Path $Root 'bin'
$LarpExe = Join-Path $Bin 'larp.exe'
$GameDirFile = Join-Path $Root 'game-dir.txt'
$DlssDir = Join-Path $Bin 'dlss'
$FsrDir = Join-Path $Bin 'fsr'
$SdlDll = Join-Path $Bin 'SDL3.dll'
$ShaderReplaceDir = Join-Path $Bin 'shader-replace'
$TempDir = Join-Path $Root 'setup-temp'

function Write-Note([string]$Text) { Write-Host $Text }
function Write-Warn([string]$Text) { Write-Host ('warning: ' + $Text) -ForegroundColor Yellow }

# The SHA-256 of a file, lower case; '' when it is not there.
function Get-Sha256([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return '' }
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Test-Pinned([string]$Path, [string]$Sha256) {
    return ((Get-Sha256 $Path) -eq $Sha256)
}

# Downloads $Url to $Dest (3 tries; redirects followed). True when it worked.
# WebClient takes $Dest as it is (no wildcards, unlike -OutFile) and draws
# no progress bar.
function Save-Url([string]$Url, [string]$Dest) {
    for ($try = 1; $try -le 3; $try++) {
        $client = New-Object System.Net.WebClient
        try {
            $client.Headers.Add('User-Agent', 'warp-setup')
            $client.DownloadFile($Url, $Dest)
            return $true
        } catch {
            if ($try -eq 3) {
                Write-Warn ('download failed: ' + $Url + ' (' + $_.Exception.Message + ')')
            }
        } finally {
            $client.Dispose()
        }
    }
    return $false
}

# Downloads $Url to $Dest and keeps it only when its SHA-256 is $Sha256.
# A failed download or another hash leaves nothing at $Dest.
function Get-Verified([string]$Url, [string]$Dest, [string]$Sha256) {
    $part = $Dest + '.part'
    Remove-Item -LiteralPath $part -Force -ErrorAction SilentlyContinue
    if ((Save-Url $Url $part) -and (Test-Pinned $part $Sha256)) {
        Move-Item -LiteralPath $part -Destination $Dest -Force
        return $true
    }
    Remove-Item -LiteralPath $part -Force -ErrorAction SilentlyContinue
    return $false
}

# The folder's manifest, the same value as linux/common.sh's
# larp_dir_manifest_sha256: one "<sha256>  <path>" line (LF) per file, the
# paths relative with '/', sorted by byte value; then the SHA-256 of those
# lines.
function Get-DirManifest([string]$Dir) {
    $full = (Resolve-Path -LiteralPath $Dir).ProviderPath.TrimEnd('\')
    $files = @(Get-ChildItem -LiteralPath $full -Recurse -File -Force)
    $byRel = @{}
    foreach ($f in $files) {
        $rel = $f.FullName.Substring($full.Length).TrimStart('\').Replace('\', '/')
        $byRel[$rel] = $f.FullName
    }
    [string[]]$rels = @($byRel.Keys)
    [Array]::Sort($rels, [StringComparer]::Ordinal)
    $text = New-Object System.Text.StringBuilder
    foreach ($rel in $rels) {
        [void]$text.Append((Get-Sha256 $byRel[$rel]) + '  ' + $rel + "`n")
    }
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        $hash = $sha.ComputeHash([System.Text.Encoding]::UTF8.GetBytes($text.ToString()))
    } finally {
        $sha.Dispose()
    }
    return (($hash | ForEach-Object { $_.ToString('x2') }) -join '')
}

# The graphics card vendor, as linux/common.sh's larp_detect_gpu decides it:
# nvidia when any card is NVIDIA's, else amd, else intel, else unknown.
function Get-GpuVendor {
    if ($Gpu -ne 'auto') { return $Gpu }
    $ids = @()
    try {
        $ids = @(Get-CimInstance -ClassName Win32_VideoController -ErrorAction Stop | ForEach-Object { [string]$_.PNPDeviceID })
    } catch {
        try {
            $ids = @(Get-WmiObject -Class Win32_VideoController -ErrorAction Stop | ForEach-Object { [string]$_.PNPDeviceID })
        } catch {
            $ids = @()
        }
    }
    $all = ($ids -join ' ').ToUpperInvariant()
    if ($all.Contains('VEN_10DE')) { return 'nvidia' }
    if ($all.Contains('VEN_1002')) { return 'amd' }
    if ($all.Contains('VEN_8086')) { return 'intel' }
    return 'unknown'
}

# The game's executable for a folder (or the executable itself), as
# linux/run.sh accepts it, as a full path; '' when there is none.
function Find-GameExe([string]$Path) {
    if ([string]::IsNullOrWhiteSpace($Path)) { return '' }
    $Path = $Path.Trim().Trim('"')
    try {
        $candidates = @((Join-Path $Path 'game_scarlett_master.exe'), (Join-Path (Join-Path $Path 'game') 'game_scarlett_master.exe'))
        if (Test-Path -LiteralPath $Path -PathType Leaf) {
            $candidates = @()
            if ((Split-Path -Leaf $Path) -ieq 'game_scarlett_master.exe') { $candidates = @($Path) }
        }
        foreach ($candidate in $candidates) {
            if (Test-Path -LiteralPath $candidate -PathType Leaf) {
                return (Resolve-Path -LiteralPath $candidate).ProviderPath
            }
        }
    } catch {
        # A path Windows cannot read (a drive that is not there, a bad name).
    }
    return ''
}

function Read-SavedGameDir {
    if (-not (Test-Path -LiteralPath $GameDirFile -PathType Leaf)) { return '' }
    $lines = @([System.IO.File]::ReadAllLines($GameDirFile, (New-Object System.Text.UTF8Encoding $false)))
    if ($lines.Count -eq 0) { return '' }
    return $lines[0].Trim().Trim('"').TrimStart([char]0xFEFF)
}

# A folder picker; '' when it is cancelled or cannot open.
function Select-GameDir {
    try {
        Add-Type -AssemblyName System.Windows.Forms
        $dialog = New-Object System.Windows.Forms.FolderBrowserDialog
        $dialog.Description = 'Select the game folder (the one with game_scarlett_master.exe)'
        $dialog.ShowNewFolderButton = $false
        if ($dialog.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {
            return $dialog.SelectedPath
        }
        return ''
    } catch {
        return (Read-Host 'Game folder (the one with game_scarlett_master.exe)')
    }
}

# --- Checks that apply to every mode ---------------------------------------------
$vendor = Get-GpuVendor
$build = [Environment]::OSVersion.Version.Build
$d3dcompiler = Join-Path $env:SystemRoot 'System32\d3dcompiler_47.dll'

# What is tested, said by every run (README-WINDOWS.txt says the same).
Write-Note 'Warp for Windows is EXPERIMENTAL and UNTESTED: nobody has run it on real Windows.'
Write-Note 'Warp is tested only on Linux with an NVIDIA card (RTX 5070 12 GB, GE-Proton).'
Write-Note 'Other NVIDIA cards with enough video memory should work on Linux.'
Write-Note 'Untested, may not run: AMD cards and the Steam Deck. Reports are welcome.'
if ($vendor -eq 'amd') {
    Write-Warn 'this is an AMD card. Nobody has tested Warp on AMD cards; it may not run.'
}
Write-Note ''

if ($Check) {
    Write-Note 'Warp Windows setup check (experimental, untested on real Windows)'
    Write-Note ('  folder:          ' + $Root)
    Write-Note ('  larp.exe:        ' + $(if (Test-Path -LiteralPath $LarpExe -PathType Leaf) { 'present' } else { 'MISSING' }))
    $saved = Read-SavedGameDir
    $savedExe = Find-GameExe $saved
    Write-Note ('  game folder:     ' + $(if ($savedExe) { $saved } elseif ($saved) { $saved + ' (no game_scarlett_master.exe there)' } else { 'not set (run setup.bat)' }))
    Write-Note ('  Windows build:   ' + $build + $(if ($build -lt 22000) { ' (Windows 10: not expected to work, see README-WINDOWS.txt)' } else { '' }))
    Write-Note ('  64-bit Windows:  ' + $(if ([Environment]::Is64BitOperatingSystem) { 'yes' } else { 'NO (larp.exe needs 64-bit Windows)' }))
    Write-Note ('  gpu:             ' + $vendor)
    Write-Note ('  d3dcompiler_47:  ' + $(if (Test-Path -LiteralPath $d3dcompiler -PathType Leaf) { 'present (Windows)' } else { 'MISSING in System32' }))
    foreach ($f in $DlssFiles) {
        $p = Join-Path $DlssDir $f.Name
        Write-Note ('  ' + $f.Name + ': ' + $(if (Test-Pinned $p $f.Sha256) { 'present (pinned)' } elseif (Test-Path -LiteralPath $p) { 'present (not the pinned file)' } else { 'missing' }))
    }
    foreach ($f in $FsrFiles) {
        $p = Join-Path $FsrDir $f.Name
        Write-Note ('  ' + $f.Name + ': ' + $(if (Test-Pinned $p $f.Sha256) { 'present (pinned)' } elseif (Test-Path -LiteralPath $p) { 'present (not the pinned file)' } else { 'missing' }))
    }
    Write-Note ('  SDL3.dll:        ' + $(if (Test-Pinned $SdlDll $SdlDllSha256) { 'present (pinned)' } elseif (Test-Path -LiteralPath $SdlDll) { 'present (not the pinned file)' } else { 'missing (pads through XInput)' }))
    if (Test-Path -LiteralPath $ShaderReplaceDir -PathType Container) {
        Write-Note ('  shader-replace:  present' + $(if ((Get-DirManifest $ShaderReplaceDir) -eq $ShaderReplaceManifestSha256) { ' (pinned)' } else { ' (not the pinned files)' }))
    } else {
        Write-Note '  shader-replace:  not fetched (ray traced shadows and reflections off)'
    }
    exit 0
}

if (-not (Test-Path -LiteralPath $LarpExe -PathType Leaf)) {
    Write-Host ('error: ' + $LarpExe + ' is missing. Extract the whole zip, then run setup.bat again.') -ForegroundColor Red
    exit 1
}
if (-not [Environment]::Is64BitOperatingSystem) {
    Write-Host 'error: larp.exe needs 64-bit Windows.' -ForegroundColor Red
    exit 1
}
if ($build -lt 22000) {
    Write-Warn ('this is Windows build ' + $build + ' (Windows 10). This larp.exe uses Windows'' own Direct3D 12, which must support enhanced barriers; Windows 10 is not expected to work. See README-WINDOWS.txt.')
}

# --- The game folder ---------------------------------------------------------
$gameExe = ''
if ($GameDir) {
    $gameExe = Find-GameExe $GameDir
    if (-not $gameExe) {
        Write-Host ('error: game_scarlett_master.exe not found in: ' + $GameDir) -ForegroundColor Red
        exit 1
    }
} else {
    $saved = Read-SavedGameDir
    $gameExe = Find-GameExe $saved
    if ($gameExe) {
        Write-Note ('Game folder (saved): ' + (Split-Path -Parent $gameExe))
    } else {
        Write-Note 'Select the game folder (the one with game_scarlett_master.exe).'
        $picked = Select-GameDir
        $gameExe = Find-GameExe $picked
        if (-not $gameExe) {
            Write-Host ('error: game_scarlett_master.exe not found in: ' + $picked) -ForegroundColor Red
            Write-Host 'Run setup.bat again, or give the folder: setup.bat -GameDir "D:\path\to\game"'
            exit 1
        }
    }
}
$gameFolder = Split-Path -Parent $gameExe
# UTF-8 without a byte order mark, as upstream larp's 1-Select-Game-Folder.bat
# writes it; play.bat reads it the same way.
[System.IO.File]::WriteAllText($GameDirFile, $gameFolder + "`r`n", (New-Object System.Text.UTF8Encoding $false))
Write-Note ('Saved the game folder in game-dir.txt: ' + $gameFolder)

if (Test-Path -LiteralPath $d3dcompiler -PathType Leaf) {
    Write-Note 'd3dcompiler_47.dll: Windows has it, nothing to fetch.'
} else {
    Write-Warn ('Windows has no ' + $d3dcompiler + ': Warp''s ray traced lighting helpers stay off.')
}

try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
} catch {
}
[void][System.IO.Directory]::CreateDirectory($TempDir)

try {
    # --- NVIDIA DLSS (NVIDIA cards) ------------------------------------------
    if ($vendor -eq 'nvidia' -and -not $SkipDlss) {
        [void][System.IO.Directory]::CreateDirectory($DlssDir)
        foreach ($f in $DlssFiles) {
            $dest = Join-Path $DlssDir $f.Name
            # A file already there (yours, or one fetched before) is kept.
            if (Test-Path -LiteralPath $dest) { continue }
            Write-Note ('Fetching ' + $f.Name + ' (NVIDIA DLSS ' + $DlssVersion + ')...')
            if (-not (Get-Verified ($DlssBase + '/' + $f.Name) $dest $f.Sha256)) {
                Write-Warn ('could not fetch ' + $f.Name + ' (or its SHA-256 differs): DLSS stays off until it is there. Run setup.bat again later, or copy it into bin\dlss yourself.')
            }
        }
        if (-not (Test-Path -LiteralPath (Join-Path $DlssDir 'nvngx_dlss.dll'))) {
            Write-Note 'note: bin\dlss\nvngx_dlss.dll is missing, so DLSS stays off.'
        }
    }

    # --- AMD FidelityFX (cards other than NVIDIA) -----------------------------
    if ($vendor -ne 'nvidia' -and -not $SkipFsr) {
        [void][System.IO.Directory]::CreateDirectory($FsrDir)
        $fsrOk = $true
        foreach ($f in $FsrFiles) {
            $dest = Join-Path $FsrDir $f.Name
            if (Test-Pinned $dest $f.Sha256) { continue }
            Write-Note ('Fetching ' + $f.Name + ' (FidelityFX SDK 2.4.0)...')
            if (-not (Get-Verified ($FsrBase + '/' + $f.Name) $dest $f.Sha256)) {
                Write-Warn ('could not fetch ' + $f.Name + ' (or its SHA-256 differs): FSR stays off. Run setup.bat again later, or pass -SkipFsr.')
                $fsrOk = $false
                break
            }
        }
        if ($fsrOk) { Write-Note ('FidelityFX DLLs ready in ' + $FsrDir + '.') }
    }

    # --- SDL3.dll (game pads) -------------------------------------------------
    if (-not $SkipSdl) {
        if (Test-Pinned $SdlDll $SdlDllSha256) {
            Write-Note ('SDL3.dll ' + $SdlVersion + ' already in bin.')
        } else {
            Write-Note ('Fetching SDL3.dll (SDL ' + $SdlVersion + ')...')
            $sdlZip = Join-Path $TempDir 'sdl.zip'
            $sdlOut = Join-Path $TempDir 'SDL3.dll'
            $sdlOk = $false
            if (Save-Url $SdlUrl $sdlZip) {
                try {
                    Add-Type -AssemblyName System.IO.Compression.FileSystem
                    $zip = [System.IO.Compression.ZipFile]::OpenRead($sdlZip)
                    try {
                        $entry = $zip.Entries | Where-Object { $_.FullName -eq 'SDL3.dll' } | Select-Object -First 1
                        if ($entry) {
                            [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $sdlOut, $true)
                        }
                    } finally {
                        $zip.Dispose()
                    }
                    if (Test-Pinned $sdlOut $SdlDllSha256) {
                        Move-Item -LiteralPath $sdlOut -Destination $SdlDll -Force
                        $sdlOk = $true
                    }
                } catch {
                    $sdlOk = $false
                }
            }
            if ($sdlOk) {
                Write-Note 'SDL3.dll ready in bin.'
            } else {
                Write-Warn 'could not fetch SDL3.dll (or its SHA-256 differs): pads are read through XInput. Run setup.bat again later, or pass -SkipSdl.'
            }
        }
    }

    # --- Opt-in: upstream larp's replacement shaders ------------------------------
    if ($WithShaderReplace) {
        if ((Test-Path -LiteralPath $ShaderReplaceDir -PathType Container) -and ((Get-DirManifest $ShaderReplaceDir) -eq $ShaderReplaceManifestSha256)) {
            Write-Note ('shader-replace (upstream larp ' + $ShaderReplaceVersion + ') already in bin.')
        } else {
            Write-Note ('Fetching upstream larp ' + $ShaderReplaceVersion + '''s release zip for its shader-replace folder (about 134 MB)...')
            $srZip = Join-Path $TempDir 'larp.zip'
            $srOut = Join-Path $TempDir 'shader-replace'
            $srOk = $false
            if ((Save-Url $ShaderReplaceUrl $srZip) -and (Test-Pinned $srZip $ShaderReplaceZipSha256)) {
                try {
                    Add-Type -AssemblyName System.IO.Compression.FileSystem
                    $zip = [System.IO.Compression.ZipFile]::OpenRead($srZip)
                    try {
                        $prefix = ''
                        foreach ($e in $zip.Entries) {
                            $name = $e.FullName.Replace('\', '/')
                            $at = $name.IndexOf('bin/shader-replace/')
                            if ($at -eq 0 -or ($at -gt 0 -and $name[$at - 1] -eq '/')) {
                                $prefix = $name.Substring(0, $at + 'bin/shader-replace/'.Length)
                                break
                            }
                        }
                        if ($prefix) {
                            [void][System.IO.Directory]::CreateDirectory($srOut)
                            foreach ($e in $zip.Entries) {
                                $name = $e.FullName.Replace('\', '/')
                                if (-not $name.StartsWith($prefix) -or $name.EndsWith('/')) { continue }
                                $rel = $name.Substring($prefix.Length)
                                # Never outside the folder.
                                if ($rel.Contains(':') -or $rel.StartsWith('/') -or ('/' + $rel + '/').Contains('/../')) { throw ('unsafe name in the zip: ' + $name) }
                                $dest = Join-Path $srOut ($rel.Replace('/', '\'))
                                [void][System.IO.Directory]::CreateDirectory((Split-Path -Parent $dest))
                                [System.IO.Compression.ZipFileExtensions]::ExtractToFile($e, $dest, $true)
                            }
                        }
                    } finally {
                        $zip.Dispose()
                    }
                    if ($prefix -and ((Get-DirManifest $srOut) -eq $ShaderReplaceManifestSha256)) {
                        if (Test-Path -LiteralPath $ShaderReplaceDir) {
                            Remove-Item -LiteralPath $ShaderReplaceDir -Recurse -Force
                        }
                        Move-Item -LiteralPath $srOut -Destination $ShaderReplaceDir
                        $srOk = $true
                    }
                } catch {
                    Write-Warn ('shader-replace: ' + $_.Exception.Message)
                    $srOk = $false
                }
            }
            if ($srOk) {
                Write-Note 'shader-replace ready in bin\shader-replace; larp.exe uses it.'
                Write-Note 'note: upstream reports these shaders can make the rare "device lost" hang more likely on NVIDIA; if you see it, leave them off.'
            } else {
                Write-Warn 'could not fetch shader-replace (or its files differ from the pinned ones): Warp runs without it.'
            }
        }
    }
} finally {
    Remove-Item -LiteralPath $TempDir -Recurse -Force -ErrorAction SilentlyContinue
}

if ($vendor -eq 'nvidia') {
    Write-Note ''
    Write-Note 'NVIDIA: upstream larp sets a bigger driver shader heap (it prevents 0x887A0005 device removals).'
    Write-Note 'That changes a driver profile and needs an administrator, so this setup does not do it.'
    Write-Note 'See README-WINDOWS.txt, "NVIDIA shader heap".'
}
Write-Note ''
Write-Note 'Setup complete. Start the game with play.bat.'
exit 0
