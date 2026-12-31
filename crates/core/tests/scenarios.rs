//! Portage de tests/test_skillsync.py : deux « PC » temporaires et un dépôt Git nu local.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use skillsync_core::serde_json::{json, Value};
use skillsync_core::{files, restore, sync, Action, Change, Context, Options};

struct Sandbox(PathBuf);

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = files::remove_tree(&self.0);
    }
}

fn bare(path: &Path) {
    let status = Command::new("git")
        .args(["init", "--bare", "--quiet", "-b", "main"])
        .arg(path)
        .status()
        .unwrap();
    assert!(status.success());
}

struct Pc {
    context: Context,
    skills: PathBuf,
    agents: PathBuf,
    lock: PathBuf,
    config: Value,
}

impl Pc {
    fn new(base: &Path, name: &str, remote: &Path) -> Pc {
        let home = base.join(name);
        let (skills, agents, lock) = (
            home.join("skills"),
            home.join("agents"),
            home.join("lock.json"),
        );
        fs::create_dir_all(&skills).unwrap();
        let config =
            json!({"repo": remote, "mode": "both", "lockfile": lock, "roots": {"claude": skills}});
        Pc {
            context: Context::new(home.join(".skillsync"), false),
            skills,
            agents,
            lock,
            config,
        }
    }
    fn sync(&self) -> Vec<Change> {
        sync(&self.context, &self.config, Options::default()).unwrap()
    }
    fn write_file(&self, skill: &str, file: &str, content: &str) {
        let path = self.skills.join(skill).join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    fn write(&self, skill: &str, content: &str) {
        self.write_file(skill, "SKILL.md", content);
    }
    fn read_file(&self, skill: &str, file: &str) -> Option<String> {
        fs::read_to_string(self.skills.join(skill).join(file)).ok()
    }
    fn read(&self, skill: &str) -> Option<String> {
        self.read_file(skill, "SKILL.md")
    }
    fn delete(&self, skill: &str) {
        files::remove_skill(&self.skills.join(skill)).unwrap();
    }
}

struct World {
    a: Pc,
    b: Pc,
    base: Sandbox,
}

impl World {
    fn new() -> World {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let base = std::env::temp_dir().join(format!(
            "skillsync-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&base).unwrap();
        let remote = base.join("remote.git");
        bare(&remote);
        World {
            a: Pc::new(&base, "a", &remote),
            b: Pc::new(&base, "b", &remote),
            base: Sandbox(base),
        }
    }
    fn both(&self) {
        self.a.sync();
        self.b.sync();
    }
    /// npx skills : le skill vit dans agents/, claude/ n'est qu'un lien vers lui.
    fn linked() -> World {
        let mut world = World::new();
        for pc in [&mut world.a, &mut world.b] {
            pc.config["roots"]["agents"] = json!(pc.agents);
        }
        let target = world.a.agents.join("demo");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("SKILL.md"), "v1").unwrap();
        files::make_link(&target, &world.a.skills.join("demo")).unwrap();
        world
    }
}

fn some(text: &str) -> Option<String> {
    Some(text.to_string())
}

#[test]
fn install_update_uninstall() {
    let w = World::new();
    w.a.write("demo", "v1");
    w.a.write_file("demo", "refs/notes.md", "aide\r\n");
    w.both();
    assert_eq!(w.b.read("demo"), some("v1"));
    assert_eq!(w.b.read_file("demo", "refs/notes.md"), some("aide\r\n"));
    w.a.write("demo", "v2");
    fs::remove_file(w.a.skills.join("demo/refs/notes.md")).unwrap();
    w.both();
    assert_eq!(w.b.read("demo"), some("v2"));
    assert!(!w.b.skills.join("demo/refs").exists());
    w.a.delete("demo");
    w.both();
    assert!(!w.b.skills.join("demo").exists());
    assert!(w.a.sync().is_empty());
}

#[test]
fn changes_flow_both_ways_and_first_sync_merges() {
    let w = World::new();
    w.a.write("from-a", "v1");
    w.b.write("from-b", "v1");
    w.both();
    w.a.sync();
    for pc in [&w.a, &w.b] {
        assert_eq!(pc.read("from-a"), some("v1"));
        assert_eq!(pc.read("from-b"), some("v1"));
    }
}

#[test]
fn conflict_keeps_repo_version_and_backs_up_local() {
    let w = World::new();
    w.a.write("demo", "v1");
    w.both();
    w.a.write("demo", "de A");
    w.b.write("demo", "de B");
    w.a.sync();
    let changes = w.b.sync();
    assert!(changes
        .iter()
        .any(|c| c.item == "demo" && c.action == Action::Conflict));
    assert_eq!(w.b.read("demo"), some("de A"));
    let backups = w.b.context.home.join("backups");
    let stamp = fs::read_dir(backups)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_eq!(
        fs::read_to_string(stamp.join("claude/demo/SKILL.md")).unwrap(),
        "de B"
    );
}

#[test]
fn modification_beats_deletion() {
    let w = World::new();
    w.a.write("demo", "v1");
    w.both();
    w.a.delete("demo");
    w.b.write("demo", "amélioré");
    w.a.sync();
    w.b.sync();
    w.a.sync();
    assert_eq!(w.a.read("demo"), some("amélioré"));
}

#[test]
fn secrets_and_dependencies_stay_local() {
    let w = World::new();
    w.a.write("demo", "v1");
    w.a.write_file("demo", ".env", "TOKEN=x");
    w.a.write_file("demo", "node_modules/dep/index.js", "x");
    w.both();
    assert_eq!(w.b.read_file("demo", ".env"), None);
    assert_eq!(w.b.read_file("demo", "node_modules/dep/index.js"), None);
    w.b.write_file("demo", ".env", "TOKEN=b");
    w.a.write("demo", "v2");
    w.both();
    assert_eq!(w.b.read("demo"), some("v2"));
    assert_eq!(w.b.read_file("demo", ".env"), some("TOKEN=b"));
}

#[test]
fn pull_mode_never_publishes() {
    let mut w = World::new();
    w.b.config["mode"] = json!("pull");
    w.a.write("demo", "v1");
    w.b.write("perso", "v1");
    w.both();
    w.b.write("demo", "bidouille");
    w.b.sync();
    w.a.sync();
    assert_eq!(w.b.read("demo"), some("v1"));
    assert_eq!(w.b.read("perso"), some("v1"));
    assert_eq!(w.a.read("perso"), None);
}

#[test]
fn push_mode_never_installs() {
    let mut w = World::new();
    w.a.config["mode"] = json!("push");
    w.b.write("from-b", "v1");
    w.b.sync();
    w.a.write("from-a", "v1");
    w.a.sync();
    assert_eq!(w.a.read("from-b"), None);
    w.b.sync();
    assert_eq!(w.b.read("from-a"), some("v1"));
    assert_eq!(w.b.read("from-b"), some("v1"));
}

#[test]
fn missing_folder_is_not_an_uninstall() {
    let w = World::new();
    w.a.write("demo", "v1");
    w.both();
    files::remove_tree(&w.a.skills).unwrap();
    w.both();
    assert_eq!(w.b.read("demo"), some("v1"));
}

#[test]
fn mass_deletion_is_blocked() {
    let w = World::new();
    for i in 0..8 {
        w.a.write(&format!("s{i}"), "v1");
    }
    w.both();
    for i in 0..8 {
        w.a.delete(&format!("s{i}"));
    }
    assert!(sync(&w.a.context, &w.a.config, Options::default()).is_err());
    w.b.sync();
    assert_eq!(w.b.read("s0"), some("v1"));
    let allow = Options {
        allow_mass_delete: true,
        ..Options::default()
    };
    sync(&w.a.context, &w.a.config, allow).unwrap();
    sync(&w.b.context, &w.b.config, allow).unwrap();
    assert_eq!(w.b.read("s0"), None);
}

#[test]
fn dry_run_changes_nothing() {
    let w = World::new();
    w.a.write("demo", "v1");
    w.a.sync();
    let dry = Options {
        dry_run: true,
        ..Options::default()
    };
    let changes = sync(&w.b.context, &w.b.config, dry).unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].action, Action::Pull);
    assert_eq!(w.b.read("demo"), None);
}

