# Installs StockStar on Windows 10 and 11 for the current user, or updates it.
#
#   irm https://raw.githubusercontent.com/phravins/StockStar/main/install.ps1 | iex
#
# It downloads the latest release from GitHub, compares its SHA-256 checksum,
# and puts the program into %LOCALAPPDATA%\Programs\StockStar, which it adds to
# your PATH. No administrator rights are needed. STOCKSTAR_TO chooses another
# folder, and STOCKSTAR_FROM another source.

& {
    $ErrorActionPreference = 'Stop'
    # The progress bar makes downloads very slow in Windows PowerShell 5.1.
    $ProgressPreference = 'SilentlyContinue'
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $from = if ($env:STOCKSTAR_FROM) { $env:STOCKSTAR_FROM } else { 'https://github.com/phravins/StockStar/releases/latest/download' }
    $to = if ($env:STOCKSTAR_TO) { $env:STOCKSTAR_TO } else { Join-Path $env:LOCALAPPDATA 'Programs\StockStar' }
    if (-not [Environment]::Is64BitOperatingSystem) {
        throw 'StockStar needs a 64-bit Windows'
    }

    # Windows on ARM runs this program too.
    $file = 'stockstar-windows-x86_64.zip'
    $work = Join-Path ([IO.Path]::GetTempPath()) ("stockstar-" + [Guid]::NewGuid())
    New-Item -ItemType Directory -Path $work | Out-Null
    try {
        Write-Host "Downloading $file"
        Invoke-WebRequest -UseBasicParsing "$from/$file" -OutFile (Join-Path $work $file)
        Invoke-WebRequest -UseBasicParsing "$from/SHA256SUMS" -OutFile (Join-Path $work 'SHA256SUMS')

        $line = Get-Content (Join-Path $work 'SHA256SUMS') | Where-Object { ($_ -split '\s+')[1] -eq $file }
        if (-not $line) { throw "the list of checksums does not name $file" }
        $expected = ($line -split '\s+')[0]
        $actual = (Get-FileHash -Algorithm SHA256 (Join-Path $work $file)).Hash
        if ($actual -ne $expected) { throw "the checksum of $file is wrong; nothing was installed" }

        Expand-Archive (Join-Path $work $file) -DestinationPath (Join-Path $work 'out')
        New-Item -ItemType Directory -Force -Path $to | Out-Null
        $program = Join-Path $to 'stockstar.exe'
        $old = "$program.old"
        # A running program cannot be overwritten, but it can be renamed.
        Remove-Item $old -Force -ErrorAction SilentlyContinue
        if (Test-Path $program) { Move-Item $program $old -Force }
        Copy-Item (Join-Path $work 'out\stockstar.exe') $program
        Remove-Item $old -Force -ErrorAction SilentlyContinue
        Write-Host "Installed $(& $program --version) in $to"
    }
    finally {
        Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
    }

    # Read and written as it is stored, so that entries such as %JAVA_HOME%\bin
    # keep their meaning.
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
    $path = [string]$key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
    if (($path -split ';') -notcontains $to) {
        $path = (@($path.TrimEnd(';'), $to) | Where-Object { $_ }) -join ';'
        $key.SetValue('Path', $path, [Microsoft.Win32.RegistryValueKind]::ExpandString)
        # Setting any variable tells Windows to read the new PATH.
        [Environment]::SetEnvironmentVariable('STOCKSTAR_INSTALLER', '1', 'User')
        [Environment]::SetEnvironmentVariable('STOCKSTAR_INSTALLER', $null, 'User')
        Write-Host "Added $to to your PATH"
    }
    $key.Close()
    if (($env:Path -split ';') -notcontains $to) { $env:Path += ";$to" }
    Write-Host 'Try it: stockstar search tata steel'
}
