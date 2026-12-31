"""Scénarios de bout en bout : deux « PC » temporaires partagent un dépôt Git nu local."""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import skillsync  # noqa: E402


class PC:
    def __init__(self, base: Path, name: str, remote: Path, mode: str = "both"):
        self.home = base / name
        self.skills = self.home / "skills"
        self.lock = self.home / "lock.json"
        self.skills.mkdir(parents=True)
        self.config = {"repo": str(remote), "mode": mode, "lockfile": str(self.lock),
                       "roots": {"claude": str(self.skills)}}

    def sync(self, **options):
        os.environ["SKILLSYNC_HOME"] = str(self.home / ".skillsync")
        return skillsync.sync(self.config, **options)

    def write(self, skill, content="v1", file="SKILL.md"):
        path = self.skills / skill / file
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content.encode())

    def read(self, skill, file="SKILL.md"):
        path = self.skills / skill / file
        return path.read_bytes().decode() if path.exists() else None

    def delete(self, skill):
        shutil.rmtree(self.skills / skill)


def link(target: Path, path: Path):
    try:
        os.symlink(target, path, target_is_directory=True)
    except OSError:  # Windows sans mode développeur
        import _winapi
        _winapi.CreateJunction(str(target), str(path))


class SyncTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp()
        self.base = Path(self.tmp)
        self.remote = self.base / "remote.git"
        subprocess.run(["git", "init", "--bare", "--quiet", "-b", "main", str(self.remote)],
                       check=True)
        self.a = PC(self.base, "a", self.remote)
        self.b = PC(self.base, "b", self.remote)

    def tearDown(self):
        os.environ.pop("SKILLSYNC_HOME", None)
        shutil.rmtree(skillsync.long_path(self.tmp), onerror=skillsync.force_remove)

    def both(self):
        self.a.sync()
        self.b.sync()

    def test_install_update_uninstall(self):
        self.a.write("demo", "v1")
        self.a.write("demo", "aide\r\n", "refs/notes.md")
        self.both()
        self.assertEqual(self.b.read("demo"), "v1")
        self.assertEqual(self.b.read("demo", "refs/notes.md"), "aide\r\n")

        self.a.write("demo", "v2")
        (self.a.skills / "demo" / "refs" / "notes.md").unlink()
        self.both()
        self.assertEqual(self.b.read("demo"), "v2")
        self.assertFalse((self.b.skills / "demo" / "refs").exists())

        self.a.delete("demo")
        self.both()
        self.assertFalse((self.b.skills / "demo").exists())
        self.assertEqual(self.a.sync(), [])

    def test_changes_flow_both_ways_and_first_sync_merges(self):
        self.a.write("from-a")
        self.b.write("from-b")
        self.both()
        self.a.sync()
        for pc in (self.a, self.b):
            self.assertEqual(pc.read("from-a"), "v1")
            self.assertEqual(pc.read("from-b"), "v1")

    def test_conflict_keeps_repo_version_and_backs_up_local(self):
        self.a.write("demo")
        self.both()
        self.a.write("demo", "de A")
        self.b.write("demo", "de B")
        self.a.sync()
        changes = self.b.sync()
        self.assertIn(("claude", "demo", "conflict"), changes)
        self.assertEqual(self.b.read("demo"), "de A")
        saved = list((self.b.home / ".skillsync" / "backups").rglob("SKILL.md"))
        self.assertEqual([p.read_text() for p in saved], ["de B"])

    def test_modification_beats_deletion(self):
        self.a.write("demo")
        self.both()
        self.a.delete("demo")
        self.b.write("demo", "amélioré")
        self.a.sync()
        self.b.sync()
        self.a.sync()
        self.assertEqual(self.a.read("demo"), "amélioré")

    def test_secrets_and_dependencies_stay_local(self):
        self.a.write("demo")
        self.a.write("demo", "TOKEN=x", ".env")
        self.a.write("demo", "x", "node_modules/dep/index.js")
        self.both()
        self.assertIsNone(self.b.read("demo", ".env"))
        self.assertIsNone(self.b.read("demo", "node_modules/dep/index.js"))
        self.b.write("demo", "TOKEN=b", ".env")
        self.a.write("demo", "v2")
        self.both()
        self.assertEqual(self.b.read("demo"), "v2")
        self.assertEqual(self.b.read("demo", ".env"), "TOKEN=b")

    def test_pull_mode_never_publishes(self):
        self.b.config["mode"] = "pull"
        self.a.write("demo")
        self.b.write("perso")
        self.both()
        self.b.write("demo", "bidouille")
        self.b.sync()
        self.a.sync()
        self.assertEqual(self.b.read("demo"), "v1")
        self.assertEqual(self.b.read("perso"), "v1")
        self.assertIsNone(self.a.read("perso"))

    def test_push_mode_never_installs(self):
        self.a.config["mode"] = "push"
        self.b.write("from-b")
        self.b.sync()
        self.a.write("from-a")
        self.a.sync()
        self.assertIsNone(self.a.read("from-b"))
        self.b.sync()
        self.assertEqual(self.b.read("from-a"), "v1")
        self.assertEqual(self.b.read("from-b"), "v1")

    def test_missing_folder_is_not_an_uninstall(self):
        self.a.write("demo")
        self.both()
        shutil.rmtree(self.a.skills)
        self.both()
        self.assertEqual(self.b.read("demo"), "v1")

    def test_mass_deletion_is_blocked(self):
        for i in range(8):
            self.a.write(f"s{i}")
        self.both()
        for i in range(8):
            self.a.delete(f"s{i}")
        with self.assertRaises(skillsync.SyncError):
            self.a.sync()
        self.b.sync()
        self.assertEqual(self.b.read("s0"), "v1")
        self.a.sync(allow_mass_delete=True)
        self.b.sync(allow_mass_delete=True)
        self.assertIsNone(self.b.read("s0"))

    def test_dry_run_changes_nothing(self):
        self.a.write("demo")
        self.a.sync()
        self.assertEqual(self.b.sync(dry_run=True), [("claude", "demo", "pull")])
        self.assertIsNone(self.b.read("demo"))

    def test_broken_link_is_left_alone(self):
        self.a.write("demo")
        self.both()
        self.a.delete("demo")
        missing, link = self.base / "nulle-part", self.a.skills / "demo"
        try:
            os.symlink(missing, link, target_is_directory=True)
        except OSError:  # Windows sans mode développeur : une jonction fait le même travail
            missing.mkdir()
            subprocess.run(["cmd", "/c", "mklink", "/J", str(link), str(missing)],
                           check=True, capture_output=True)
            missing.rmdir()
        self.both()
        self.assertEqual(self.b.read("demo"), "v1")

    def test_same_size_and_date_is_still_sent(self):
        self.a.write("demo", "v1")
        self.a.sync()
        time.sleep(1.1)
        self.a.sync()  # git mémorise la date du fichier de sa copie de travail
        stored = self.a.home / ".skillsync" / "repo" / "skills" / "claude" / "demo" / "SKILL.md"
        date = stored.stat().st_mtime_ns
        self.a.write("demo", "v2")
        os.utime(self.a.skills / "demo" / "SKILL.md", ns=(date, date))
        self.a.sync()
        self.b.sync()
        self.assertEqual(self.b.read("demo"), "v2")

    def test_restore_deleted_skill_from_repo(self):
        self.a.write("demo", "précieux\r\n")
        self.a.write("demo", "x", "refs/notes.md")
        self.both()
        self.a.delete("demo")
        self.both()
        os.environ["SKILLSYNC_HOME"] = str(self.b.home / ".skillsync")
        self.assertEqual(skillsync.restore(self.b.config, None), ["demo"])
        skillsync.restore(self.b.config, "demo")
        self.b.sync()
        self.a.sync()
        for pc in (self.a, self.b):
            self.assertEqual(pc.read("demo"), "précieux\r\n")
            self.assertEqual(pc.read("demo", "refs/notes.md"), "x")

    def test_changing_repo_never_deletes(self):
        self.a.write("demo")
        self.a.sync()
        other = self.base / "other.git"
        subprocess.run(["git", "init", "--bare", "--quiet", "-b", "main", str(other)], check=True)
        self.a.config["repo"] = str(other)
        self.a.sync()
        self.assertEqual(self.a.read("demo"), "v1")

    def test_lockfile_conflict_is_backed_up(self):
        def lock(value):
            return json.dumps({"version": 3, "skills": {"demo": {"skillFolderHash": value}}})

        self.a.lock.write_text(lock("de A"))
        self.a.sync()
        self.b.lock.write_text(lock("de B"))
        self.assertIn(("lockfile", "demo", "conflict"), self.b.sync())
        saved = list((self.b.home / ".skillsync" / "backups").rglob("lock.json"))
        self.assertEqual([p.read_text() for p in saved], [lock("de B")])

    def test_lockfile_entries_follow(self):
        entry = {"source": "x/y", "skillFolderHash": "1", "updatedAt": "hier"}
        self.a.lock.write_text(json.dumps({"version": 3, "skills": {"demo": entry}}))
        self.both()
        self.assertEqual(json.loads(self.b.lock.read_text())["skills"]["demo"], entry)
        self.a.lock.write_text(json.dumps({"version": 3, "skills": {}}))
        self.both()
        self.assertEqual(json.loads(self.b.lock.read_text())["skills"], {})