#[test]
fn broken_link_is_left_alone() {
    let w = World::new();
    w.a.write("demo", "v1");
    w.both();
    w.a.delete("demo");
    let missing = w.base.0.join("nulle-part");
    fs::create_dir_all(&missing).unwrap();
    files::make_link(&missing, &w.a.skills.join("demo")).unwrap();
    fs::remove_dir(&missing).unwrap();
    w.both();
    assert_eq!(w.b.read("demo"), some("v1"));
}

#[test]
fn same_size_and_date_is_still_sent() {
    let w = World::new();
    w.a.write("demo", "v1");
    w.a.sync();
    std::thread::sleep(Duration::from_millis(1100));
    w.a.sync();
    let stored = w.a.context.home.join("repo/skills/claude/demo/SKILL.md");
    let date: SystemTime = fs::metadata(stored).unwrap().modified().unwrap();
    w.a.write("demo", "v2");
    let file = fs::File::options()
        .write(true)
        .open(w.a.skills.join("demo/SKILL.md"))
        .unwrap();
    file.set_modified(date).unwrap();
    drop(file);
    w.a.sync();
    w.b.sync();
    assert_eq!(w.b.read("demo"), some("v2"));
}

#[test]
fn restore_deleted_skill_from_repo() {
    let w = World::new();
    w.a.write("demo", "précieux\r\n");
    w.a.write_file("demo", "refs/notes.md", "x");
    w.both();
    w.a.delete("demo");
    w.both();
    assert_eq!(restore(&w.b.context, &w.b.config, None).unwrap(), ["demo"]);
    restore(&w.b.context, &w.b.config, Some("demo")).unwrap();
    w.b.sync();
    w.a.sync();
    for pc in [&w.a, &w.b] {
        assert_eq!(pc.read("demo"), some("précieux\r\n"));
        assert_eq!(pc.read_file("demo", "refs/notes.md"), some("x"));
    }
}

