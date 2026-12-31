# Passation Python -> Rust dans un profil temporaire, sans tâche planifiée ni téléchargement.
#   cargo build --release ; powershell -File tests\migration.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$base = Join-Path ([IO.Path]::GetTempPath()) ("skillsync-mig-" + [Guid]::NewGuid())
New-Item -ItemType Directory -Force "$base\profil\.claude\skills\demo", "$base\dist" | Out-Null
Set-Content "$base\profil\.claude\skills\demo\SKILL.md" 'v1'
git init -q --bare -b main "$base\remote.git"
$env:USERPROFILE = "$base\profil"
$env:SKILLSYNC_HOME = "$base\profil\.skillsync"
$env:SKILLSYNC_NO_TASK = '1'
function Assert($ok, $what) { if (-not $ok) { throw "ÉCHEC : $what" } else { Write-Host "ok : $what" } }

$ErrorActionPreference = 'Continue'
python -B "$root\skillsync.py" init --repo "$base\remote.git" --mode push --no-task
$ErrorActionPreference = 'Stop'
Copy-Item "$root\skillsync.py" $env:SKILLSYNC_HOME
$state = Get-Content "$env:SKILLSYNC_HOME\state.json" -Raw

foreach ($n in 'skillsync.exe', 'skillsyncw.exe') { Copy-Item "$root\target\release\$n" "$base\dist" }
$env:SKILLSYNC_SOURCE = "$base\dist"
Set-Content "$base\dist\SHA256SUMS" 'faux'
Invoke-Expression (Get-Content "$root\install-rust.ps1" -Raw -Encoding UTF8)
Assert (Test-Path "$env:SKILLSYNC_HOME\skillsync.py") "une empreinte fausse ne change rien"
Assert (-not (Test-Path "$env:SKILLSYNC_HOME\bin\skillsync.exe")) "rien n'est installé sans empreinte valide"

Get-ChildItem "$base\dist\*.exe" | ForEach-Object { "$((Get-FileHash $_).Hash.ToLower())  $($_.Name)" } | Set-Content "$base\dist\SHA256SUMS"
Invoke-Expression (Get-Content "$root\install-rust.ps1" -Raw -Encoding UTF8)
Assert (-not (Test-Path "$env:SKILLSYNC_HOME\skillsync.py")) "le script Python est retiré"
Assert (Test-Path "$env:SKILLSYNC_HOME\bin\skillsync.exe") "l'exécutable Rust est installé"
$config = Get-Content "$env:SKILLSYNC_HOME\config.json" -Raw | ConvertFrom-Json
Assert ($config.mode -eq 'push') "le mode est conservé"
Assert ((Get-Content "$env:SKILLSYNC_HOME\state.json" -Raw).Replace("`r","") -eq $state.Replace("`r","")) "l'état est conservé"
Assert (-not (Test-Path "$env:SKILLSYNC_HOME\backups")) "aucun conflit"
Remove-Item $base -Recurse -Force -ErrorAction SilentlyContinue
