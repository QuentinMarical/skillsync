# Signe les exécutables avec le certificat autosigné « SkillSync » (200 ans), créé au besoin.
# La clé privée reste dans le magasin Windows de ce compte ; rien n'est exporté.
#   powershell -File scripts\sign.ps1 target\release\skillsync.exe ...
param([Parameter(Mandatory, ValueFromRemainingArguments)][string[]]$Files)
$ErrorActionPreference = 'Stop'
$subject = 'CN=SkillSync, O=QuentinMarical, L=Rouen, C=FR'
$cert = Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert | Where-Object Subject -eq $subject | Select-Object -First 1
if (-not $cert) {
    $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject $subject -CertStoreLocation Cert:\CurrentUser\My `
        -KeyAlgorithm RSA -KeyLength 3072 -HashAlgorithm SHA256 -NotAfter (Get-Date).AddYears(200)
    Write-Host "Certificat créé, valable jusqu'au $($cert.NotAfter.ToString('dd/MM/yyyy'))."
}
foreach ($file in $Files) {
    $signed = Set-AuthenticodeSignature -FilePath $file -Certificate $cert -HashAlgorithm SHA256
    if ($signed.SignerCertificate.Thumbprint -ne $cert.Thumbprint) { throw "signature impossible : $file ($($signed.StatusMessage))" }
    Write-Host "signé : $file"
}
Write-Host "Empreinte du certificat : $($cert.Thumbprint)"
