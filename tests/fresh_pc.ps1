# Simule un PC neuf : rien n'est installé tant que le faux winget ne l'a pas « installé ».
# N'installe rien et ne configure rien (SKILLSYNC_CHECK_ONLY).
$ErrorActionPreference = 'Stop'
$installer = Join-Path $PSScriptRoot '..\install.ps1'
$empty = Join-Path ([IO.Path]::GetTempPath()) ([Guid]::NewGuid())
New-Item -ItemType Directory $empty | Out-Null
$env:LOCALAPPDATA = $empty; $env:ProgramFiles = $empty
$env:SKILLSYNC_CHECK_ONLY = '1'; $env:SKILLSYNC_REPO = ''
$global:installed = @{}; $global:loggedIn = $false; $global:winget = $true

function global:Get-Command {
    param($Name, $ErrorAction)
    if ($Name -eq 'winget') { if ($global:winget) { return @{ Source = 'winget' } } else { return } }
    if ($global:installed[$Name]) { return @{ Source = "fake-$Name" } }
}
function global:winget {
    $id = $args[$args.IndexOf('--id') + 1]
    $name = @{ 'Git.Git' = 'git'; 'Python.Python.3.13' = 'python'; 'GitHub.cli' = 'gh' }[$id]
    $global:installed[$name] = $true
}
function global:fake-python { $global:LASTEXITCODE = 0 }
function global:gh {
    if ($args[1] -eq 'login') { $global:loggedIn = $true }
    $global:LASTEXITCODE = [int](-not $global:loggedIn)
}
function Assert($condition, $message) { if (-not $condition) { Write-Host "ECHEC : $message"; exit 1 } }

$text = Get-Content $installer -Raw -Encoding UTF8
$output = Invoke-Expression $text 6>&1 | Out-String
Write-Host $output
Assert ($global:installed.Count -eq 3) 'les trois prérequis doivent être installés'
Assert $global:loggedIn 'la connexion GitHub doit être lancée'
Assert ($output -match 'en place') 'le script doit aller au bout'

$global:installed = @{}; $global:winget = $false
$output = Invoke-Expression $text 6>&1 | Out-String
Write-Host $output
Assert ($output -match 'winget aussi') 'sans winget, le message doit expliquer quoi faire'
Write-Host 'OK : PC neuf simulé'
exit 0
