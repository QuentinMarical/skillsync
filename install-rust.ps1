# SkillSync en Rust sous Windows : installe la version Rust et retire la version Python.
#   irm https://raw.githubusercontent.com/QuentinMarical/skillsync/main/install-rust.ps1 | iex
# La configuration, l'état, le dépôt et les sauvegardes sont gardés. Python lui-même n'est pas désinstallé.
# Options : SKILLSYNC_REPO, SKILLSYNC_MODE (both|push|pull), SKILLSYNC_GH_USER.
# Pour les tests : SKILLSYNC_HOME, SKILLSYNC_SOURCE (dossier au lieu du téléchargement), SKILLSYNC_NO_TASK.
& {
    $ErrorActionPreference = 'Stop'
    $release = 'https://github.com/QuentinMarical/skillsync/releases/download/v2.0.0'

    function Update-SessionPath {
        $all = @($env:Path, [Environment]::GetEnvironmentVariable('Path', 'Machine'),
                 [Environment]::GetEnvironmentVariable('Path', 'User')) -join ';'
        $env:Path = ($all -split ';' | Where-Object { $_ } | Select-Object -Unique) -join ';'
    }

    function Test-Native([string]$Command, [string[]]$Arguments) {
        $ErrorActionPreference = 'Continue'
        try { & $Command @Arguments *> $null } catch { return $false }
        return $LASTEXITCODE -eq 0
    }

    function Install-Tool([string]$Command, [string]$Id, [string]$Label) {
        if (Get-Command $Command -ErrorAction SilentlyContinue) { return }
        if (-not (Get-Command winget -ErrorAction SilentlyContinue)) {
            throw "$Label est absent et winget aussi. Installez $Label à la main, puis relancez."
        }
        Write-Host "Installation de $Label..." -ForegroundColor Cyan
        $ErrorActionPreference = 'Continue'
        winget install --id $Id --exact --source winget --silent --accept-package-agreements --accept-source-agreements | Out-Host
        Update-SessionPath
        if (-not (Get-Command $Command -ErrorAction SilentlyContinue)) {
            throw "$Label reste introuvable. Fermez PowerShell, rouvrez-le et relancez la commande."
        }
    }

    $temp = Join-Path ([IO.Path]::GetTempPath()) ("skillsync-" + [Guid]::NewGuid())
    try {
        Update-SessionPath
        $dir = if ($env:SKILLSYNC_HOME) { $env:SKILLSYNC_HOME } else { Join-Path $HOME '.skillsync' }
        $config = $null
        if (Test-Path "$dir\config.json") { $config = Get-Content "$dir\config.json" -Raw -Encoding UTF8 | ConvertFrom-Json }
        $repo = if ($env:SKILLSYNC_REPO) { $env:SKILLSYNC_REPO } else { $config.repo }
        $mode = if ($env:SKILLSYNC_MODE) { $env:SKILLSYNC_MODE } else { $config.mode }

        Install-Tool 'git' 'Git.Git' 'Git'
        if (-not $repo -or $repo -notmatch '://|^git@' -or $repo -match 'github\.com') {
            Install-Tool 'gh' 'GitHub.cli' 'GitHub CLI'
            if (-not (Test-Native 'gh' @('auth', 'status', '--hostname', 'github.com'))) {
                Write-Host "Connexion à GitHub : suivez les instructions." -ForegroundColor Cyan
                $ErrorActionPreference = 'Continue'
                gh auth login --hostname github.com --git-protocol https --web
                $ErrorActionPreference = 'Stop'
                if (-not (Test-Native 'gh' @('auth', 'status', '--hostname', 'github.com'))) { throw "Connexion GitHub non terminée. Relancez la commande." }
            }
        }

        # Téléchargement et contrôle des empreintes avant de toucher à quoi que ce soit.
        New-Item -ItemType Directory -Force $temp | Out-Null
        $files = 'skillsync.exe', 'skillsyncw.exe'
        [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
        foreach ($name in $files + 'SHA256SUMS') {
            if ($env:SKILLSYNC_SOURCE) { Copy-Item (Join-Path $env:SKILLSYNC_SOURCE $name) "$temp\$name" }
            else { Invoke-WebRequest -UseBasicParsing "$release/$name" -OutFile "$temp\$name" }
        }
        $sums = Get-Content "$temp\SHA256SUMS"
        foreach ($name in $files) {
            $hash = (Get-FileHash "$temp\$name" -Algorithm SHA256).Hash
            if (-not ($sums -match "^$hash\s+\*?$([regex]::Escape($name))$")) { throw "$name : empreinte incorrecte, rien n'a été changé." }
        }

        # On garde l'intervalle de la tâche existante.
        $interval = $null
        if (-not $env:SKILLSYNC_NO_TASK) {
            $task = Get-ScheduledTask -TaskName SkillSync -ErrorAction SilentlyContinue
            $every = if ($task) { $task.Triggers[0].Repetition.Interval }
            if ($every) { $interval = [int][Xml.XmlConvert]::ToTimeSpan($every).TotalMinutes }
        }

        $bin = Join-Path $dir 'bin'
        New-Item -ItemType Directory -Force $bin | Out-Null
        foreach ($name in $files) { Copy-Item "$temp\$name" "$bin\$name" -Force }

        $options = @('--home', $dir, 'init')
        if ($repo) { $options += '--repo', $repo }
        if ($mode) { $options += '--mode', $mode }
        if ($interval -ge 1 -and $interval -le 59) { $options += '--interval', "$interval" }
        if ($env:SKILLSYNC_GH_USER) { $options += '--gh-user', $env:SKILLSYNC_GH_USER }
        if ($env:SKILLSYNC_NO_TASK) { $options += '--no-task' }
        $ErrorActionPreference = 'Continue'  # le journal passe par stderr
        & "$bin\skillsync.exe" @options
        $code = $LASTEXITCODE
        $ErrorActionPreference = 'Stop'
        if ($code -ne 0) { throw "La version Rust n'a pas démarré ; la version Python reste en place." }

        # La tâche planifiée vise désormais Rust : la version Python peut partir.
        Remove-Item "$dir\skillsync.py" -Force -ErrorAction SilentlyContinue
        Remove-Item "$dir\__pycache__" -Recurse -Force -ErrorAction SilentlyContinue

        if (-not $env:SKILLSYNC_HOME) {
            $user = [Environment]::GetEnvironmentVariable('Path', 'User')
            if (($user -split ';') -notcontains $bin) {
                [Environment]::SetEnvironmentVariable('Path', (@($user, $bin) | Where-Object { $_ }) -join ';', 'User')
                $env:Path += ";$bin"
            }
        }
        Write-Host "SkillSync (Rust) est en place. Synchroniser tout de suite : skillsync now" -ForegroundColor Green
    } catch {
        Write-Host "SkillSync : $($_.Exception.Message)" -ForegroundColor Red
        $global:LASTEXITCODE = 1
    } finally {
        Remove-Item $temp -Recurse -Force -ErrorAction SilentlyContinue
    }
}
