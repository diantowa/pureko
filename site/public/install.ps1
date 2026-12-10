# pureko installer for Windows: irm https://pureko.diantowa.com/install.ps1 | iex
#
# What it does, in order:
#   1. downloads the latest release from https://github.com/diantowa/pureko/releases
#   2. checks its sha256, and with the GitHub CLI (gh) also its signed build provenance
#   3. puts pureko.exe in ~\.pureko\bin
#   4. adds ~\.pureko\bin to your user PATH, once (no administrator needed)
#   5. runs `pureko skill` so your AI agents know how to use it safely
#
# Settings, as environment variables:
#   $env:PUREKO_VERSION = 'v0.3.0'       a given release instead of the latest
#   $env:PUREKO_INSTALL = 'D:\pureko'    where it goes (the binary lands in its bin\)
#   $env:PUREKO_NO_MODIFY_PATH = '1'     leave your PATH alone
#   $env:PUREKO_NO_SKILL = '1'           don't set up the agent skill
#
# With Scoop instead: scoop bucket add pureko https://github.com/diantowa/pureko; scoop install pureko
#
# Remove it again: pureko skill --remove; Remove-Item -Recurse ~\.pureko; and take
# ~\.pureko\bin out of your user PATH (Settings > System > About > Advanced system settings >
# Environment Variables).
#
# Runs in Windows PowerShell 5.1 and PowerShell 7. Everything is inside Install-Pureko, called
# on the last line: a download cut short runs nothing.

