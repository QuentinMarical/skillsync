<div align="center">

<img src="assets/banner.svg" alt="SkillSync : vos skills sur tous vos PC" width="100%">

<br>

[![tests](https://github.com/QuentinMarical/skillsync/actions/workflows/tests.yml/badge.svg)](https://github.com/QuentinMarical/skillsync/actions/workflows/tests.yml)
![Python 3.9+](https://img.shields.io/badge/Python-3.9%2B-3776AB?logo=python&logoColor=white)
![Zéro dépendance](https://img.shields.io/badge/d%C3%A9pendances-0-success)
![Windows · Linux · macOS](https://img.shields.io/badge/Windows%20%C2%B7%20Linux%20%C2%B7%20macOS-supported-informational)
[![Licence MIT](https://img.shields.io/badge/licence-MIT-yellow)](LICENSE)

**Installation, mises à jour et désinstallations de skills, propagées toutes seules d'un PC à l'autre.**

[Démarrage](#-démarrage-en-2-minutes) ·
[Fonctionnement](#%EF%B8%8F-comment-ça-marche) ·
[Commandes](#-commandes) ·
[Sécurité](#-sécurité) ·
[FAQ](#-faq)

</div>

---

## 🦀 Application Windows (fenêtre et icône)

Écrite en Rust, elle remplace la version Python sans rien perdre : configuration, état, dépôt et sauvegardes sont gardés. Git et GitHub CLI restent nécessaires, plus Python.

```powershell
irm https://raw.githubusercontent.com/QuentinMarical/skillsync/main/install-rust.ps1 | iex
```

- Une icône près de l'horloge ouvre la fenêtre : prochain passage, « Synchroniser maintenant », connexion GitHub, restauration, réglages.
- **Partager** : cochez des skills, obtenez les lignes `npx skills add …` à coller. Un skill sans source publique n'est publié (dépôt public `skills-partage`) qu'après confirmation.
- En terminal : `skillsync now`, `status`, `restore`, `share <noms>`, `uninstall`.

Les exécutables sont signés avec un certificat autosigné (valable jusqu'en 2226) que l'installateur vérifie ; Windows ne le reconnaît pas comme éditeur de confiance. Linux et macOS restent sur la version Python.

## 🤔 Le problème

Vous installez un skill génial sur le PC du bureau. Le soir, sur le portable : il n'y est pas. Trois semaines plus tard, les deux machines ont chacune leur collection, leurs versions, et un skill supprimé ici traîne encore là-bas.

**SkillSync règle ça** : un dépôt Git privé sert de point de rendez-vous, une tâche planifiée fait le reste.

| Sur le PC A, vous… | Sur le PC B, sans rien faire… |
|---|---|
| ➕ installez un skill | il apparaît |
| 🔄 le mettez à jour | il est mis à jour |
| 🗑️ le désinstallez | il disparaît |

Et ça marche aussi de B vers A, et avec autant de PC que vous voulez.

## 🚀 Démarrage en 2 minutes

**Aucun prérequis à préparer** : l'installateur ajoute lui-même [Git](https://git-scm.com), [Python](https://www.python.org) et [GitHub CLI](https://cli.github.com) s'ils manquent, puis ouvre la connexion à GitHub. Cette connexion est la seule étape manuelle.

Il passe par `winget` sous Windows (et accepte pour vous les conditions des paquets), par `apt`, `dnf`, `pacman` ou `brew` ailleurs. Windows peut demander une confirmation d'administrateur, et Linux votre mot de passe `sudo`.

### 1. Sur le PC A (celui qui a déjà vos skills)

**Windows** (PowerShell) :

```powershell
irm https://raw.githubusercontent.com/QuentinMarical/skillsync/main/install.ps1 | iex
```

**Linux / macOS** :

```sh
curl -fsSL https://raw.githubusercontent.com/QuentinMarical/skillsync/main/install.sh | sh
```

SkillSync crée le dépôt **privé** `skillsync-data` sur votre compte, y envoie vos skills et planifie la synchro tous les quarts d'heure à heure fixe : 15h00, 15h15, 15h30, 15h45…

### 2. Sur le PC B

La même commande. Vos skills arrivent. C'est fini. ✨

## ⚙️ Comment ça marche

```mermaid
flowchart LR
    A["💻 PC A<br/>~/.claude/skills"] <-->|toutes les 15 min| R[("🔒 skillsync-data<br/>dépôt privé")]
    R <-->|toutes les 15 min| B["💻 PC B<br/>~/.claude/skills"]
    R <-->|toutes les 15 min| C["🖥️ PC C…"]
```

À chaque passage, SkillSync compare **trois** versions de chaque skill : la vôtre, celle du dépôt, et celle de la dernière synchro. C'est ce qui lui permet de distinguer « pas encore installé ici » de « désinstallé ici ».

| Depuis la dernière synchro | Résultat |
|---|---|
| Changé sur ce PC seulement | ⬆️ envoyé |
| Changé dans le dépôt seulement | ⬇️ reçu |
| Modifié des deux côtés | ⚔️ le dépôt gagne, votre version part dans `backups/` |
| Modifié d'un côté, supprimé de l'autre | 🛟 la modification gagne |
| Rien | 😴 rien |

```mermaid
sequenceDiagram
    participant PC
    participant Depot as Dépôt privé
    PC->>Depot: git fetch
    PC->>PC: comparaison à trois voies
    PC->>Depot: git push (mes changements)
    Note over PC,Depot: push refusé ? On recommence, rien n'a été touché.
    PC->>PC: sauvegarde puis application des changements reçus
```

### Ce qui est synchronisé

| Élément | Emplacement |
|---|---|
| Skills Claude Code | `~/.claude/skills` |
| Skills universels (`npx skills`) | `~/.agents/skills` |
| Skills Codex | `~/.codex/skills` |
| Registre de `npx skills` | `~/.agents/.skill-lock.json` |

Les **mises à jour** suivent quel que soit le moyen employé (`npx skills update`, `git pull`, édition à la main) : SkillSync compare le contenu des fichiers.

## 🎛️ Modes

| Mode | Pour qui | Envoie | Reçoit |
|---|---|:---:|:---:|
| `both` *(défaut)* | tous vos PC à égalité | ✅ | ✅ |
| `push` | un PC « source » | ✅ | ❌ |
| `pull` | un PC « receveur » | ❌ | ✅ |

Pour un sens unique strict **A → B** :

```powershell
$env:SKILLSYNC_MODE='push'; irm https://raw.githubusercontent.com/QuentinMarical/skillsync/main/install.ps1 | iex   # sur A
```

```powershell
$env:SKILLSYNC_MODE='pull'; irm https://raw.githubusercontent.com/QuentinMarical/skillsync/main/install.ps1 | iex   # sur B
```

En mode `pull`, les skills propres au PC B sont conservés ; ceux qui viennent de A sont remis à l'identique si vous les modifiez (avec sauvegarde).

## 🧰 Commandes

Le programme est installé dans `~/.skillsync/skillsync.py`.

| Commande | Effet |
|---|---|
| `python ~/.skillsync/skillsync.py status` | montre ce qui serait synchronisé, sans rien changer |
| `python ~/.skillsync/skillsync.py sync` | synchronise tout de suite |
| `python ~/.skillsync/skillsync.py sync --allow-mass-delete` | confirme une grosse désinstallation |
| `python ~/.skillsync/skillsync.py init --mode pull` | change le mode |
| `python ~/.skillsync/skillsync.py init --interval 5` | change la fréquence (1 à 59 min) |
| `python ~/.skillsync/skillsync.py restore` | liste les skills supprimés encore récupérables |
| `python ~/.skillsync/skillsync.py restore nom-du-skill` | le réinstalle depuis le dépôt, puis partout |
| `python ~/.skillsync/skillsync.py uninstall` | arrête la synchro, garde les skills |

**Plusieurs comptes GitHub sur le même PC ?** Ajoutez `--gh-user VotreCompte` (ou `$env:SKILLSYNC_GH_USER`).

<details>
<summary><b>Configuration avancée</b> (<code>~/.skillsync/config.json</code>)</summary>

```json
{
  "repo": "https://github.com/vous/skillsync-data.git",
  "mode": "both",
  "roots": {
    "claude": "~/.claude/skills",
    "agents": "~/.agents/skills",
    "codex": "~/.codex/skills",
    "mes-agents": "~/un/autre/dossier"
  },
  "lockfile": "~/.agents/.skill-lock.json"
}
```

Chaque entrée de `roots` est un dossier dont les sous-dossiers sont synchronisés. Utilisez les mêmes noms sur tous les PC. N'importe quel dépôt Git privé convient (`--repo <url>`), GitHub n'est pas obligatoire.

</details>

## 🛡️ Filets de sécurité

- 🧯 **Sauvegarde avant tout écrasement ou suppression** dans `~/.skillsync/backups/` (30 jours).
- 🚨 **Anti-catastrophe** : plus de 5 suppressions touchant plus de la moitié d'un dossier, et rien ne se passe sans votre confirmation.
- 📂 **Dossier de skills disparu** (disque débranché, réinstallation) : ignoré, jamais interprété comme « tout désinstaller ».
- 🔗 **Lien cassé** : laissé tranquille.
- 🔒 **Dépôt public refusé** par `init`.

## 🔐 Sécurité

Un skill, ce sont des instructions et parfois des scripts que votre agent exécute. **Toute personne qui peut écrire dans votre dépôt de données peut donc agir sur vos PC.** Gardez-le privé, activez la double authentification sur GitHub et n'y invitez personne en écriture à la légère.

Ne quittent **jamais** votre machine : `.env`, `.env.*` (sauf `.example`, `.sample`, `.template`), `*.pem`, `*.key`, `node_modules/`, `.venv/`, `__pycache__/`, `.git/`. Ce filtre porte sur les noms de fichiers : un jeton écrit en dur dans un `SKILL.md` serait bien envoyé.

## ❓ FAQ

<details>
<summary><b>L'installation échoue, que faire ?</b></summary>

Relancez la même commande : elle reprend où elle en était. Si un programme « reste introuvable » juste après son installation, fermez puis rouvrez le terminal. Sans `winget`, installez « Programme d'installation d'application » depuis le Microsoft Store.

</details>

<details>
<summary><b>Et les plugins Claude ?</b></summary>

Ils ne sont pas synchronisés. SkillSync s'occupe des skills posés dans des dossiers. Les plugins ont leur propre mécanisme d'installation.

</details>

<details>
<summary><b><code>npx skills</code> crée des liens entre <code>~/.claude/skills</code> et <code>~/.agents/skills</code>, sont-ils conservés ?</b></summary>

Oui. Un lien qui vise un skill d'un autre dossier synchronisé est recréé comme lien sur les autres PC (jonction sous Windows, lien symbolique ailleurs) : une mise à jour se voit des deux côtés. Mettez à jour SkillSync sur **tous** vos PC (relancez la commande d'installation) : la version 1.0 ne comprend pas ces liens et les retirerait.

</details>

<details>
<summary><b>Un skill est un lien symbolique vers un projet, que se passe-t-il ?</b></summary>

Son contenu est envoyé ; les autres PC reçoivent un vrai dossier. Si une modification revient d'ailleurs, elle est écrite dans le dossier visé par le lien (après sauvegarde). Une désinstallation retire seulement le lien.

</details>

<details>
<summary><b>Un skill a besoin de <code>npm install</code> ?</b></summary>

Les dépendances ne voyagent pas : installez-les sur chaque PC. Elles sont préservées lors des mises à jour.

</details>

<details>
<summary><b>Où voir ce qui s'est passé ?</b></summary>

Dans `~/.skillsync/skillsync.log`. Et l'historique du dépôt de données dit quel PC a changé quoi.

</details>

<details>
<summary><b>Comment récupérer un skill supprimé par erreur ?</b></summary>

Lancez `restore nom-du-skill` : il revient depuis l'historique du dépôt de données, même s'il a disparu d'Internet, puis se resynchronise partout. `restore` sans nom donne la liste.

L'entrée `npx skills` n'est volontairement pas restaurée : le skill récupéré devient une copie autonome, qu'aucune mise à jour venue de sa source ne viendra retirer.

</details>

<details>
<summary><b>La synchro est-elle instantanée ?</b></summary>

Non. Chaque PC passe à heure fixe (h00, h15, h30, h45). Comme ils passent en même temps, un changement envoyé à 15h00 est généralement reçu par les autres à 15h15 : comptez jusqu'à 30 minutes. Les PC doivent être allumés et connectés ; un passage manqué est rattrapé sous Windows, pas avec `cron`. `sync` force le passage.

</details>

## 🧪 Développement

```sh
python -m unittest discover -s tests -v
```

Les tests simulent deux PC et un dépôt Git local : installation, mise à jour, désinstallation, conflits, garde-fous. Tout le programme tient dans [`skillsync.py`](skillsync.py), sans dépendance.

---

<div align="center">

Fait pour ne plus jamais se demander « il est sur quel PC, déjà, ce skill ? »

[MIT](LICENSE) © Quentin Marical

</div>
