// Sans console : la tâche planifiée ne fait clignoter aucune fenêtre.
#![windows_subsystem = "windows"]

fn main() -> std::process::ExitCode {
    skillsync_cli::run(false)
}
