//! Ce que la fenêtre demande au cœur. Tout s'exécute hors du fil de l'interface.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::UNIX_EPOCH;

use skillsync_core::serde_json::{json, Value};
use skillsync_core::{self as core, files, git, setup, share, Context, Options, Result};
use tauri::{AppHandle, Emitter};

type Answer = std::result::Result<Value, String>;

fn context() -> Context {
    let home = Context::default_home();
    Context::new(std::path::absolute(&home).unwrap_or(home), false)
}

fn config(context: &Context) -> Result<Value> {
    Ok(files::read_json(&context.home.join("config.json"))?.unwrap_or_else(|| json!({})))
}

/// La tâche planifiée lance la version sans console installée à côté de l'application.
fn task_program() -> Result<PathBuf> {
    let program = std::env::current_exe()?.with_file_name(if cfg!(windows) {
        "skillsyncw.exe"
    } else {
        "skillsyncw"
    });
    if !program.is_file() {
        return core::fail(format!("programme absent : {}", program.display()));
    }
    Ok(program)
}

async fn background(work: impl FnOnce(Context) -> Result<Value> + Send + 'static) -> Answer {
    tauri::async_runtime::spawn_blocking(move || work(context()).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn overview() -> Answer {
    background(|context| {
        let config = config(&context)?;
        let log = std::fs::read_to_string(context.home.join("skillsync.log")).unwrap_or_default();
        // state.json est réécrit à chaque passage réussi.
        let last = std::fs::metadata(context.home.join("state.json"))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs());
        Ok(json!({
            "repo": config["repo"],
            "account": config["gh_user"],
            "mode": config["mode"].as_str().unwrap_or("both"),
            "interval": config["interval"].as_u64().unwrap_or(15),
            "enabled": setup::task_installed(setup::TASK_NAME),
            "last": last,
            "message": log
                .lines()
                .last()
                .and_then(|l| l.splitn(3, ' ').nth(2))
                .filter(|m| m.starts_with("erreur")),
        }))
    })
    .await
}

fn sync_once(context: &Context, config: &Value) -> Result<Value> {
    let _lock = context.lock()?;
    let changes = core::sync(context, config, Options::default())?;
    Ok(json!(changes.len()))
}

#[tauri::command]
pub async fn sync_now() -> Answer {
    background(|context| sync_once(&context, &config(&context)?)).await
}

#[tauri::command]
pub async fn skills() -> Answer {
    background(|context| {
        let list = share::list(&config(&context)?)?;
        Ok(list
            .iter()
            .map(|s| json!({"name": s.folder, "source": s.source.as_ref().map(|(src, _)| src)}))
            .collect())
    })
    .await
}

#[tauri::command]
pub async fn deleted() -> Answer {
    background(|context| {
        let _lock = context.lock()?;
        Ok(json!(core::restore(&context, &config(&context)?, None)?))
    })
    .await
}

#[tauri::command]
pub async fn restore(name: String) -> Answer {
    background(move |context| {
        let config = config(&context)?;
        {
            let _lock = context.lock()?;
            core::restore(&context, &config, Some(&name))?;
        }
        sync_once(&context, &config)
    })
    .await
}

#[tauri::command]
pub async fn save_settings(mode: String, interval: u32, enabled: bool) -> Answer {
    background(move |context| {
        if !["both", "push", "pull"].contains(&mode.as_str()) || !(1..=59).contains(&interval) {
            return core::fail("réglage invalide");
        }
        let mut config = config(&context)?;
        config["mode"] = mode.into();
        config["interval"] = interval.into();
        files::write_json(&context.home.join("config.json"), &config)?;
        if enabled {
            setup::install_task(setup::TASK_NAME, &task_program()?, &context.home, interval)?;
        } else if setup::task_installed(setup::TASK_NAME) {
            setup::uninstall_task(setup::TASK_NAME)?;
        }
        Ok(Value::Null)
    })
    .await
}

/// `gh auth login` : affiche le code à saisir, attend la validation, puis configure ce PC.
#[tauri::command]
pub async fn login(app: AppHandle) -> Answer {
    background(move |context| {
        let mut command = Command::new("gh");
        command
            .args([
                "auth",
                "login",
                "--hostname",
                "github.com",
                "--git-protocol",
                "https",
                "--web",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, git::NO_WINDOW);
        let Ok(mut child) = command.spawn() else {
            return core::fail("GitHub CLI est absent : relancez la commande d'installation");
        };
        if let Some(stderr) = child.stderr.take() {
            for line in BufReader::new(stderr).lines().map_while(|l| l.ok()) {
                if let Some(code) = line.split_once("one-time code:").map(|(_, c)| c.trim()) {
                    let _ = app.emit("login-code", code);
                    let mut open = Command::new(if cfg!(windows) {
                        "explorer"
                    } else {
                        "xdg-open"
                    });
                    let _ = open.arg("https://github.com/login/device").spawn();
                }
            }
        }
        if !child.wait()?.success() {
            return core::fail("connexion GitHub non terminée");
        }
        let stored = config(&context)?;
        let program = task_program()?;
        setup::init(
            &context,
            setup::Init {
                repo: None,
                mode: stored["mode"].as_str().unwrap_or("both"),
                interval: stored["interval"].as_u64().unwrap_or(15) as u32,
                gh_user: None,
                allow_public: false,
                task_program: Some(&program),
            },
        )?;
        Ok(Value::Null)
    })
    .await
}

#[tauri::command]
pub async fn share_lines(names: Vec<String>) -> Answer {
    background(move |context| {
        let result = share::lines(&config(&context)?, &names)?;
        Ok(json!({"lines": result.lines, "local": result.local}))
    })
    .await
}

#[tauri::command]
pub async fn share_preview(names: Vec<String>) -> Answer {
    background(move |context| Ok(json!(share::preview(&config(&context)?, &names)?))).await
}

/// La fenêtre n'appelle ceci qu'après avoir montré les fichiers et obtenu la confirmation.
#[tauri::command]
pub async fn share_publish(names: Vec<String>) -> Answer {
    background(move |context| Ok(json!(share::publish(&context, &config(&context)?, &names)?)))
        .await
}
