use std::fs;

use skillsync_core::serde_json::json;
use skillsync_core::share;

#[test]
fn lines_are_safe_to_paste() {
    let line = share::command_line("a/b", &["x".into(), "Deux mots".into()]).unwrap();
    assert_eq!(
        line,
        r#"npx skills add a/b --skill x --skill "Deux mots" -g"#
    );
    for bad in ["$(id)", "a;b", "a\"b", "a`b", "-y", "a\nb", ""] {
        assert!(
            share::command_line("a/b", &[bad.into()]).is_err(),
            "{bad:?}"
        );
    }
    for bad in ["a/b;c", "ab", "a/b/c", "-a/b", "a b/c"] {
        assert!(share::command_line(bad, &["x".into()]).is_err(), "{bad:?}");
    }
}

#[test]
fn invisible_characters_and_hostile_paths_are_refused() {
    for bad in ["a\u{202e}b", "a\u{00a0}b", "a\u{200b}b", "a\u{7}b"] {
        assert!(
            share::command_line("a/b", &[bad.into()]).is_err(),
            "{bad:?}"
        );
    }
    assert!(share::command_line("a/b", &["Résumé".into()]).is_ok());
    assert!(share::safe_path("skills/x/SKILL.md"));
    for bad in ["../x", "a/../b", "/a", "a?ref=x", "a#b", "a%2e%2e/b", ""] {
        assert!(!share::safe_path(bad), "{bad:?}");
    }
}

#[test]
fn lists_titles_and_sources_and_hides_secrets() {
    let base = std::env::temp_dir().join(format!("skillsync-share-{}", std::process::id()));
    let skill = base.join("skills/dossier");
    fs::create_dir_all(&skill).unwrap();
    fs::write(
        skill.join("SKILL.md"),
        "---\nname: Mon titre\ndescription: d\n---\n",
    )
    .unwrap();
    fs::write(skill.join(".env"), "SECRET=1").unwrap();
    let lock = base.join("lock.json");
    fs::write(
        &lock,
        r#"{"skills":{"Mon titre":{"source":"a/b","sourceType":"github","skillPath":"x/SKILL.md"}}}"#,
    )
    .unwrap();
    let config = json!({"roots": {"claude": base.join("skills")}, "lockfile": lock});
    let found = share::list(&config).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].title, "Mon titre");
    assert_eq!(found[0].source, Some(("a/b".into(), "x/SKILL.md".into())));
    let files = share::preview(&config, &["dossier".into()]).unwrap();
    assert_eq!(files, ["dossier/SKILL.md"]);
    fs::remove_dir_all(base).unwrap();
}
