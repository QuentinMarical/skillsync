#!/usr/bin/env python3
"""SkillSync : synchronise les skills d'agents IA entre plusieurs PC via un dépôt Git privé.

Un seul fichier, bibliothèque standard uniquement. Python 3.9+ et git requis.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import logging
import os
import shutil
import socket
import subprocess
import sys
import time
from contextlib import contextmanager
from logging.handlers import RotatingFileHandler
from pathlib import Path

__version__ = "1.2.0"

DEFAULT_ROOTS = {
    "claude": "~/.claude/skills",
    "agents": "~/.agents/skills",
    "codex": "~/.codex/skills",
}
DEFAULT_LOCKFILE = "~/.agents/.skill-lock.json"
# Jamais envoyés, jamais effacés : caches, dépendances et secrets restent sur leur machine.
IGNORED_DIRS = {".git", "node_modules", "__pycache__", ".venv", "venv"}
IGNORED_FILES = {".DS_Store", "Thumbs.db", "desktop.ini", ".env"}
IGNORED_SUFFIXES = (".pyc", ".pyo", ".pem", ".key")
SHARED_ENV_FILES = {".env.example", ".env.sample", ".env.template"}
MODES = ("both", "push", "pull")
TASK_NAME = "SkillSync"
NO_WINDOW = getattr(subprocess, "CREATE_NO_WINDOW", 0)

LINK = "link:"  # empreinte d'un lien entre racines : "link:<racine>/<skill>"

log = logging.getLogger("skillsync")


class SyncError(Exception):
    pass


# --------------------------------------------------------------------------- chemins

def home_dir() -> Path:
    return Path(os.environ.get("SKILLSYNC_HOME") or Path.home() / ".skillsync")


def expand(path: str) -> Path:
    return Path(os.path.expandvars(os.path.expanduser(path)))


def long_path(path: Path) -> str:
    """Contourne la limite de 260 caractères de Windows."""
    text = os.path.abspath(path)
    if os.name == "nt" and not text.startswith("\\\\"):
        return "\\\\?\\" + text
    return text


def safe_name(name: str) -> bool:
    """Un nom venu du dépôt ne doit désigner qu'un élément à l'intérieur de sa racine."""
    windows = os.name == "nt" and (":" in name or name.endswith((".", " ")))
    return bool(name) and not name.startswith(".") and "/" not in name \
        and "\\" not in name and not windows


def read_json(path: Path, default):
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError:
        return default


def write_json(path: Path, data) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(path.name + ".tmp")
    tmp.write_text(json.dumps(data, indent=2, ensure_ascii=False, sort_keys=True) + "\n",
                   encoding="utf-8")
    os.replace(tmp, path)


# --------------------------------------------------------------------------- fichiers

def ignored_file(name: str) -> bool:
    if name in SHARED_ENV_FILES:
        return False
    return name in IGNORED_FILES or name.startswith(".env.") or name.endswith(IGNORED_SUFFIXES)


def skill_files(skill: Path) -> dict[str, str]:
    """{chemin relatif : chemin absolu} des fichiers synchronisables d'un skill."""
    base = long_path(skill)
    found = {}

    def fail(error):
        raise error

    for current, dirs, files in os.walk(base, onerror=fail):
        dirs[:] = [d for d in dirs if d not in IGNORED_DIRS]
        for name in files:
            if not ignored_file(name):
                full = os.path.join(current, name)
                found[os.path.relpath(full, base).replace(os.sep, "/")] = full
    return found


def digest(skill: Path) -> str | None:
    files = skill_files(skill)
    if not files:
        return None
    total = hashlib.sha256()
    for rel in sorted(files):
        with open(files[rel], "rb") as handle:
            content = hashlib.sha256(handle.read()).hexdigest()
        total.update(f"{rel}\0{content}\n".encode("utf-8"))
    return total.hexdigest()


