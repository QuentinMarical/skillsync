//! Configuration d'un PC : dépôt de données et synchro planifiée.

use std::path::Path;

use serde_json::{json, Map, Value};

use crate::git::{self, run, which};
use crate::{engine, fail, files, Context, Options, Result};

pub const TASK_NAME: &str = "SkillSync";
pub const DEFAULT_LOCKFILE: &str = "~/.agents/.skill-lock.json";

pub fn default_roots() -> Map<String, Value> {
    let mut roots = Map::new();
    roots.insert("claude".into(), json!("~/.claude/skills"));
    roots.insert("agents".into(), json!("~/.agents/skills"));
    roots.insert("codex".into(), json!("~/.codex/skills"));
    roots
}

pub struct Init<'a> {
    pub repo: Option<String>,
    pub mode: &'a str,
    pub interval: u32,
    pub gh_user: Option<String>,
    pub allow_public: bool,
    /// Programme à planifier ; `None` : pas de synchro automatique.
    pub task_program: Option<&'a Path>,
}

/// Configure ce PC, synchronise une fois puis planifie.
pub fn init(context: &Context, options: Init) -> Result<String> {
    let path = context.home.join("config.json");
    let mut config = files::read_json(&path)?.unwrap_or_else(|| json!({}));
    if let Some(user) = options.gh_user {
        config["gh_user"] = user.into();
    }
    let wanted = options
        .repo
        .or_else(|| config["repo"].as_str().map(String::from));
    config["repo"] =
        resolve_repo(context, wanted.as_deref(), &config, options.allow_public)?.into();
    config["mode"] = options.mode.into();
    config["interval"] = options.interval.into();
    if config.get("roots").is_none() {
        config["roots"] = default_roots().into();
    }
    if config.get("lockfile").is_none() {
        config["lockfile"] = DEFAULT_LOCKFILE.into();
    }
    files::write_json(&path, &config)?;
    {
        let _lock = context.lock()?;
        engine::sync(context, &config, Options::default())?;
    }
    if let Some(program) = options.task_program {
        install_task(TASK_NAME, program, &context.home, options.interval)?;
        context.log(&format!(
            "synchro automatique activée : toutes les {} minutes",
            options.interval
        ));
    }
    Ok(config["repo"].as_str().unwrap_or_default().to_string())
}

/// La synchro automatique est-elle planifiée ?
pub fn task_installed(task: &str) -> bool {
    let found = if cfg!(windows) {
        run("schtasks", &["/Query", "/TN", task], None, &[]).map(|o| o.success)
    } else {
        run("crontab", &["-l"], None, &[])
            .map(|o| o.stdout.lines().any(|l| l.ends_with(&format!("# {task}"))))
    };
    found.unwrap_or(false)
}

/// La tâche planifiée peut garder un PATH antérieur à l'installation de git ou de gh.
pub fn refresh_path() {
    if !cfg!(windows) || (which("git").is_some() && which("gh").is_some()) {
        return;
    }
    let script = "[Environment]::GetEnvironmentVariable('Path','Machine') + ';' + \
                  [Environment]::GetEnvironmentVariable('Path','User')";
    if let Ok(output) = run(
        "powershell",
        &["-NoProfile", "-NonInteractive", "-Command", script],
        None,
        &[],
    ) {
        let current = std::env::var("PATH").unwrap_or_default();
        std::env::set_var("PATH", format!("{current};{}", output.stdout.trim()));
    }
}

fn gh_json(args: &[&str], env: &[(String, String)]) -> Result<Option<Value>> {
    let output = run("gh", args, None, env)?;
    if !output.success || output.stdout.trim().is_empty() {
        return Ok(None);
    }
    Ok(Some(serde_json::from_str(&output.stdout)?))
}

