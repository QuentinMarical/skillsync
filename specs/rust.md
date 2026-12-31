# SkillSync en Rust

Référence du comportement : `skillsync.py` 1.2.0 et `tests/test_skillsync.py`.

## Objectif
Un exécutable sans Python, puis une fenêtre avec icône, déclenchement immédiat et partage par ligne `npx`.

## Découpage
- `crates/core` : synchronisation, restauration, dépôt, planification. Aucun affichage : le dossier de travail est passé en paramètre.
- `crates/cli` : `skillsync` (console) et `skillsyncw` (sans console, pour la tâche planifiée).

## Compatibilité obligatoire avec Python
Un PC en Python et un PC en Rust partagent le même dépôt.
- Empreinte d'un skill : SHA-256 des lignes `chemin\0sha256(contenu)\n`, triées par chemin.
- Lien : `link:<racine>/<skill>`, enregistré dans `links/<racine>.json`.
- Lockfile : empreinte du JSON tel que `json.dumps(entrée, sort_keys=True)` l'écrit, sans `installedAt` ni `updatedAt`.
- `config.json`, `state.json`, `sync.lock` : mêmes noms, mêmes champs.

## Lots
1. Cœur et commandes. 2. Fenêtre (Tauri). 3. Partage. 4. Binaires publiés, installateurs, retrait de Python.