def scan(root: Path, roots: dict[str, Path] | None = None) -> tuple[dict[str, str], set[str]]:
    """Retourne ({skill : empreinte}, {skills illisibles à ne surtout pas toucher})."""
    skills, unreadable = {}, set()
    if not root.is_dir():
        return skills, unreadable
    for entry in sorted(root.iterdir()):
        if entry.name.startswith("."):
            continue
        try:
            if not entry.is_dir():
                if entry.is_symlink() or not entry.exists():
                    unreadable.add(entry.name)  # lien cassé : surtout pas une désinstallation
                continue
            value = internal_link(entry, roots or {}) or digest(entry)
            if value:
                skills[entry.name] = value
        except OSError as error:
            log.warning("skill illisible, ignoré : %s (%s)", entry, error)
            unreadable.add(entry.name)
    return skills, unreadable


def mirror(source: Path, destination: Path) -> None:
    """Rend destination identique à source, sans toucher aux fichiers ignorés."""
    wanted = skill_files(source)
    os.makedirs(long_path(destination), exist_ok=True)
    for rel, full in skill_files(destination).items():
        if rel not in wanted:
            os.remove(full)
    for rel, full in wanted.items():
        target = long_path(destination / rel)
        if os.path.isdir(target):
            shutil.rmtree(target)
        os.makedirs(os.path.dirname(target), exist_ok=True)
        shutil.copy2(full, target)
    for current, _, _ in os.walk(long_path(destination), topdown=False):
        if current != long_path(destination) and not os.listdir(current):
            os.rmdir(current)


def is_link(path: Path) -> bool:
    if path.is_symlink():
        return True
    isjunction = getattr(os.path, "isjunction", None)  # Python 3.12+
    if isjunction:
        return isjunction(path)
    try:
        return bool(os.lstat(path).st_file_attributes & 0x400)  # point de réanalyse Windows
    except (AttributeError, OSError):
        return False


def internal_link(entry: Path, roots: dict[str, Path]) -> str | None:
    """"link:<racine>/<skill>" si entry est un lien vers un skill d'une racine synchronisée."""
    if not is_link(entry):
        return None
    target = os.readlink(entry)
    if target.startswith("\\\\?\\"):
        target = target[4:]
    target = os.path.normpath(os.path.join(entry.parent, target))
    parent = os.path.normcase(os.path.realpath(os.path.dirname(target)))
    for name, root in roots.items():
        if parent == os.path.normcase(os.path.realpath(root)):
            return f"{LINK}{name}/{os.path.basename(target)}"
    return None


def make_link(target: Path, path: Path) -> None:
    """Jonction sous Windows (sans droits particuliers), lien symbolique relatif ailleurs."""
    path.parent.mkdir(parents=True, exist_ok=True)
    if os.name == "nt":
        import _winapi
        _winapi.CreateJunction(os.path.abspath(target), os.path.abspath(path))
    else:
        os.symlink(os.path.relpath(target, os.path.realpath(path.parent)), path)


def backup(path: Path, stamp: str, root_name: str) -> None:
    destination = home_dir() / "backups" / stamp / root_name / path.name
    if path.is_dir():
        shutil.copytree(long_path(path), long_path(destination), dirs_exist_ok=True)


def remove_skill(path: Path) -> None:
    if is_link(path):
        # On retire le lien, jamais le contenu qu'il vise.
        try:
            os.unlink(path)
        except OSError:
            os.rmdir(path)
    elif path.is_dir():
        shutil.rmtree(long_path(path))


def prune_backups(days: int = 30) -> None:
    limit = time.time() - days * 86400
    folder = home_dir() / "backups"
    if folder.is_dir():
        for entry in folder.iterdir():
            if entry.stat().st_mtime < limit:
                shutil.rmtree(long_path(entry), ignore_errors=True)


# --------------------------------------------------------------------------- git

