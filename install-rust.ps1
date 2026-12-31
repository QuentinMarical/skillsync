# SkillSync sous Windows : installe l'application (fenêtre et icône) et retire la version Python.
#   irm https://raw.githubusercontent.com/QuentinMarical/skillsync/main/install-rust.ps1 | iex
# La configuration, l'état, le dépôt et les sauvegardes sont gardés. Python lui-même n'est pas désinstallé.
# Options : SKILLSYNC_REPO, SKILLSYNC_MODE (both|push|pull), SKILLSYNC_GH_USER.
# Pour les tests : SKILLSYNC_HOME, SKILLSYNC_SOURCE (dossier au lieu du téléchargement), SKILLSYNC_NO_TASK.
& {
    $ErrorActionPreference = 'Stop'
    Set-StrictMode -Off  # une session stricte ne doit pas faire échouer les lectures d'un $config absent
    $release = 'https://github.com/QuentinMarical/skillsync/releases/download/v2.1.0'
    # Certificat autosigné qui signe les exécutables publiés (valable jusqu'en 2226).
    $signer = 'EE370FAD18D6F52EE8C244762278146561D5D631'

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
        $files = 'skillsync.exe', 'skillsyncw.exe', 'skillsync-app.exe'
        [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
        foreach ($name in $files + 'SHA256SUMS') {
            if ($env:SKILLSYNC_SOURCE) { Copy-Item (Join-Path $env:SKILLSYNC_SOURCE $name) "$temp\$name" }
            else { Invoke-WebRequest -UseBasicParsing "$release/$name" -OutFile "$temp\$name" }
        }
        $sums = Get-Content "$temp\SHA256SUMS"
        foreach ($name in $files) {
            $hash = (Get-FileHash "$temp\$name" -Algorithm SHA256).Hash
            if (-not ($sums -match "^$hash\s+\*?$([regex]::Escape($name))$")) { throw "$name : empreinte incorrecte, rien n'a été changé." }
            $signature = Get-AuthenticodeSignature "$temp\$name"
            if ($signature.Status -eq 'HashMismatch' -or $signature.SignerCertificate.Thumbprint -ne $signer) {
                throw "$name : signature incorrecte, rien n'a été changé."
            }
        }

        # La fenêtre s'appuie sur WebView2, présent d'origine sous Windows 11.
        $webview = 'Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
        if (-not (Test-Path "HKLM:\SOFTWARE\WOW6432Node\$webview", "HKLM:\SOFTWARE\$webview", "HKCU:\Software\$webview" | Where-Object { $_ })) {
            $ErrorActionPreference = 'Continue'
            winget install --id Microsoft.EdgeWebView2Runtime --exact --source winget --silent --accept-package-agreements --accept-source-agreements | Out-Host
            $ErrorActionPreference = 'Stop'
        }

        # On garde l'intervalle déjà réglé.
        $interval = $config.interval
        if (-not $env:SKILLSYNC_NO_TASK) {
            $task = Get-ScheduledTask -TaskName SkillSync -ErrorAction SilentlyContinue
            $every = if ($task) { $task.Triggers[0].Repetition.Interval }
            if ($every) { $interval = [int][Xml.XmlConvert]::ToTimeSpan($every).TotalMinutes }
        }

        $bin = Join-Path $dir 'bin'
        New-Item -ItemType Directory -Force $bin | Out-Null
        # L'application ouverte verrouille son exécutable.
        Get-Process skillsync-app -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq "$bin\skillsync-app.exe" } |
            ForEach-Object { $_ | Stop-Process -Force; $_.WaitForExit(5000) | Out-Null }
        # Une synchro en cours verrouille le sien : on la laisse finir avant de remplacer quoi que ce soit.
        foreach ($process in @(Get-Process skillsync, skillsyncw -ErrorAction SilentlyContinue | Where-Object { $_.Path -and $_.Path.StartsWith("$bin\") })) {
            if (-not $process.WaitForExit(300000)) { throw "Une synchronisation est en cours. Relancez la commande dans quelques minutes." }
        }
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
            # Menu Démarrer, et icône près de l'horloge à chaque ouverture de session.
            $shell = New-Object -ComObject WScript.Shell
            foreach ($entry in @{ Folder = 'Programs'; Arguments = '' }, @{ Folder = 'Startup'; Arguments = '--hidden' }) {
                $link = $shell.CreateShortcut((Join-Path ([Environment]::GetFolderPath($entry.Folder)) 'SkillSync.lnk'))
                $link.TargetPath = "$bin\skillsync-app.exe"
                $link.Arguments = $entry.Arguments
                $link.WorkingDirectory = $bin
                $link.Save()
            }
            Start-Process "$bin\skillsync-app.exe"
        }
        Write-Host "SkillSync est en place (icône près de l'horloge). Synchroniser tout de suite : skillsync now" -ForegroundColor Green
    } catch {
        Write-Host "SkillSync : $($_.Exception.Message)" -ForegroundColor Red
        $global:LASTEXITCODE = 1
    } finally {
        Remove-Item $temp -Recurse -Force -ErrorAction SilentlyContinue
    }
}
