#Requires -Version 5.1
param([switch]$Start)

# Idempotent local setup for Books on Windows: PostgreSQL 18, Poppler, Node deps,
# .env, app key, migrations and demo data. Safe to re-run.
#   powershell -ExecutionPolicy Bypass -File scripts\setup-windows.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\setup-windows.ps1 -Start

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)

$PgPort = 55432
$DbUser = 'postgres'
$StateDir = Join-Path $env:LOCALAPPDATA 'Books'
$DataDir = Join-Path $StateDir 'postgresql-18'
$PasswordFile = Join-Path $DataDir '.books-db-password'
$PasswordStage = Join-Path $StateDir '.books-db-password.new'
$LogFile = Join-Path $StateDir 'postgresql-18.log'
$SystemPgBin = 'C:\Program Files\PostgreSQL\18\bin'
$UserPgRoot = Join-Path $StateDir 'postgresql-18-tools'
$UserPgBin = Join-Path $UserPgRoot 'bin'

function Step([string]$Message) {
    Write-Output "`n==> $Message"
}

function Fail([string]$Message) {
    [Console]::Error.WriteLine($Message)
    exit 1
}

function Get-HexSecret {
    $rng = [System.Security.Cryptography.RandomNumberGenerator]::Create()
    try {
        $bytes = New-Object byte[] 32
        $rng.GetBytes($bytes)
        return ($bytes | ForEach-Object { $_.ToString('x2') }) -join ''
    } finally {
        $rng.Dispose()
    }
}

function Test-Command([string]$Name) {
    return $null -ne (Get-Command $Name -ErrorAction SilentlyContinue)
}

function Test-WingetSupportsCustom {
    $versionOutput = (& {
        $ErrorActionPreference = 'Continue'
        & winget --version 2>$null
    } | Out-String)
    if ($versionOutput -notmatch '(\d+(?:\.\d+){1,3})') { return $false }
    return [version]$Matches[1] -ge [version]'1.5.0'
}

function Test-TcpPortOpen([int]$Port) {
    $client = New-Object System.Net.Sockets.TcpClient
    try {
        $client.Connect('127.0.0.1', $Port)
        return $true
    } catch {
        return $false
    } finally {
        $client.Close()
    }
}

function Get-EffectiveConfigValue([string]$Path, [string]$Name) {
    $value = $null
    $pattern = '^\s*' + [regex]::Escape($Name) + '\s*=\s*([^#]+?)\s*(?:#.*)?$'
    foreach ($line in Get-Content $Path) {
        if ($line -match $pattern) {
            $value = $Matches[1].Trim().Trim("'")
        }
    }
    return $value
}

function Test-ManagedPgHba([string]$Path) {
    $host4 = $false
    $host6 = $false
    foreach ($line in Get-Content $Path) {
        if ($line -match '^\s*(#|$)') { continue }
        $fields = $line -split '\s+'
        if ($fields.Count -lt 4) { return $false }
        $type = $fields[0]
        $method = $fields[-1]
        if (($type -eq 'local' -or $type -like 'host*') -and $method -ne 'scram-sha-256') {
            return $false
        }
        if ($type -like 'host*' -and $fields[1] -eq 'all' -and $fields[2] -eq 'all' -and
            $fields[3] -eq '127.0.0.1/32' -and $method -eq 'scram-sha-256') {
            $host4 = $true
        }
        if ($type -like 'host*' -and $fields[1] -eq 'all' -and $fields[2] -eq 'all' -and
            $fields[3] -eq '::1/128' -and $method -eq 'scram-sha-256') {
            $host6 = $true
        }
    }
    return $host4 -and $host6
}

function Invoke-PsqlScalar([string]$Database, [string]$Sql) {
    $oldPassword = $env:PGPASSWORD
    $env:PGPASSWORD = $script:DbPassword
    try {
        $output = & $script:Psql -X -h '127.0.0.1' -p $PgPort -U $DbUser -d $Database -tAc $Sql 2>$null
        if ($LASTEXITCODE -ne 0) { return $null }
        if ($null -eq $output) { return '' }
        return ([string]($output | Select-Object -First 1)).Trim()
    } finally {
        $env:PGPASSWORD = $oldPassword
    }
}

function Invoke-Createdb {
    $oldPassword = $env:PGPASSWORD
    $env:PGPASSWORD = $script:DbPassword
    try {
        & $script:Createdb -h '127.0.0.1' -p $PgPort -U $DbUser books | Out-Host
        return $LASTEXITCODE -eq 0
    } finally {
        $env:PGPASSWORD = $oldPassword
    }
}

