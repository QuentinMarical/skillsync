# SkillSync : installation sous Windows.
#   irm https://raw.githubusercontent.com/QuentinMarical/skillsync/main/install.ps1 | iex
# Options, via variables d'environnement : SKILLSYNC_REPO, SKILLSYNC_MODE (both|push|pull), SKILLSYNC_GH_USER
$ErrorActionPreference = 'Stop'

if (-not (Get-Command git -ErrorAction SilentlyContinue)) {
    throw "Git est requis : winget install Git.Git"
}
$python = $null
foreach ($candidate in 'python', 'py', 'python3') {
    if (Get-Command $candidate -ErrorAction SilentlyContinue) {
        try { & $candidate -c "import sys; sys.exit(sys.version_info < (3, 9))" 2>$null } catch { continue }
        if ($LASTEXITCODE -eq 0) { $python = $candidate; break }
    }
}
if (-not $python) { throw "Python 3.9+ est requis : winget install Python.Python.3.13" }

$dir = Join-Path $HOME '.skillsync'
New-Item -ItemType Directory -Force $dir | Out-Null
$script = Join-Path $dir 'skillsync.py'
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
Invoke-WebRequest -UseBasicParsing 'https://raw.githubusercontent.com/QuentinMarical/skillsync/main/skillsync.py' -OutFile $script

$options = @('init')
if ($env:SKILLSYNC_REPO)    { $options += '--repo', $env:SKILLSYNC_REPO }
if ($env:SKILLSYNC_MODE)    { $options += '--mode', $env:SKILLSYNC_MODE }
if ($env:SKILLSYNC_GH_USER) { $options += '--gh-user', $env:SKILLSYNC_GH_USER }
& $python $script @options
if ($LASTEXITCODE -ne 0) { throw "L'initialisation a échoué, voir le message ci-dessus." }