function Install-Pureko {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'  # the progress bar makes downloads many times slower
    $repo = 'diantowa/pureko'

    if ($PSVersionTable.PSVersion.Major -lt 5) { throw 'needs PowerShell 5.1 or newer' }
    if ([Environment]::OSVersion.Platform -ne 'Win32NT') {
        throw 'this script is for Windows; on macOS run: curl -fsSL https://pureko.diantowa.com/install | sh'
    }
    $me = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
    if ($me.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw 'run this as yourself, not as administrator: pureko lives in your home folder and refuses to run elevated'
    }
    # Windows PowerShell 5.1 may still default to TLS 1.0, which GitHub refuses.
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $arch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
    $arch = switch ($arch) {
        'AMD64' { 'x64' }
        'ARM64' { 'arm64' }
        default { throw "no build for this processor ($arch)" }
    }

    $installDir = if ($env:PUREKO_INSTALL) { $env:PUREKO_INSTALL } else { Join-Path $HOME '.pureko' }
    if (-not [IO.Path]::IsPathRooted($installDir)) { throw 'PUREKO_INSTALL must be an absolute path' }
    $binDir = Join-Path $installDir 'bin'
    $exe = Join-Path $binDir 'pureko.exe'

    $version = $env:PUREKO_VERSION
    if (-not $version) {
        # The latest release redirects to its tag: no API call, so no rate limit.
        try {
            $req = [Net.WebRequest]::Create("https://github.com/$repo/releases/latest")
            $req.AllowAutoRedirect = $false
            $res = $req.GetResponse()
            $location = $res.Headers['Location']
            $res.Close()
        } catch { throw "can't reach GitHub: $($_.Exception.Message)" }
        $version = ($location -split '/')[-1]
    }
    if ($version -notmatch '^v\d+\.\d+\.\d+$') { throw "not a release: $version" }

    $asset = "pureko-$version-windows-$arch.zip"
    $url = "https://github.com/$repo/releases/download/$version/$asset"
    $tmp = Join-Path ([IO.Path]::GetTempPath()) ("pureko-install-" + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $tmp | Out-Null
    try {
        Write-Host "Downloading pureko $version"
        $zip = Join-Path $tmp $asset
        try {
            Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $zip
            Invoke-WebRequest -UseBasicParsing -Uri "$url.sha256" -OutFile "$zip.sha256"
        } catch { throw "can't download ${url}: $($_.Exception.Message)" }

        $expected = ((Get-Content -Raw "$zip.sha256").Trim() -split '\s+')[0]
        $actual = (Get-FileHash -Algorithm SHA256 $zip).Hash
        if ($actual -ne $expected) { throw "checksum doesn't match: not installing" }
        $checked = 'checksum'
        if (Get-Command gh -ErrorAction SilentlyContinue) {
            if ((Invoke-Quiet gh auth status) -eq 0) {
                if ((Invoke-Quiet gh attestation verify $zip --repo $repo) -ne 0) { throw "this download wasn't built by $repo's release workflow: not installing" }
                $checked = 'checksum and signed build provenance'
            }
        }

        $unpacked = Join-Path $tmp 'unpacked'
        Expand-Archive -Path $zip -DestinationPath $unpacked
        $new = Join-Path $unpacked 'pureko.exe'
        if (-not (Test-Path -PathType Leaf $new)) { throw 'the archive has no pureko.exe in it' }

        New-Item -ItemType Directory -Force -Path $binDir | Out-Null
        # A running pureko.exe can't be overwritten, but it can be renamed out of the way.
        $old = "$exe.old"
        Remove-Item -Force -ErrorAction SilentlyContinue $old
        if (Test-Path $exe) { Move-Item -Force $exe $old }
        Move-Item $new $exe
        Remove-Item -Force -ErrorAction SilentlyContinue $old
    } finally {
        Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $tmp
    }

    if ((Invoke-Quiet $exe --version) -ne 0) { throw "$(Get-Tilde $exe) doesn't run on this PC" }

    Write-Host ''
    Write-Host "pureko $version was installed to $(Get-Tilde $exe)"
    Write-Host "Checked: $checked."

    $changed = $false
    if ($env:PUREKO_NO_MODIFY_PATH) {
        if (-not (Test-OnPath $env:Path $binDir)) {
            Write-Host ''
            Write-Host "Add $(Get-Tilde $binDir) to your PATH to run it as pureko."
        }
    } else {
        $changed = Add-UserPath 'HKCU:\Environment' $binDir
        if ($changed) {
            Write-Host ''
            Write-Host "Added `"$(Get-Tilde $binDir)`" to your user PATH"
        }
        # This window too, so pureko runs right away (iex runs in your session).
        if (-not (Test-OnPath $env:Path $binDir)) { $env:Path = "$binDir;$env:Path" }
    }

    $first = Get-Command pureko -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($first -and $first.Source -ne $exe) {
        Write-Host ''
        Write-Host "Note: $(Get-Tilde $first.Source) is also installed and comes first on your PATH."
    }

    if (-not $env:PUREKO_NO_SKILL) {
        $ErrorActionPreference = 'Continue'  # its messages go to stderr; a failure is reported below
        Write-Host ''
        Write-Host 'Setting up the skill for your AI agents:'
        & $exe skill
        if ($LASTEXITCODE -ne 0) { Write-Host '  (skipped: run `pureko skill` later to try again)' }
    }

    Write-Host ''
    Write-Host 'To get started, run:'
    Write-Host ''
    Write-Host '  pureko'
    if ($changed) {
        Write-Host ''
        Write-Host 'Other open terminals see it once they are opened again.'
    }
}

# Runs a program with its output thrown away and returns its exit code. Windows PowerShell 5.1
# turns a program's stderr into errors, which 'Stop' would make fatal.
function Invoke-Quiet {
    $ErrorActionPreference = 'Continue'
    $program = $args[0]
    $rest = @($args | Select-Object -Skip 1)
    & $program $rest *> $null
    $LASTEXITCODE
}

# ~\x for paths in the home folder, as people write them.
function Get-Tilde([string]$Path) {
    $home_ = $HOME.TrimEnd('\')
    if ($Path.StartsWith("$home_\", [StringComparison]::OrdinalIgnoreCase)) { return '~' + $Path.Substring($home_.Length) }
    $Path
}

function Test-OnPath([string]$PathList, [string]$Dir) {
    $want = $Dir.TrimEnd('\')
    foreach ($entry in ($PathList -split ';')) {
        if ([Environment]::ExpandEnvironmentVariables($entry).TrimEnd('\') -ieq $want) { return $true }
    }
    $false
}

# Puts $Dir first in the PATH stored under $Key, unless it is there already. Returns whether it
# changed anything. The value is read and written unexpanded, as REG_EXPAND_SZ, so entries like
# %USERPROFILE%\bin stay as they are.
function Add-UserPath([string]$Key, [string]$Dir) {
    $item = Get-Item -Path $Key
    $current = $item.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
    if (Test-OnPath $current $Dir) { return $false }
    $value = if ($current) { "$Dir;$current" } else { $Dir }
    Set-ItemProperty -Path $Key -Name 'Path' -Value $value -Type ExpandString
    if ($Key -eq 'HKCU:\Environment') {
        # Setting a user variable through .NET tells Explorer and new terminals the environment
        # changed; this one exists only for that.
        [Environment]::SetEnvironmentVariable('PUREKO_INSTALL_REFRESH', '1', 'User')
        [Environment]::SetEnvironmentVariable('PUREKO_INSTALL_REFRESH', $null, 'User')
    }
    $true
}

try { Install-Pureko } catch { Write-Host "pureko install: $_" -ForegroundColor Red }
