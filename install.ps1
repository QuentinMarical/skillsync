# SkillSync : installation sous Windows. Installe aussi les prérequis manquants (Python, Git, GitHub CLI).
#   irm https://raw.githubusercontent.com/QuentinMarical/skillsync/main/install.ps1 | iex
# Options, via variables d'environnement : SKILLSYNC_REPO, SKILLSYNC_MODE (both|push|pull), SKILLSYNC_GH_USER,
# SKILLSYNC_CHECK_ONLY=1 (vérifie et installe les prérequis, sans configurer SkillSync)
& {
    $ErrorActionPreference = 'Stop'

    # winget modifie le PATH du registre, pas celui de la fenêtre déjà ouverte.
    function Update-SessionPath {
        $all = @($env:Path, [Environment]::GetEnvironmentVariable('Path', 'Machine'),
                 [Environment]::GetEnvironmentVariable('Path', 'User')) -join ';'
        $env:Path = ($all -split ';' | Where-Object { $_ } | Select-Object -Unique) -join ';'
    }

    # Une commande native qui écrit sur stderr ne doit pas interrompre le script (PowerShell 5.1).
    function Test-Native([string]$Command, [string[]]$Arguments) {
        $ErrorActionPreference = 'Continue'
        try { & $Command @Arguments *> $null } catch { return $false }
        return $LASTEXITCODE -eq 0
    }

    # Retourne un Python 3.9+ qui marche vraiment : le raccourci du Microsoft Store ne compte pas.
    function Find-Python {
        $candidates = @()
        foreach ($name in 'python', 'py', 'python3') {
            $found = Get-Command $name -ErrorAction SilentlyContinue
            if ($found) { $candidates += $found.Source }
        }
        foreach ($pattern in "$env:LOCALAPPDATA\Programs\Python\Python3*\python.exe",
                             "$env:ProgramFiles\Python3*\python.exe") {
            $candidates += @(Get-Item $pattern -ErrorAction SilentlyContinue | ForEach-Object FullName)
        }
        foreach ($candidate in $candidates) {
            if (Test-Native $candidate @('-c', 'import sys; sys.exit(sys.version_info < (3, 9))')) {
                return $candidate
            }
        }
    }

    function Install-Package([string]$Id, [string]$Label) {
        if (-not (Get-Command winget -ErrorAction SilentlyContinue)) {
            throw "$Label est absent et winget aussi. Installez « Programme d'installation d'application » depuis le Microsoft Store, ou installez $Label à la main, puis relancez."
        }
        Write-Host "Installation de $Label..." -ForegroundColor Cyan
        $ErrorActionPreference = 'Continue'
        winget install --id $Id --exact --source winget --silent --accept-package-agreements --accept-source-agreements | Out-Host
        Update-SessionPath
    }

    try {
        Update-SessionPath

        if (-not (Get-Command git -ErrorAction SilentlyContinue)) {
            Install-Package 'Git.Git' 'Git'
            if (-not (Get-Command git -ErrorAction SilentlyContinue)) { throw "Git reste introuvable. Fermez PowerShell, rouvrez-le et relancez la commande." }
        }
        $python = Find-Python
        if (-not $python) {
            Install-Package 'Python.Python.3.13' 'Python'
            $python = Find-Python
            if (-not $python) { throw "Python reste introuvable. Fermez PowerShell, rouvrez-le et relancez la commande." }
        }
        $repo = $env:SKILLSYNC_REPO
        $needsGitHub = -not $repo -or $repo -notmatch '://|^git@' -or $repo -match 'github\.com'
        if ($needsGitHub) {
            if (-not (Get-Command gh -ErrorAction SilentlyContinue)) {
                Install-Package 'GitHub.cli' 'GitHub CLI'
                if (-not (Get-Command gh -ErrorAction SilentlyContinue)) { throw "GitHub CLI reste introuvable. Fermez PowerShell, rouvrez-le et relancez la commande." }
            }
            if (-not (Test-Native 'gh' @('auth', 'status', '--hostname', 'github.com'))) {
                Write-Host "Connexion à GitHub : suivez les instructions, c'est la seule étape manuelle." -ForegroundColor Cyan
                $ErrorActionPreference = 'Continue'
                gh auth login --hostname github.com --git-protocol https --web
                $ErrorActionPreference = 'Stop'
                if (-not (Test-Native 'gh' @('auth', 'status', '--hostname', 'github.com'))) { throw "Connexion GitHub non terminée. Relancez la commande." }
            }
        }
        if ($env:SKILLSYNC_CHECK_ONLY) {
            Write-Host "Prérequis en place (Python : $python)." -ForegroundColor Green
            return
        }

        $dir = Join-Path $HOME '.skillsync'
        New-Item -ItemType Directory -Force $dir | Out-Null
        $script = Join-Path $dir 'skillsync.py'
        [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
        Invoke-WebRequest -UseBasicParsing 'https://raw.githubusercontent.com/QuentinMarical/skillsync/main/skillsync.py' -OutFile $script

        $options = @('init')
        if ($repo)                  { $options += '--repo', $repo }
        if ($env:SKILLSYNC_MODE)    { $options += '--mode', $env:SKILLSYNC_MODE }
        if ($env:SKILLSYNC_GH_USER) { $options += '--gh-user', $env:SKILLSYNC_GH_USER }
        $ErrorActionPreference = 'Continue'  # le journal de SkillSync passe par stderr
        & $python $script @options
        if ($LASTEXITCODE -ne 0) { throw "L'initialisation a échoué, voir le message ci-dessus." }
    } catch {
        Write-Host "SkillSync : $($_.Exception.Message)" -ForegroundColor Red
        $global:LASTEXITCODE = 1
    }
}