def refresh_path() -> None:
    """La tâche planifiée peut garder un PATH antérieur à l'installation de git ou de gh."""
    if os.name != "nt" or (shutil.which("git") and shutil.which("gh")):
        return
    import winreg
    parts = [os.environ.get("PATH", "")]
    for hive, key in ((winreg.HKEY_LOCAL_MACHINE,
                       r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment"),
                      (winreg.HKEY_CURRENT_USER, "Environment")):
        try:
            with winreg.OpenKey(hive, key) as handle:
                parts.append(os.path.expandvars(winreg.QueryValueEx(handle, "Path")[0]))
        except OSError:
            pass
    os.environ["PATH"] = os.pathsep.join(parts)


def git_env(config: dict) -> dict:
    env = dict(os.environ, GIT_TERMINAL_PROMPT="0", GCM_INTERACTIVE="never")
    user = config.get("gh_user")
    if user:
        token = run(["gh", "auth", "token", "--user", user]).stdout.strip()
        env["GH_TOKEN"] = token
    return env


def run(command: list[str], cwd: Path | None = None, env: dict | None = None,
        check: bool = True) -> subprocess.CompletedProcess:
    try:
        result = subprocess.run(command, cwd=cwd, env=env, capture_output=True, text=True,
                                encoding="utf-8", errors="replace", timeout=600,
                                creationflags=NO_WINDOW)
    except FileNotFoundError:
        raise SyncError(f"commande introuvable : {command[0]}") from None
    if check and result.returncode != 0:
        raise SyncError(f"{' '.join(command[:4])} a échoué : {result.stderr.strip()}")
    return result


def force_remove(function, path, _error):
    """Git marque ses objets en lecture seule, ce qui bloque rmtree sous Windows."""
    os.chmod(path, 0o700)
    function(path)


class Repo:
    def __init__(self, config: dict):
        self.url = config["repo"]
        self.path = home_dir() / "repo"
        self.env = git_env(config)
        self.options = ["-c", "core.longpaths=true", "-c", "core.autocrlf=false",
                        "-c", "commit.gpgsign=false"]
        # Sur un PC neuf, git ne sait pas encore s'authentifier : on passe par GitHub CLI,
        # pour ce lancement seulement, sans toucher à la configuration git de la machine.
        if config.get("gh_user") or (self.url.startswith("https://github.com/")
                                     and shutil.which("gh")):
            self.options += ["-c", "credential.helper=",
                             "-c", "credential.helper=!gh auth git-credential"]

    def git(self, *args: str, check: bool = True):
        return run(["git", *self.options, *args], cwd=self.path, env=self.env, check=check)

    def refresh(self) -> None:
        """Clone au besoin, puis aligne exactement la copie locale sur le dépôt distant."""
        if (self.path / ".git").is_dir():
            current = self.git("remote", "get-url", "origin", check=False).stdout.strip()
            if current != self.url:  # dépôt changé dans la configuration : on reclone
                shutil.rmtree(long_path(self.path), onerror=force_remove)
        if not (self.path / ".git").is_dir():
            self.path.parent.mkdir(parents=True, exist_ok=True)
            run(["git", *self.options, "clone", "--quiet", self.url, str(self.path)], env=self.env)
            self.git("config", "user.name", f"skillsync ({socket.gethostname()})")
            self.git("config", "user.email", "skillsync@localhost")
        self.git("fetch", "--quiet", "--prune", "origin")
        if self.git("rev-parse", "--verify", "--quiet", "origin/main", check=False).returncode:
            self.git("symbolic-ref", "HEAD", "refs/heads/main")  # dépôt encore vide
        else:
            self.git("checkout", "--quiet", "--force", "-B", "main", "origin/main")
        self.git("clean", "-qfdx")
        attributes = self.path / ".gitattributes"
        if not attributes.exists():
            attributes.write_text("* -text\n", encoding="utf-8")  # octets identiques partout

    def publish(self, message: str, changed: bool) -> bool:
        """Commit et push. False si un autre PC a poussé entre-temps."""
        if changed:
            # copy2 garde la date d'origine : à taille et date égales, git croirait le fichier
            # intact. On vide l'index pour qu'il relise réellement les contenus.
            self.git("rm", "-r", "--quiet", "--cached", "--ignore-unmatch", ".")
        self.git("add", "--all", "--force")
        if self.git("status", "--porcelain").stdout.strip():
            self.git("commit", "--quiet", "-m", message)
        if self.git("rev-parse", "--verify", "--quiet", "HEAD", check=False).returncode:
            return True
        result = self.git("push", "--quiet", "origin", "HEAD:main", check=False)
        if result.returncode == 0:
            return True
        if any(word in result.stderr for word in ("rejected", "non-fast-forward", "fetch first")):
            return False
        raise SyncError(f"git push a échoué : {result.stderr.strip()}")


# --------------------------------------------------------------------------- décision

def decide(local: str | None, remote: str | None, base: str | None, mode: str) -> str | None:
    """Fusion à trois voies. Retourne 'pull', 'push', 'conflict' ou None (rien à faire).

    local / remote / base : empreintes du skill ici, dans le dépôt, et à la dernière synchro.
    'pull' applique le dépôt au PC (suppression comprise), 'push' l'inverse.
    """
    if local == remote:
        return None
    if mode == "pull":
        return "pull" if remote is not None or base is not None else None
    if mode == "push":
        return "push" if local is not None or base is not None else None
    if local == base:
        return "pull"
    if remote == base:
        return "push"
    # Modifié des deux côtés : une modification l'emporte toujours sur une suppression.
    if local is None:
        return "pull"
    if remote is None:
        return "push"
    return "conflict"


class Collection:
    """Un ensemble d'éléments à synchroniser : un dossier de skills, ou le lockfile."""

    def __init__(self, name: str):
        self.name = name

    def mass_delete_check(self, plan: dict, local: dict, remote: dict, base: dict) -> None:
        deletions = [item for item, action in plan.items()
                     if (action == "pull" and item not in remote)
                     or (action == "push" and item not in local)]
        if len(deletions) > 5 and len(deletions) * 2 > len(base):
            raise SyncError(
                f"{self.name} : {len(deletions)} suppressions sur {len(base)} éléments. "
                "Par prudence rien n'est fait. Si c'est voulu : sync --allow-mass-delete")


class SkillFolder(Collection):
    def __init__(self, name: str, roots: dict[str, Path], repo: Path):
        super().__init__(name)
        self.roots = roots
        self.root = roots[name]
        self.store = repo / "skills" / name
        self.links = repo / "links" / f"{name}.json"

    def read(self, known: dict):
        if known and not self.root.is_dir():
            log.warning("%s : dossier %s absent, ignoré (aucune suppression)", self.name, self.root)
            return None
        local, unreadable = scan(self.root, self.roots)
        remote, _ = scan(self.store)
        for item, target in read_json(self.links, {}).items():
            remote[item] = LINK + target
        unsafe = {item for item in [*local, *remote] if not safe_name(item)}
        for item in unsafe:
            log.warning("%s : nom refusé, ignoré : %r", self.name, item)
        for item in unreadable | unsafe:
            local.pop(item, None)
            remote.pop(item, None)
        return local, remote, unreadable

    def push(self, item: str, local: dict) -> None:
        links = read_json(self.links, {})
        value = local.get(item, "")
        if value.startswith(LINK):
            links[item] = value[len(LINK):]
            shutil.rmtree(long_path(self.store / item), ignore_errors=True)
        else:
            links.pop(item, None)
            if value:
                mirror(self.root / item, self.store / item)
            else:
                shutil.rmtree(long_path(self.store / item), ignore_errors=True)
        if links or self.links.exists():
            write_json(self.links, links)

    def link_target(self, value: str) -> Path:
        root, _, skill = value[len(LINK):].partition("/")
        if root not in self.roots or skill in ("", ".", "..") or "/" in skill or "\\" in skill:
            raise OSError(f"lien impossible vers {value[len(LINK):]}")
        return self.roots[root] / skill

    def pull(self, item: str, remote: dict, stamp: str) -> None:
        target = self.root / item
        value = remote.get(item, "")
        linked_to = self.link_target(value) if value.startswith(LINK) else None
        if linked_to and not linked_to.is_dir():
            raise OSError(f"cible du lien absente : {linked_to}")
        if target.exists():
            backup(target, stamp, self.name)
        if linked_to:
            if os.path.lexists(target):
                remove_skill(target)
            make_link(linked_to, target)
        elif value:
            if internal_link(target, self.roots):
                remove_skill(target)  # sinon on écrirait à travers le lien, dans l'autre racine
            mirror(self.store / item, target)
        else:
            remove_skill(target)


class LockFile(Collection):
    """Entrées de ~/.agents/.skill-lock.json, pour que `npx skills` marche sur chaque PC."""

    def __init__(self, path: Path, repo: Path):
        super().__init__("lockfile")
        self.path = path
        self.store = repo / "lock" / "skills.json"

    @staticmethod
    def hashes(entries: dict) -> dict[str, str]:
        result = {}
        for name, entry in entries.items():
            stable = {k: v for k, v in entry.items() if k not in ("installedAt", "updatedAt")}
            text = json.dumps(stable, sort_keys=True)
            result[name] = hashlib.sha256(text.encode("utf-8")).hexdigest()
        return result

    def read(self, known: dict):
        if known and not self.path.is_file():
            return None
        self.local = read_json(self.path, {}).get("skills", {})
        self.remote = read_json(self.store, {})
        return self.hashes(self.local), self.hashes(self.remote), set()

    def push(self, item: str, local: dict) -> None:
        if item in self.local:
            self.remote[item] = self.local[item]
        else:
            self.remote.pop(item, None)
        write_json(self.store, self.remote)

    def pull(self, item: str, remote: dict, stamp: str) -> None:
        saved = home_dir() / "backups" / stamp / self.name / self.path.name
        if self.path.is_file() and not saved.exists():  # une copie par synchro, avant tout écrasement
            saved.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(self.path, saved)
        document = read_json(self.path, {"version": 3, "skills": {}, "dismissed": {}})
        if item in self.remote:
            document.setdefault("skills", {})[item] = self.remote[item]
        else:
            document.get("skills", {}).pop(item, None)
        write_json(self.path, document)


# --------------------------------------------------------------------------- synchronisation

def collections(config: dict, repo: Path) -> list[Collection]:
    roots = {name: expand(path) for name, path in config.get("roots", DEFAULT_ROOTS).items()}
    result: list[Collection] = [SkillFolder(name, roots, repo) for name in roots]
    lockfile = config.get("lockfile", DEFAULT_LOCKFILE)
    if lockfile:
        result.append(LockFile(expand(lockfile), repo))
    return result


@contextmanager
def single_instance():
    """Empêche deux synchros simultanées (tâche planifiée + lancement manuel)."""
    path = home_dir() / "sync.lock"
    path.parent.mkdir(parents=True, exist_ok=True)
    handle = open(path, "a+")
    try:
        try:
            if os.name == "nt":
                import msvcrt
                handle.seek(0)
                msvcrt.locking(handle.fileno(), msvcrt.LK_NBLCK, 1)
            else:
                import fcntl
                fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            raise SyncError("une synchronisation est déjà en cours") from None
        yield
    finally:
        handle.close()


def sync(config: dict, dry_run: bool = False, allow_mass_delete: bool = False) -> list[tuple]:
    """Synchronise ce PC avec le dépôt. Retourne [(collection, élément, action)]."""
    mode = config.get("mode", "both")
    if mode not in MODES:
        raise SyncError(f"mode inconnu : {mode}")
    state_path = home_dir() / "state.json"
    repo = Repo(config)

    for _attempt in range(3):
        repo.refresh()
        state = read_json(state_path, {})
        if state.get("repo") != repo.url:
            state = {"repo": repo.url}  # autre dépôt : l'ancien historique ne veut plus rien dire
        work = []
        for collection in collections(config, repo.path):
            base = dict(state.get(collection.name, {}))
            content = collection.read(base)
            if content is None:
                continue
            local, remote, unreadable = content
            plan = {}
            for item in sorted((set(local) | set(remote) | set(base)) - unreadable):
                action = decide(local.get(item), remote.get(item), base.get(item), mode)
                if action:
                    plan[item] = action
                elif local.get(item) == remote.get(item):
                    if local.get(item) is None:
                        base.pop(item, None)
                    else:
                        base[item] = local[item]
            if not allow_mass_delete:
                collection.mass_delete_check(plan, local, remote, base)
            work.append((collection, plan, local, remote, base))

        changes = [(c.name, item, action) for c, plan, *_ in work for item, action in plan.items()]
        if dry_run:
            return changes

        # 1) Envoyer d'abord : si le push est refusé, ce PC n'a encore rien subi.
        for collection, plan, local, _remote, _base in work:
            for item, action in plan.items():
                if action == "push":
                    collection.push(item, local)
        pushed = sum(1 for *_, action in changes if action == "push")
        if repo.publish(f"sync {socket.gethostname()} : {pushed} changement(s)",
                        changed=pushed > 0):
            break
        log.info("un autre PC a poussé en même temps, nouvel essai")
    else:
        raise SyncError("push refusé trois fois de suite, réessai à la prochaine synchro")

    # 2) Appliquer ensuite ce qui vient des autres PC.
    stamp = time.strftime("%Y%m%d-%H%M%S")
    failures = []
    jobs = [(job, item, action) for job in work for item, action in job[1].items()]
    # Les liens en dernier : leur cible doit déjà être arrivée.
    jobs.sort(key=lambda j: j[2] != "push" and str(j[0][3].get(j[1])).startswith(LINK))
    for (collection, _plan, local, remote, base), item, action in jobs:
        try:
            if action in ("pull", "conflict"):
                collection.pull(item, remote, stamp)
                value = remote.get(item)
            else:
                value = local.get(item)
        except OSError as error:
            failures.append(f"{collection.name}/{item} : {error}")
            continue
        if value is None:
            base.pop(item, None)
        else:
            base[item] = value
        verb = {"pull": "reçu", "push": "envoyé",
                "conflict": "CONFLIT (version du dépôt gardée, la vôtre est dans backups/)"}
        log.info("%s/%s : %s%s", collection.name, item, verb[action],
                 " (désinstallé)" if value is None else "")
    for collection, *_, base in work:
        state[collection.name] = base
    write_json(state_path, state)
    prune_backups()
    if failures:
        raise SyncError("certains éléments ont échoué (fichier ouvert ?) : " + "; ".join(failures))
    return changes


# --------------------------------------------------------------------------- restauration

def deleted_skills(repo: Repo, roots: dict[str, Path]) -> dict[str, dict[str, str]]:
    """{skill : {racine : commit qui le contenait encore}} pour les skills retirés du dépôt."""
    found: dict[str, dict[str, str]] = {}
    if repo.git("rev-parse", "--verify", "--quiet", "HEAD", check=False).returncode:
        return found
    listing = repo.git("-c", "core.quotepath=false", "log", "--diff-filter=D", "--no-renames",
                       "--name-only", "--format=commit %H", "--", "skills").stdout
    commit = ""
    for line in listing.splitlines():
        if line.startswith("commit "):
            commit = line.split()[1]
            continue
        parts = line.split("/")
        if len(parts) > 2 and parts[1] in roots and safe_name(parts[2]):
            _, root, name = parts[:3]
            if not (repo.path / "skills" / root / name).exists():
                found.setdefault(name, {}).setdefault(root, commit + "^")  # le plus récent gagne
    return found


def restore(config: dict, name: str | None) -> list[str]:
    """Sans nom : liste les skills supprimés. Avec : les réinstalle depuis l'historique du dépôt."""
    repo = Repo(config)
    repo.refresh()
    roots = {key: expand(path) for key, path in config.get("roots", DEFAULT_ROOTS).items()}
    deleted = deleted_skills(repo, roots)
    if name is None:
        return sorted(deleted)
    if name not in deleted:
        raise SyncError(f"aucun skill supprimé nommé « {name} » (voir `restore` sans nom)")
    for root, commit in deleted[name].items():
        if os.path.lexists(roots[root] / name):
            log.info("%s/%s existe déjà ici, laissé tel quel", root, name)
            continue
        repo.git("checkout", "--quiet", commit, "--", f"skills/{root}/{name}")
        mirror(repo.path / "skills" / root / name, roots[root] / name)
        log.info("%s/%s : réinstallé depuis la copie du dépôt", root, name)
    # Les liens qui visaient ce skill depuis une autre racine sont recréés.
    for root, folder in roots.items():
        for target_root in deleted[name]:
            history = repo.git("log", "--format=%H", "-S", f"{target_root}/{name}", "--",
                               f"links/{root}.json", check=False).stdout.split()
            if history and not os.path.lexists(folder / name):
                make_link(roots[target_root] / name, folder / name)
                log.info("%s/%s : lien recréé", root, name)
    return [name]


# --------------------------------------------------------------------------- installation

def gh_json(args: list[str], config: dict):
    result = run(["gh", *args], env=git_env(config), check=False)
    return json.loads(result.stdout) if result.returncode == 0 and result.stdout.strip() else None


def resolve_repo(wanted: str | None, config: dict, allow_public: bool) -> str:
    """Trouve ou crée le dépôt de données, et refuse qu'il soit public."""
    if wanted and ("://" in wanted or wanted.startswith("git@") or Path(wanted).exists()):
        url = wanted
        if "github.com" not in url or not shutil.which("gh"):
            return url
        name = url.split("github.com")[1].strip("/:").removesuffix(".git")
    else:
        if not shutil.which("gh"):
            raise SyncError("installez GitHub CLI puis `gh auth login`, ou passez --repo <url>")
        name = wanted or "skillsync-data"
        if "/" not in name:
            user = gh_json(["api", "user"], config)
            if not user:
                raise SyncError("GitHub CLI non connecté : lancez `gh auth login`")
            name = f"{user['login']}/{name}"
    info = gh_json(["repo", "view", name, "--json", "visibility,url"], config)
    if info is None:
        run(["gh", "repo", "create", name, "--private",
             "--description", "Mes skills, synchronisés par SkillSync"], env=git_env(config))
        log.info("dépôt privé créé : %s", name)
        return f"https://github.com/{name}.git"
    if info["visibility"] != "PRIVATE" and not allow_public:
        raise SyncError(f"{name} est public : vos skills seraient visibles de tous. "
                        "Choisissez un dépôt privé (ou --allow-public en connaissance de cause).")
    return info["url"] + ".git"


def python_for_task() -> str:
    executable = Path(sys.executable)
    windowless = executable.with_name("pythonw.exe")
    return str(windowless if windowless.exists() else executable)


def install_task(minutes: int) -> None:
    script = str(Path(__file__).resolve())
    home = str(home_dir())
    if os.name == "nt":
        quote = lambda text: "'" + text.replace("'", "''") + "'"
        arguments = f'"{script}" --home "{home}" sync'
        command = (
            "$ErrorActionPreference='Stop';"
            f"$a=New-ScheduledTaskAction -Execute {quote(python_for_task())} "
            f"-Argument {quote(arguments)};"
            # Départ à minuit : les passages tombent à heure fixe (15h00, 15h15, 15h30...).
            "$t=New-ScheduledTaskTrigger -Once -At (Get-Date).Date "
            f"-RepetitionInterval (New-TimeSpan -Minutes {minutes});"
            "$s=New-ScheduledTaskSettingsSet -StartWhenAvailable -AllowStartIfOnBatteries "
            "-DontStopIfGoingOnBatteries -MultipleInstances IgnoreNew;"
            f"Register-ScheduledTask -TaskName {TASK_NAME} -Action $a -Trigger $t -Settings $s "
            "-Force | Out-Null")
        run(["powershell", "-NoProfile", "-NonInteractive", "-Command", command])
    else:
        write_crontab(cron_line(os.environ.get("PATH", ""), sys.executable, script, home, minutes))


def cron_line(path: str, program: str, script: str, home: str, minutes: int) -> str:
    """Chaque valeur entre apostrophes, et `%` échappé (cron le lit comme une fin de ligne)."""
    def quote(text: str) -> str:
        if "\n" in text or "\r" in text:
            raise SyncError("planification impossible : retour à la ligne dans un chemin")
        return "'" + text.replace("'", "'\\''").replace("%", "\\%") + "'"

    return (f"*/{minutes} * * * * PATH={quote(path)} {quote(program)} {quote(script)} "
            f"--home {quote(home)} sync >/dev/null 2>&1 # {TASK_NAME}")


def write_crontab(line: str | None) -> None:
    current = run(["crontab", "-l"], check=False)
    lines = [x for x in current.stdout.splitlines() if not x.endswith(f"# {TASK_NAME}")]
    if line:
        lines.append(line)
    subprocess.run(["crontab", "-"], input="\n".join(lines) + "\n", text=True, check=True)


def uninstall_task() -> None:
    if os.name == "nt":
        run(["schtasks", "/Delete", "/TN", TASK_NAME, "/F"], check=False)
    else:
        write_crontab(None)


# --------------------------------------------------------------------------- ligne de commande

def setup_logging() -> None:
    home_dir().mkdir(parents=True, exist_ok=True)
    log.setLevel(logging.INFO)
    log.handlers.clear()
    to_file = RotatingFileHandler(home_dir() / "skillsync.log", maxBytes=500_000,
                                  backupCount=2, encoding="utf-8")
    to_file.setFormatter(logging.Formatter("%(asctime)s %(levelname)s %(message)s"))
    log.addHandler(to_file)
    if sys.stderr:  # absent sous pythonw
        console = logging.StreamHandler()
        console.setFormatter(logging.Formatter("%(message)s"))
        log.addHandler(console)


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="skillsync", description=__doc__.split("\n")[0])
    parser.add_argument("--version", action="version", version=__version__)
    parser.add_argument("--home", help="dossier de SkillSync (défaut : ~/.skillsync)")
    commands = parser.add_subparsers(dest="command", required=True)

    init = commands.add_parser("init", help="configurer ce PC et activer la synchro automatique")
    init.add_argument("--repo", help="nom ou URL du dépôt privé (défaut : skillsync-data)")
    init.add_argument("--mode", choices=MODES, default="both",
                      help="both : les deux sens ; push : PC source ; pull : PC receveur")
    init.add_argument("--interval", type=int, default=15, help="minutes entre deux synchros")
    init.add_argument("--gh-user", help="compte GitHub CLI à utiliser, si vous en avez plusieurs")
    init.add_argument("--allow-public", action="store_true", help=argparse.SUPPRESS)
    init.add_argument("--no-task", action="store_true", help="ne pas planifier la synchro")

    run_sync = commands.add_parser("sync", help="synchroniser maintenant")
    run_sync.add_argument("--dry-run", action="store_true", help="montrer sans rien changer")
    run_sync.add_argument("--allow-mass-delete", action="store_true")

    commands.add_parser("status", help="voir ce qui serait synchronisé")
    back = commands.add_parser("restore", help="réinstaller un skill supprimé depuis le dépôt")
    back.add_argument("name", nargs="?", help="nom du skill (sans nom : liste les supprimés)")
    commands.add_parser("uninstall", help="désactiver la synchro automatique (skills conservés)")
    return parser


