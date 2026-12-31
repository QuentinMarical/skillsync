"""Un PC en Python et un PC en Rust sur le même dépôt : aucun faux changement, aucun conflit.

Usage : python tests/cross_compat.py target/debug/skillsync[.exe]
"""
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
RUST = str(Path(sys.argv[1]).resolve())
base = Path(tempfile.mkdtemp())
remote = base / "remote.git"
subprocess.run(["git", "init", "--bare", "-q", "-b", "main", str(remote)], check=True)


def pc(name):
    home = base / name
    roots = {root: str(home / root) for root in ("claude", "agents")}
    for path in roots.values():
        Path(path).mkdir(parents=True)
    (home / ".skillsync").mkdir()
    config = {"repo": str(remote), "mode": "both", "roots": roots, "lockfile": str(home / "lock.json")}
    (home / ".skillsync" / "config.json").write_text(json.dumps(config))
    return home


def run(program, home, *args):
    command = [sys.executable, str(HERE / "skillsync.py")] if program == "py" else [RUST]
    result = subprocess.run([*command, "--home", str(home / ".skillsync"), *args],
                            capture_output=True, encoding="utf-8", errors="replace")
    assert result.returncode == 0, result.stderr
    return result.stdout.strip()


py, rs = pc("py"), pc("rs")
demo = py / "agents" / "démo é"
(demo / "refs").mkdir(parents=True)
(demo / "SKILL.md").write_bytes(b"v1\r\n")
(demo / "refs" / "a.md").write_bytes("ünïcode".encode())
sys.path.insert(0, str(HERE))
import skillsync  # noqa: E402
skillsync.make_link(demo, py / "claude" / "démo é")
entry = {"source": "a/b", "note": "é \u007f 😀", "n": 3, "updatedAt": "hier"}
(py / "lock.json").write_text(json.dumps({"version": 3, "skills": {"démo é": entry}}))

run("py", py, "sync")
run("rs", rs, "sync")
assert skillsync.is_link(rs / "claude" / "démo é"), "le lien doit être recréé par Rust"
assert (rs / "agents" / "démo é" / "SKILL.md").read_bytes() == b"v1\r\n"
assert run("rs", rs, "status") == "", "Rust voit un faux changement"
assert run("py", py, "status") == "", "Python voit un faux changement"

(rs / "agents" / "démo é" / "SKILL.md").write_bytes(b"v2 rust")
run("rs", rs, "sync")
run("py", py, "sync")
assert (py / "claude" / "démo é" / "SKILL.md").read_bytes() == b"v2 rust"
assert run("py", py, "status") == "" and run("rs", rs, "status") == ""
for home in (py, rs):
    journal = (home / ".skillsync" / "skillsync.log").read_text(encoding="utf-8", errors="replace")
    assert "CONFLIT" not in journal, "un conflit a eu lieu"
shutil.rmtree(base, onerror=skillsync.force_remove)
print("OK : Python et Rust sont compatibles")