#[test]
fn changing_repo_never_deletes() {
    let mut w = World::new();
    w.a.write("demo", "v1");
    w.a.sync();
    let other = w.base.0.join("other.git");
    bare(&other);
    w.a.config["repo"] = json!(other);
    w.a.sync();
    assert_eq!(w.a.read("demo"), some("v1"));
}

#[test]
fn lockfile_conflict_is_backed_up() {
    let w = World::new();
    let lock =
        |v: &str| json!({"version": 3, "skills": {"demo": {"skillFolderHash": v}}}).to_string();
    fs::write(&w.a.lock, lock("de A")).unwrap();
    w.a.sync();
    fs::write(&w.b.lock, lock("de B")).unwrap();
    assert!(w
        .b
        .sync()
        .iter()
        .any(|c| c.collection == "lockfile" && c.action == Action::Conflict));
    let stamp = fs::read_dir(w.b.context.home.join("backups"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_eq!(
        fs::read_to_string(stamp.join("lockfile/lock.json")).unwrap(),
        lock("de B")
    );
}

#[test]
fn lockfile_entries_follow() {
    let w = World::new();
    let entry = json!({"source": "x/y", "skillFolderHash": "1", "updatedAt": "hier"});
    let skills = |path: &Path| -> Value {
        let text = fs::read_to_string(path).unwrap();
        skillsync_core::serde_json::from_str::<Value>(&text).unwrap()["skills"].clone()
    };
    fs::write(
        &w.a.lock,
        json!({"version": 3, "skills": {"demo": entry}}).to_string(),
    )
    .unwrap();
    w.both();
    assert_eq!(skills(&w.b.lock)["demo"], entry);
    fs::write(&w.a.lock, json!({"version": 3, "skills": {}}).to_string()).unwrap();
    w.both();
    assert_eq!(skills(&w.b.lock), json!({}));
}

#[test]
fn link_is_recreated_and_follows_updates() {
    let w = World::linked();
    w.both();
    assert!(files::is_link(&w.b.skills.join("demo")));
    fs::write(w.b.agents.join("demo/SKILL.md"), "v2").unwrap();
    assert_eq!(w.b.read("demo"), some("v2"));
    w.both();
    w.b.sync();
    w.a.sync();
    assert!(files::is_link(&w.a.skills.join("demo")));
    assert_eq!(w.a.read("demo"), some("v2"));
}

#[test]
fn uninstall_removes_link_and_target() {
    let w = World::linked();
    w.both();
    w.a.delete("demo");
    files::remove_tree(&w.a.agents.join("demo")).unwrap();
    w.both();
    assert!(!files::exists_or_link(&w.b.skills.join("demo")));
    assert!(!w.b.agents.join("demo").exists());
}

#[test]
fn restore_brings_back_link_and_target() {
    let w = World::linked();
    w.both();
    w.a.delete("demo");
    files::remove_tree(&w.a.agents.join("demo")).unwrap();
    w.both();
    restore(&w.a.context, &w.a.config, Some("demo")).unwrap();
    w.a.sync();
    w.b.sync();
    assert!(files::is_link(&w.b.skills.join("demo")));
    assert_eq!(w.b.read("demo"), some("v1"));
}

#[test]
fn existing_copy_is_replaced_by_link() {
    let w = World::linked();
    w.b.write("demo", "vieille copie");
    w.both();
    assert!(files::is_link(&w.b.skills.join("demo")));
    assert_eq!(w.b.read("demo"), some("v1"));
}

#[test]
fn link_replaced_by_real_folder_keeps_target() {
    let w = World::linked();
    w.both();
    w.a.delete("demo");
    w.a.write("demo", "autonome");
    w.both();
    assert!(!files::is_link(&w.b.skills.join("demo")));
    assert_eq!(w.b.read("demo"), some("autonome"));
    assert_eq!(
        fs::read_to_string(w.b.agents.join("demo/SKILL.md")).unwrap(),
        "v1"
    );
}

#[test]
fn lockfile_json_matches_python() {
    let value = json!({"b": "é \u{7f} \"q\" \\ \n 😀", "a": [1, true, null, {}]});
    assert_eq!(
        files::python_json(&value),
        r#"{"a": [1, true, null, {}], "b": "\u00e9 \u007f \"q\" \\ \n \ud83d\ude00"}"#
    );
}

#[test]
fn lock_is_exclusive_and_released() {
    let w = World::new();
    let first = w.a.context.lock().unwrap();
    assert!(w.a.context.lock().is_err());
    drop(first);
    w.a.context.lock().unwrap();
}

/// Commite directement dans le dépôt distant, comme le ferait un dépôt trafiqué.
fn tamper(base: &Path, remote: &Path, file: &str, content: &str) {
    let work = base.join("tamper");
    let git = |args: &[&str], dir: &Path| {
        let status = Command::new("git")
            .current_dir(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@localhost"])
            .args(args)
            .status()
            .unwrap();
        assert!(status.success());
    };
    git(
        &[
            "clone",
            "-q",
            remote.to_str().unwrap(),
            work.to_str().unwrap(),
        ],
        base,
    );
    fs::create_dir_all(work.join(file).parent().unwrap()).unwrap();
    fs::write(work.join(file), content).unwrap();
    git(&["add", "-A"], &work);
    git(&["commit", "-qm", "tamper"], &work);
    git(&["push", "-q", "origin", "HEAD:main"], &work);
}

#[test]
fn repo_names_never_escape_the_skills_folder() {
    let world = World::new();
    world.a.write("demo", "v1");
    world.a.sync();
    world.b.sync();
    let pc_home = world.b.skills.parent().unwrap().to_path_buf();
    fs::write(pc_home.join("precieux.txt"), "intact").unwrap();
    tamper(
        &world.base.0,
        &world.base.0.join("remote.git"),
        "links/claude.json",
        r#"{"..": "claude/demo", "../dehors": "claude/demo"}"#,
    );
    let _ = sync(&world.b.context, &world.b.config, Options::default());
    assert_eq!(
        fs::read_to_string(pc_home.join("precieux.txt")).unwrap(),
        "intact"
    );
    assert!(!files::exists_or_link(&pc_home.join("dehors")));
    assert!(!files::is_link(&pc_home));
}

#[test]
fn removing_never_follows_links() {
    let world = World::new();
    let outside = world.base.0.join("outside");
    let inside = world.base.0.join("inside");
    fs::create_dir_all(&outside).unwrap();
    fs::create_dir_all(&inside).unwrap();
    fs::write(outside.join("keep.txt"), "keep").unwrap();
    files::make_link(&outside, &inside.join("nested")).unwrap();
    files::make_link(&outside, &world.base.0.join("direct")).unwrap();
    files::remove_tree(&inside).unwrap();
    let _ = files::remove_tree(&world.base.0.join("direct"));
    assert!(outside.join("keep.txt").is_file());
}

#[test]
fn expand_is_a_single_pass() {
    std::env::set_var("SKILLSYNC_T1", "a/$SKILLSYNC_T2");
    std::env::set_var("SKILLSYNC_T2", "b");
    let got = |text: &str| files::expand(text).to_string_lossy().into_owned();
    assert_eq!(got("$SKILLSYNC_T1/x"), "a/$SKILLSYNC_T2/x");
    assert_eq!(got("${SKILLSYNC_T2}/$SKILLSYNC_T2"), "b/b");
    assert_eq!(got("$SKILLSYNC_ABSENT/x"), "$SKILLSYNC_ABSENT/x");
    assert_eq!(got("~alice/x"), "~alice/x");
    assert!(!got("~/x").starts_with('~'));
}

#[test]
fn cron_line_cannot_be_injected() {
    let line = skillsync_core::setup::cron_line("t", "/a:/b", "/o'x/$(id)", "/h/100%", 15).unwrap();
    assert_eq!(
        line,
        r"*/15 * * * * PATH='/a:/b' '/o'\''x/$(id)' --home '/h/100\%' sync >/dev/null 2>&1 # t"
    );
    assert!(skillsync_core::setup::cron_line("t", "a\nb", "p", "h", 15).is_err());
}
