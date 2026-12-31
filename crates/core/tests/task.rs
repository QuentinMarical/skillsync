//! Touche au planificateur Windows : à lancer à la main avec `cargo test -- --ignored`.
#![cfg(windows)]

use skillsync_core::{git, setup};

#[test]
#[ignore]
fn next_run_falls_on_a_quarter_hour() {
    let home = std::env::temp_dir().join("skillsync-task-test");
    let task = "SkillSync-test";
    setup::install_task(task, &std::env::current_exe().unwrap(), &home, 15).unwrap();
    let script = format!("(Get-ScheduledTaskInfo -TaskName {task}).NextRunTime.ToString('mm:ss')");
    let next = git::run(
        "powershell",
        &["-NoProfile", "-Command", &script],
        None,
        &[],
    )
    .unwrap();
    setup::uninstall_task(task).unwrap();
    let next = next.stdout.trim().to_string();
    assert!(
        ["00:00", "15:00", "30:00", "45:00"].contains(&next.as_str()),
        "{next}"
    );
}