/// Trouve ou crée le dépôt de données, et refuse qu'il soit public.
pub fn resolve_repo(
    context: &Context,
    wanted: Option<&str>,
    config: &Value,
    allow_public: bool,
) -> Result<String> {
    let env = git::environment(config)?;
    let given =
        wanted.filter(|w| w.contains("://") || w.starts_with("git@") || Path::new(w).exists());
    let name = match given {
        Some(url) => match url.split_once("github.com") {
            Some((_, rest)) if which("gh").is_some() => rest
                .trim_matches(['/', ':'])
                .trim_end_matches(".git")
                .to_string(),
            _ => return Ok(url.to_string()),
        },
        None => {
            if which("gh").is_none() {
                return fail("installez GitHub CLI puis `gh auth login`, ou passez --repo <url>");
            }
            let name = wanted.unwrap_or("skillsync-data");
            if name.contains('/') {
                name.to_string()
            } else {
                let Some(user) = gh_json(&["api", "user"], &env)? else {
                    return fail("GitHub CLI non connecté : lancez `gh auth login`");
                };
                format!("{}/{name}", user["login"].as_str().unwrap_or_default())
            }
        }
    };
    let Some(info) = gh_json(&["repo", "view", &name, "--json", "visibility,url"], &env)? else {
        let created = run(
            "gh",
            &[
                "repo",
                "create",
                &name,
                "--private",
                "--description",
                "Mes skills, synchronisés par SkillSync",
            ],
            None,
            &env,
        )?;
        if !created.success {
            return fail(format!(
                "création du dépôt impossible : {}",
                created.stderr.trim()
            ));
        }
        context.log(&format!("dépôt privé créé : {name}"));
        return Ok(format!("https://github.com/{name}.git"));
    };
    if info["visibility"] != "PRIVATE" && !allow_public {
        return fail(format!(
            "{name} est public : vos skills seraient visibles de tous. Choisissez un dépôt privé \
             (ou --allow-public en connaissance de cause)."
        ));
    }
    Ok(format!("{}.git", info["url"].as_str().unwrap_or_default()))
}

fn quote_powershell(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// Planifie `<program> --home <home> sync` à heure fixe (h00, h15, h30, h45 pour 15 minutes).
pub fn install_task(task: &str, program: &Path, home: &Path, minutes: u32) -> Result<()> {
    let program = program.to_string_lossy();
    let home = home.to_string_lossy();
    if cfg!(windows) {
        let arguments = format!("--home \"{home}\" sync");
        let command = format!(
            "$ErrorActionPreference='Stop';\
             $a=New-ScheduledTaskAction -Execute {} -Argument {};\
             $t=New-ScheduledTaskTrigger -Once -At (Get-Date).Date \
             -RepetitionInterval (New-TimeSpan -Minutes {minutes});\
             $s=New-ScheduledTaskSettingsSet -StartWhenAvailable -AllowStartIfOnBatteries \
             -DontStopIfGoingOnBatteries -MultipleInstances IgnoreNew;\
             Register-ScheduledTask -TaskName {} -Action $a -Trigger $t -Settings $s -Force | Out-Null",
            quote_powershell(&program),
            quote_powershell(&arguments),
            quote_powershell(task),
        );
        let done = run(
            "powershell",
            &["-NoProfile", "-NonInteractive", "-Command", &command],
            None,
            &[],
        )?;
        if !done.success {
            return fail(format!("planification impossible : {}", done.stderr.trim()));
        }
        Ok(())
    } else {
        let path = std::env::var("PATH").unwrap_or_default();
        let line = cron_line(task, &path, &program, &home, minutes)?;
        write_crontab(task, Some(line))
    }
}

/// Ligne crontab : chaque valeur entre apostrophes, et `%` échappé (cron le lit comme une fin de ligne).
pub fn cron_line(
    task: &str,
    path: &str,
    program: &str,
    home: &str,
    minutes: u32,
) -> Result<String> {
    let quote = |text: &str| -> Result<String> {
        if text.contains(['\n', '\r']) {
            return fail("planification impossible : retour à la ligne dans un chemin");
        }
        Ok(format!(
            "'{}'",
            text.replace('\'', r"'\''").replace('%', r"\%")
        ))
    };
    Ok(format!(
        "*/{minutes} * * * * PATH={} {} --home {} sync >/dev/null 2>&1 # {task}",
        quote(path)?,
        quote(program)?,
        quote(home)?
    ))
}

fn write_crontab(task: &str, line: Option<String>) -> Result<()> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let current = run("crontab", &["-l"], None, &[])?;
    let marker = format!("# {task}");
    let mut lines: Vec<&str> = current
        .stdout
        .lines()
        .filter(|l| !l.ends_with(&marker))
        .collect();
    if let Some(line) = line.as_deref() {
        lines.push(line);
    }
    let mut child = Command::new("crontab")
        .arg("-")
        .stdin(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all((lines.join("\n") + "\n").as_bytes())?;
    }
    if !child.wait()?.success() {
        return fail("crontab a refusé la planification");
    }
    Ok(())
}

pub fn uninstall_task(task: &str) -> Result<()> {
    if cfg!(windows) {
        run("schtasks", &["/Delete", "/TN", task, "/F"], None, &[])?;
        Ok(())
    } else {
        write_crontab(task, None)
    }
}