def main(argv: list[str] | None = None) -> int:
    for stream in (sys.stdout, sys.stderr):
        if stream and hasattr(stream, "reconfigure"):
            stream.reconfigure(errors="replace")
    args = build_parser().parse_args(argv)
    if args.home:
        os.environ["SKILLSYNC_HOME"] = str(Path(args.home).resolve())
    setup_logging()
    refresh_path()
    config_path = home_dir() / "config.json"
    try:
        if args.command == "uninstall":
            uninstall_task()
            log.info("synchro automatique désactivée, vos skills restent en place")
            return 0
        if args.command == "init":
            if args.interval < 1 or args.interval > 59:
                raise SyncError("--interval doit être entre 1 et 59 minutes")
            config = read_json(config_path, {})
            if args.gh_user:
                config["gh_user"] = args.gh_user
            config["repo"] = resolve_repo(args.repo or config.get("repo"), config,
                                          args.allow_public)
            config["mode"] = args.mode
            config.setdefault("roots", DEFAULT_ROOTS)
            config.setdefault("lockfile", DEFAULT_LOCKFILE)
            write_json(config_path, config)
            with single_instance():
                sync(config)
            if not args.no_task:
                install_task(args.interval)
                minutes = ", ".join(f"h{m:02d}" for m in range(0, 60, args.interval))
                when = f" (à {minutes})" if 60 % args.interval == 0 and args.interval >= 5 else ""
                log.info("synchro automatique activée : toutes les %d minutes%s",
                         args.interval, when)
            log.info("terminé, dépôt : %s", config["repo"])
            return 0
        config = read_json(config_path, None)
        if config is None:
            raise SyncError("pas encore configuré : lancez `skillsync.py init`")
        if args.command == "restore":
            with single_instance():
                names = restore(config, args.name)
                if args.name is None:
                    print("\n".join(names) if names else "aucun skill supprimé à restaurer")
                else:
                    sync(config)  # renvoie le skill vers les autres PC
            return 0
        dry = args.command == "status" or args.dry_run
        with single_instance():
            changes = sync(config, dry_run=dry,
                           allow_mass_delete=getattr(args, "allow_mass_delete", False))
        if dry:
            for name, item, action in changes:
                print(f"{action:8}  {name}/{item}")
        if not changes:
            log.info("tout est à jour")
        return 0
    except (SyncError, OSError, ValueError, subprocess.SubprocessError) as error:
        log.error("erreur : %s", error)
        return 1


if __name__ == "__main__":
    sys.exit(main())