class LinkTest(unittest.TestCase):
    """npx skills : le skill vit dans agents/, claude/ n'est qu'un lien vers lui (issue 1)."""

    setUp = SyncTest.setUp
    tearDown = SyncTest.tearDown
    both = SyncTest.both

    def install_linked(self, content="v1"):
        for pc in (self.a, self.b):
            pc.agents = pc.home / "agents"
            pc.config["roots"]["agents"] = str(pc.agents)
        (self.a.agents / "demo").mkdir(parents=True)
        (self.a.agents / "demo" / "SKILL.md").write_text(content)
        link(self.a.agents / "demo", self.a.skills / "demo")

    def test_link_is_recreated_and_follows_updates(self):
        self.install_linked()
        self.both()
        self.assertTrue(skillsync.is_link(self.b.skills / "demo"))
        (self.b.agents / "demo" / "SKILL.md").write_text("v2")
        self.assertEqual(self.b.read("demo"), "v2")
        self.both()
        self.b.sync()
        self.a.sync()
        self.assertTrue(skillsync.is_link(self.a.skills / "demo"))
        self.assertEqual(self.a.read("demo"), "v2")

    def test_restore_brings_back_link_and_target(self):
        self.install_linked()
        self.both()
        skillsync.remove_skill(self.a.skills / "demo")
        shutil.rmtree(self.a.agents / "demo")
        self.both()
        os.environ["SKILLSYNC_HOME"] = str(self.a.home / ".skillsync")
        skillsync.restore(self.a.config, "demo")
        self.a.sync()
        self.b.sync()
        self.assertTrue(skillsync.is_link(self.b.skills / "demo"))
        self.assertEqual(self.b.read("demo"), "v1")

    def test_uninstall_removes_link_and_target(self):
        self.install_linked()
        self.both()
        skillsync.remove_skill(self.a.skills / "demo")
        shutil.rmtree(self.a.agents / "demo")
        self.both()
        self.assertFalse(os.path.lexists(self.b.skills / "demo"))
        self.assertFalse((self.b.agents / "demo").exists())

    def test_existing_copy_is_replaced_by_link(self):
        self.install_linked()
        self.b.write("demo", "vieille copie")
        self.both()
        self.assertTrue(skillsync.is_link(self.b.skills / "demo"))
        self.assertEqual(self.b.read("demo"), "v1")

    def test_link_replaced_by_real_folder_keeps_target(self):
        self.install_linked()
        self.both()
        skillsync.remove_skill(self.a.skills / "demo")
        self.a.write("demo", "autonome")
        self.both()
        self.assertFalse(skillsync.is_link(self.b.skills / "demo"))
        self.assertEqual(self.b.read("demo"), "autonome")
        self.assertEqual((self.b.agents / "demo" / "SKILL.md").read_text(), "v1")

    def test_repo_names_never_escape_the_skills_folder(self):
        self.a.write("demo")
        self.both()
        pc_home = self.b.skills.parent
        (pc_home / "precieux.txt").write_text("intact")
        work = self.base / "tamper"
        git = ["git", "-C", str(work), "-c", "user.name=t", "-c", "user.email=t@localhost"]
        subprocess.run(["git", "clone", "-q", str(self.remote), str(work)], check=True)
        (work / "links").mkdir(exist_ok=True)
        (work / "links" / "claude.json").write_text(
            '{"..": "claude/demo", "../dehors": "claude/demo"}')
        for command in (["add", "-A"], ["commit", "-qm", "tamper"], ["push", "-q", "origin", "HEAD:main"]):
            subprocess.run(git + command, check=True)
        try:
            self.b.sync()
        except Exception:
            pass
        self.assertEqual((pc_home / "precieux.txt").read_text(), "intact")
        self.assertFalse(os.path.lexists(pc_home / "dehors"))

    def test_cron_line_cannot_be_injected(self):
        line = skillsync.cron_line("/a", "/o'x", "/$(id)", "/h/100%", 15)
        self.assertIn("'/o'\\''x' '/$(id)' --home '/h/100\\%'", line)


if __name__ == "__main__":
    unittest.main()