function Test-PopplerSupported {
    $expected = $null
    foreach ($tool in @('pdfinfo', 'pdftotext', 'pdftoppm')) {
        $command = Get-Command $tool -ErrorAction SilentlyContinue
        if ($null -eq $command) { return $false }
        $help = (& {
            $ErrorActionPreference = 'Continue'
            & $command.Source -h 2>&1
        } | Out-String)
        if ($help -notmatch 'version\s+([0-9]+\.[0-9]+\.[0-9]+)') { return $false }
        $version = $Matches[1]
        if ([version]$version -lt [version]'22.05.0') { return $false }
        if ($null -eq $expected) { $expected = $version }
        if ($version -ne $expected) { return $false }
        $required = switch ($tool) {
            'pdfinfo' { @('-f', '-l') }
            'pdftotext' { @('-tsv') }
            'pdftoppm' { @('-cropbox', '-scale-to') }
        }
        foreach ($flag in $required) {
            if ($help -notmatch ('(?m)^\s*' + [regex]::Escape($flag) + '(\s|$)')) { return $false }
        }
    }
    return $true
}

if ($env:DATABASE_URL -or $env:ADMIN_DATABASE_URL -or $env:APP_ENV) {
    Fail 'Existing environment detected. Use the manual setup in README.md.'
}

$UrlShape = '^postgres://postgres:([0-9a-f]{64})@127\.0\.0\.1:55432/books$'
$ExistingPassword = $null
if (Test-Path .env) {
    $envLines = Get-Content .env
    $appEnvLines = @($envLines | Where-Object { $_ -like 'APP_ENV=*' })
    if ($appEnvLines.Count -ne 1 -or $appEnvLines[0] -ne 'APP_ENV=local') { Fail 'Custom environment: use manual setup.' }
    $databaseLines = @($envLines | Where-Object { $_ -like 'DATABASE_URL=*' })
    $adminDatabaseLines = @($envLines | Where-Object { $_ -like 'ADMIN_DATABASE_URL=*' })
    if ($databaseLines.Count -ne 1 -or $adminDatabaseLines.Count -ne 1) { Fail 'Custom environment: use manual setup.' }
    $databaseUrl = $databaseLines[0] -replace '^DATABASE_URL=', ''
    $adminDatabaseUrl = $adminDatabaseLines[0] -replace '^ADMIN_DATABASE_URL=', ''
    if ($databaseUrl -notmatch $UrlShape -or $adminDatabaseUrl -notmatch $UrlShape -or $databaseUrl -ne $adminDatabaseUrl) {
        Fail 'Custom environment: use manual setup.'
    }
    if ($databaseUrl -match $UrlShape) { $ExistingPassword = $Matches[1] }
}

Step 'PostgreSQL 18'
if (Test-Path (Join-Path $SystemPgBin 'initdb.exe')) {
    $PgBin = $SystemPgBin
} elseif (Test-Path (Join-Path $UserPgBin 'initdb.exe')) {
    $PgBin = $UserPgBin
} else {
    if (-not (Test-Command 'winget')) {
        Fail 'PostgreSQL 18 binaries were not found and winget is unavailable. Install PostgreSQL 18, then rerun scripts\setup-windows.ps1.'
    }
    if (-not (Test-WingetSupportsCustom)) {
        Fail 'WinGet 1.5 or newer is required for PostgreSQL extraction. Update App Installer, or install PostgreSQL 18 manually, then rerun scripts\setup-windows.ps1.'
    }
    New-Item -ItemType Directory -Force -Path $StateDir | Out-Null
    $postgresInstallArgs = '--extract-only 1 --install_runtimes 1 --enable-components server,commandlinetools'
    & winget install --id PostgreSQL.PostgreSQL.18 --exact --source winget --silent --location $UserPgRoot --custom $postgresInstallArgs --accept-package-agreements --accept-source-agreements | Out-Host
    if ($LASTEXITCODE -ne 0) { Fail 'Could not extract the PostgreSQL 18 binaries with winget.' }
    $PgBin = $UserPgBin
}
$Initdb = Join-Path $PgBin 'initdb.exe'
$PgCtl = Join-Path $PgBin 'pg_ctl.exe'
$script:Psql = Join-Path $PgBin 'psql.exe'
$script:Createdb = Join-Path $PgBin 'createdb.exe'
if (-not (Test-Path $Initdb) -or -not (Test-Path $PgCtl) -or -not (Test-Path $script:Psql) -or -not (Test-Path $script:Createdb)) {
    Fail 'PostgreSQL 18 binaries were not found. Install PostgreSQL 18 or allow winget extraction, then rerun scripts\setup-windows.ps1.'
}

