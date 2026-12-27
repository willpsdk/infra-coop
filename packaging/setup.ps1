# Copies the co-op mod into INFRA, or takes it out again.
# Install.cmd and Uninstall.cmd run this. Nothing of the game itself is changed.
param([switch]$Uninstall, [string]$Game)

$ErrorActionPreference = 'Stop'
$source = Join-Path $PSScriptRoot 'infra'
$tested = @{
    'bin\engine.dll'       = '89efd698474e17ec92db2514e3c4b2f0'
    'infra\bin\server.dll' = 'e1dad3fcb821de98bdebcf2df839b3e8'
    'infra\bin\client.dll' = 'a30c4d2ab039b6da7a6ec4148008ffaf'
}

function Say($text, $color = 'Gray') { Write-Host "  $text" -ForegroundColor $color }

function Test-Infra($folder) {
    $folder -and (Test-Path -LiteralPath (Join-Path $folder 'infra.exe')) -and
        (Test-Path -LiteralPath (Join-Path $folder 'infra\gameinfo.txt'))
}

function Find-Infra {
    $steam = foreach ($key in 'HKCU:\Software\Valve\Steam', 'HKLM:\SOFTWARE\WOW6432Node\Valve\Steam') {
        $values = Get-ItemProperty -Path $key -ErrorAction SilentlyContinue
        if ($values) { $values.SteamPath; $values.InstallPath }
    }
    $libraries = foreach ($folder in $steam | Where-Object { $_ }) {
        $folder
        $list = Join-Path $folder 'steamapps\libraryfolders.vdf'
        if (Test-Path -LiteralPath $list) {
            $text = [IO.File]::ReadAllText($list)
            foreach ($match in [regex]::Matches($text, '"path"\s+"([^"]+)"')) {
                $match.Groups[1].Value.Replace('\\', '\')
            }
        }
    }
    foreach ($library in $libraries) {
        # A library on a drive that is not connected is no reason to stop.
        try { $folder = [IO.Path]::GetFullPath("$library\steamapps\common\infra") } catch { continue }
        if (Test-Infra $folder) { return $folder }
    }
}

function Select-Infra {
    Say 'INFRA was not found. Please choose the folder that has infra.exe in it.' Yellow
    Say 'In Steam: right-click INFRA > Manage > Browse local files.'
    Add-Type -AssemblyName System.Windows.Forms
    $window = New-Object System.Windows.Forms.FolderBrowserDialog
    $window.Description = 'Choose the INFRA folder, the one with infra.exe in it'
    if ($window.ShowDialog() -eq 'OK') { return $window.SelectedPath }
}

function Install-Mod($root) {
    $target = Join-Path $root 'infra'
    $backup = Join-Path $target 'addons\infra_mp_backup'
    $new = -not (Test-Path -LiteralPath (Join-Path $target 'addons\infra_mp.dll'))
    # Files of another body would be mixed with Mark's.
    $paths = @($files) + 'models\player\chell\player.phy'
    foreach ($path in $paths) {
        $to = Join-Path $target $path
        if (-not (Test-Path -LiteralPath $to)) { continue }
        # Something another mod put there comes back with Uninstall.
        if ($new) {
            $keep = Join-Path $backup $path
            [void](New-Item -ItemType Directory -Force -Path (Split-Path $keep))
            Copy-Item -LiteralPath $to -Destination $keep -Force
        }
        if ($path -notin $files) { Remove-Item -LiteralPath $to -Force }
    }
    foreach ($path in $files) {
        $to = Join-Path $target $path
        [void](New-Item -ItemType Directory -Force -Path (Split-Path $to))
        Copy-Item -LiteralPath (Join-Path $source $path) -Destination $to -Force
        Unblock-File -LiteralPath $to
    }
}

function Uninstall-Mod($root) {
    $target = Join-Path $root 'infra'
    # The mod writes the last ones itself, when its settings are changed.
    foreach ($path in @($files) + 'cfg\infra_mp_microphone.txt' + 'cfg\infra_mp_volumes.txt' + 'cfg\infra_mp_outfit.txt') {
        $to = Join-Path $target $path
        if (Test-Path -LiteralPath $to) { Remove-Item -LiteralPath $to -Force }
    }
    $backup = Join-Path $target 'addons\infra_mp_backup'
    if (Test-Path -LiteralPath $backup) {
        foreach ($kept in Get-ChildItem -LiteralPath $backup -Recurse -File -Force) {
            $to = Join-Path $target $kept.FullName.Substring($backup.Length + 1)
            [void](New-Item -ItemType Directory -Force -Path (Split-Path $to))
            Copy-Item -LiteralPath $kept.FullName -Destination $to -Force
        }
        Remove-Item -LiteralPath $backup -Recurse -Force
    }
    # Folders that only the mod used.
    $folders = $files | ForEach-Object { $_; while ($_ = Split-Path $_) { $_ } } |
        Where-Object { $_ -notin $files } | Sort-Object -Unique | Sort-Object Length -Descending
    foreach ($folder in $folders) {
        $folder = Join-Path $target $folder
        if ((Test-Path -LiteralPath $folder) -and -not (Get-ChildItem -LiteralPath $folder -Force)) {
            Remove-Item -LiteralPath $folder -Force
        }
    }
}

Write-Host ''
Say 'INFRA Co-op' White
Write-Host ''
try {
    if (-not (Test-Path -LiteralPath $source)) { throw 'Some files are missing. Extract the whole zip and try again.' }
    $files = @(Get-ChildItem -LiteralPath $source -Recurse -File -Force |
        ForEach-Object { $_.FullName.Substring($source.Length + 1) })

    if (-not $Game) { $Game = Find-Infra }
    if (-not $Game) { $Game = Select-Infra }
    if (-not $Game) { throw 'No folder was chosen, so nothing was changed.' }
    if (-not (Test-Infra $Game)) { throw "INFRA is not in this folder: $Game" }
    Say "INFRA: $Game"

    $exe = Join-Path $Game 'infra.exe'
    if (Get-Process -Name infra -ErrorAction SilentlyContinue | Where-Object { -not $_.Path -or $_.Path -eq $exe }) {
        throw 'INFRA is running. Close it and try again.'
    }

    if ($Uninstall) {
        if (-not (Test-Path -LiteralPath (Join-Path $Game 'infra\addons\infra_mp.dll'))) {
            Say 'The co-op mod is not installed, so there is nothing to remove.'
            exit 0
        }
        Uninstall-Mod $Game
        Say 'The co-op mod is removed. Your saves are still there.' Green
        exit 0
    }

    Install-Mod $Game
    Say 'Installed.' Green
    Write-Host ''
    Say 'Start INFRA from Steam, then choose Play > Multiplayer.' White
    Say 'Everyone you play with has to install this same version.'

    $other = $tested.Keys | Where-Object {
        (Get-FileHash -LiteralPath (Join-Path $Game $_) -Algorithm MD5).Hash -ne $tested[$_]
    }
    if ($other) {
        Write-Host ''
        Say 'Your INFRA differs from the version this was made for (build 6905).' Yellow
        Say 'If co-op does not work: Steam > INFRA > Properties > Installed Files >' Yellow
        Say 'Verify integrity of game files. Then run Install again.' Yellow
    }
    if (-not (Test-Path "$env:SystemRoot\SysWOW64\msvcp140.dll")) {
        Write-Host ''
        Say 'To play through Epic you also need this from Microsoft:' Yellow
        Say 'https://aka.ms/vs/17/release/vc_redist.x86.exe' Yellow
    }
    exit 0
} catch [UnauthorizedAccessException] {
    Say 'Windows did not allow it. Right-click the file and choose "Run as administrator".' Red
    exit 1
} catch {
    Say $_.Exception.Message Red
    exit 1
}