New-Item -ItemType Directory -Force -Path $StateDir | Out-Null
if (-not (Test-Path $DataDir)) {
    if (Test-TcpPortOpen $PgPort) {
        Fail "Port $PgPort is already in use. Use the manual setup in README.md."
    }
    $script:DbPassword = if ($ExistingPassword) { $ExistingPassword } else { Get-HexSecret }
    [System.IO.File]::WriteAllText($PasswordStage, $script:DbPassword + "`n")
    & $Initdb -D $DataDir -U $DbUser -E UTF8 --auth-local=scram-sha-256 --auth-host=scram-sha-256 --pwfile=$PasswordStage | Out-Host
    if ($LASTEXITCODE -ne 0) {
        Remove-Item -Force $PasswordStage -ErrorAction SilentlyContinue
        Fail 'PostgreSQL cluster initialization failed.'
    }
    Move-Item -Force $PasswordStage $PasswordFile
    Add-Content -Path (Join-Path $DataDir 'postgresql.conf') -Value "`r`nlisten_addresses = '127.0.0.1'`r`nport = $PgPort"
} elseif (Test-Path (Join-Path $DataDir 'PG_VERSION')) {
    if ((Get-Content (Join-Path $DataDir 'PG_VERSION') -Raw).Trim() -ne '18') {
        Fail 'Existing Books PostgreSQL data directory is not version 18. Move it aside or use manual setup.'
    }
    if (-not (Test-Path $PasswordFile) -and (Test-Path $PasswordStage)) {
        Move-Item -Force $PasswordStage $PasswordFile
    }
    if (-not (Test-Path $PasswordFile)) {
        Fail 'Existing Books PostgreSQL data directory has no script-managed password file. Use manual setup.'
    }
    $script:DbPassword = (Get-Content $PasswordFile -Raw).Trim()
    if ($script:DbPassword -notmatch '^[0-9a-f]{64}$') {
        Fail 'Existing Books PostgreSQL password file is malformed. Use manual setup.'
    }
} else {
    Fail "Existing path $DataDir is not a PostgreSQL 18 data directory. Move it aside or use manual setup."
}

$DbUrl = "postgres://$DbUser`:$($script:DbPassword)@127.0.0.1`:$PgPort/books"
if (Test-Path .env) {
    $envLines = Get-Content .env
    if (-not ($envLines -contains "DATABASE_URL=$DbUrl") -or -not ($envLines -contains "ADMIN_DATABASE_URL=$DbUrl")) {
        Fail 'Custom environment: use manual setup.'
    }
}

$postgresqlConf = Join-Path $DataDir 'postgresql.conf'
$pgHba = Join-Path $DataDir 'pg_hba.conf'
if ((Get-EffectiveConfigValue $postgresqlConf 'listen_addresses') -ne '127.0.0.1' -or
    (Get-EffectiveConfigValue $postgresqlConf 'port') -ne [string]$PgPort) {
    Fail 'Existing Books PostgreSQL cluster uses unexpected listen or port settings. Use manual setup.'
}
if (-not (Test-ManagedPgHba $pgHba)) {
    Fail 'Existing Books PostgreSQL cluster authentication is not the script-managed localhost SCRAM shape. Use manual setup.'
}

& $PgCtl -D $DataDir status | Out-Null
if ($LASTEXITCODE -ne 0) {
    & $PgCtl -D $DataDir -l $LogFile start
    if ($LASTEXITCODE -ne 0) { Fail "PostgreSQL cluster failed to start. See $LogFile." }
}
$pgSettings = Invoke-PsqlScalar 'postgres' "SELECT (SELECT setting FROM pg_settings WHERE name = 'listen_addresses') || '|' || (SELECT setting FROM pg_settings WHERE name = 'port')"
if ($pgSettings -ne "127.0.0.1|$PgPort") {
    Fail 'Existing Books PostgreSQL cluster cannot be inspected with its script-managed local credentials or uses unexpected settings. Use manual setup.'
}
$exists = Invoke-PsqlScalar 'postgres' "SELECT 1 FROM pg_database WHERE datname = 'books'"
if ($null -eq $exists) {
    Fail 'Existing Books PostgreSQL cluster cannot be inspected with its script-managed local credentials. Use manual setup.'
}
if ($exists -ne '1' -and -not (Invoke-Createdb)) {
    Fail 'Could not create the local books database.'
}

Step 'Poppler (PDF statement extraction)'
if (-not (Test-PopplerSupported)) {
    if (Test-Command 'winget') {
        & winget install --id oschwartz10612.Poppler --exact --source winget --accept-package-agreements --accept-source-agreements | Out-Host
        $env:Path = @([Environment]::GetEnvironmentVariable('Path', 'Machine'), [Environment]::GetEnvironmentVariable('Path', 'User'), $env:Path) -join ';'
    }
    if (-not (Test-PopplerSupported)) {
        Fail 'Compatible Poppler tools were not found. Install with: winget install --id oschwartz10612.Poppler --exact; then rerun scripts\setup-windows.ps1.'
    }
}

Step 'Rust toolchain and Node dependencies'
if (-not (Test-Command 'rustc')) {
    Fail 'Rust is required. Install it with https://rustup.rs/, then rerun scripts\setup-windows.ps1.'
}
$rustVersion = (& rustc --version | Select-Object -First 1) -replace '^rustc\s+([0-9.]+).*$', '$1'
if ([version]$rustVersion -lt [version]'1.99.0') {
    if (Test-Command 'rustup') {
        & rustup toolchain install 1.99.0 | Out-Host
        if ($LASTEXITCODE -ne 0) { Fail 'Could not install Rust 1.99.0.' }
        & rustup override set 1.99.0 | Out-Host
        if ($LASTEXITCODE -ne 0) { Fail 'Could not select Rust 1.99.0 for this checkout.' }
    } else {
        Fail 'Rust 1.99.0 or newer is required. Upgrade Rust, then rerun scripts\setup-windows.ps1.'
    }
}
if (-not (Test-Command 'node') -or -not (Test-Command 'npm')) {
    Fail 'Node.js 24+ (or 22.18+) with npm is required. Install it, then rerun scripts\setup-windows.ps1.'
}
$nodeVersion = (& node --version | Select-Object -First 1).TrimStart('v')
$nodeParts = $nodeVersion.Split('.')
$nodeMajor = [int]$nodeParts[0]
$nodeMinor = [int]$nodeParts[1]
if (-not ($nodeMajor -gt 24 -or $nodeMajor -eq 24 -or ($nodeMajor -eq 22 -and $nodeMinor -ge 18))) {
    Fail 'Node.js 24+ (or 22.18+) is required. Upgrade Node.js, then rerun scripts\setup-windows.ps1.'
}
& npm ci --no-audit --no-fund | Out-Host
if ($LASTEXITCODE -ne 0) { Fail 'npm ci failed.' }

Step '.env'
if (-not (Test-Path .env)) {
    $reverbSecret = Get-HexSecret
    $lines = foreach ($line in Get-Content .env.example) {
        if ($line -match '^ADMIN_DATABASE_URL=') { "ADMIN_DATABASE_URL=$DbUrl" }
        elseif ($line -match '^DATABASE_URL=') { "DATABASE_URL=$DbUrl" }
        elseif ($line -eq 'REVERB_APP_ID=') { 'REVERB_APP_ID=books-local' }
        elseif ($line -eq 'REVERB_APP_KEY=') { 'REVERB_APP_KEY=books-local-key' }
        elseif ($line -eq 'REVERB_APP_SECRET=') { "REVERB_APP_SECRET=$reverbSecret" }
        else { $line }
    }
    Set-Content -Path .env -Value $lines -Encoding ascii
}
if (-not (Select-String -Path .env -Pattern '^APP_KEY=.+' -Quiet)) {
    & cargo run -q -- key:generate | Out-Host
    if ($LASTEXITCODE -ne 0) { Fail 'key:generate failed.' }
}

Step 'Migrations and demo data'
& cargo run -q -- migrate | Out-Host
if ($LASTEXITCODE -ne 0) { Fail 'Database migrations failed.' }
$demoCount = Invoke-PsqlScalar 'books' "SELECT count(*) FROM users WHERE email = 'demo@books.local'"
if ($null -eq $demoCount) {
    Fail 'Could not inspect demo data in the local books database.'
}
if ($demoCount -eq '0') {
    $oldDemoPassword = $env:DEMO_SEED_PASSWORD
    if (-not $oldDemoPassword) { $env:DEMO_SEED_PASSWORD = 'password' }
    try {
        & cargo run -q -- db:seed | Out-Host
        if ($LASTEXITCODE -ne 0) { Fail 'Demo data seeding failed.' }
    } finally {
        $env:DEMO_SEED_PASSWORD = $oldDemoPassword
    }
}

Step 'Ready'
Write-Output 'Sign in at http://localhost:8000 as demo@books.local'
Write-Output 'Start with: npm run dev   (and cargo run -- reverb:start for live updates)'

if ($Start) {
    $cargoPath = (Get-Command cargo).Source
    $reverb = Start-Process -FilePath $cargoPath -ArgumentList @('run', '-q', '--', 'reverb:start') -PassThru -NoNewWindow
    try {
        & npm run dev | Out-Host
    } finally {
        if ($null -ne $reverb -and -not $reverb.HasExited) {
            Stop-Process -Id $reverb.Id -Force -ErrorAction SilentlyContinue
        }
    }
}
