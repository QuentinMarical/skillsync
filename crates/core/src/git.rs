//! Appels à git et à GitHub CLI.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::{fail, files, Context, Result};

pub const NO_WINDOW: u32 = 0x0800_0000;
const TIMEOUT: Duration = Duration::from_secs(600);

pub struct Output {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

pub fn which(name: &str) -> Option<PathBuf> {
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(&file))
        .find(|path| path.is_file())
}

fn drain(pipe: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut bytes);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

pub fn run(
    program: &str,
    args: &[&str],
    cwd: Option<&Path>,
    env: &[(String, String)],
) -> Result<Output> {
    let mut command = Command::new(program);
    command
        .args(args)
        .envs(env.iter().cloned())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, NO_WINDOW);
    let Ok(mut child) = command.spawn() else {
        return fail(format!("commande introuvable : {program}"));
    };
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() > TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return fail(format!("{program} ne répond pas, abandon"));
        }
        std::thread::sleep(Duration::from_millis(15));
    };
    Ok(Output {
        success: status.success(),
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
}

pub fn environment(config: &Value) -> Result<Vec<(String, String)>> {
    let mut env = vec![
        ("GIT_TERMINAL_PROMPT".to_string(), "0".to_string()),
        ("GCM_INTERACTIVE".to_string(), "never".to_string()),
    ];
    if let Some(user) = config["gh_user"].as_str() {
        let token = run("gh", &["auth", "token", "--user", user], None, &[])?;
        if !token.success {
            return fail(format!("compte GitHub CLI inconnu : {user}"));
        }
        env.push(("GH_TOKEN".to_string(), token.stdout.trim().to_string()));
    }
    Ok(env)
}

/// Copie de travail du dépôt de données, dans `~/.skillsync/repo`.
pub struct Repo {
    pub url: String,
    pub path: PathBuf,
    env: Vec<(String, String)>,
    options: Vec<&'static str>,
}

impl Repo {
    pub fn new(context: &Context, config: &Value) -> Result<Self> {
        let Some(url) = config["repo"].as_str() else {
            return fail("aucun dépôt configuré : lancez `skillsync init`");
        };
        let mut options = vec![
            "-c",
            "core.longpaths=true",
            "-c",
            "core.autocrlf=false",
            "-c",
            "commit.gpgsign=false",
        ];
        // Sur un PC neuf, git ne sait pas s'authentifier : on passe par GitHub CLI,
        // pour ce lancement seulement.
        let github = url.starts_with("https://github.com/") && which("gh").is_some();
        if config["gh_user"].is_string() || github {
            options.extend([
                "-c",
                "credential.helper=",
                "-c",
                "credential.helper=!gh auth git-credential",
            ]);
        }
        Ok(Repo {
            url: url.to_string(),
            path: context.home.join("repo"),
            env: environment(config)?,
            options,
        })
    }

    pub fn try_git(&self, args: &[&str]) -> Result<Output> {
        let all: Vec<&str> = self
            .options
            .iter()
            .copied()
            .chain(args.iter().copied())
            .collect();
        run("git", &all, Some(&self.path), &self.env)
    }

    pub fn git(&self, args: &[&str]) -> Result<String> {
        let output = self.try_git(args)?;
        if !output.success {
            return fail(format!(
                "git {} a échoué : {}",
                args[0],
                output.stderr.trim()
            ));
        }
        Ok(output.stdout)
    }

    pub fn has_head(&self) -> Result<bool> {
        Ok(self
            .try_git(&["rev-parse", "--verify", "--quiet", "HEAD"])?
            .success)
    }

    /// Clone au besoin, puis aligne exactement la copie locale sur le dépôt distant.
    pub fn refresh(&self) -> Result<()> {
        if self.path.join(".git").is_dir() {
            let current = self.try_git(&["remote", "get-url", "origin"])?;
            if current.stdout.trim() != self.url {
                files::remove_tree(&self.path)?;
            }
        }
        if !self.path.join(".git").is_dir() {
            let parent = self.path.parent().unwrap_or(Path::new("."));
            std::fs::create_dir_all(parent)?;
            let target = self.path.to_string_lossy();
            let mut args = self.options.clone();
            args.extend(["clone", "--quiet", &self.url, &target]);
            let cloned = run("git", &args, None, &self.env)?;
            if !cloned.success {
                return fail(format!("git clone a échoué : {}", cloned.stderr.trim()));
            }
            let host = hostname();
            self.git(&["config", "user.name", &format!("skillsync ({host})")])?;
            self.git(&["config", "user.email", "skillsync@localhost"])?;
        }
        self.git(&["fetch", "--quiet", "--prune", "origin"])?;
        if self
            .try_git(&["rev-parse", "--verify", "--quiet", "origin/main"])?
            .success
        {
            self.git(&[
                "checkout",
                "--quiet",
                "--force",
                "-B",
                "main",
                "origin/main",
            ])?;
        } else {
            self.git(&["symbolic-ref", "HEAD", "refs/heads/main"])?;
        }
        self.git(&["clean", "-qfdx"])?;
        let attributes = self.path.join(".gitattributes");
        if !attributes.exists() {
            std::fs::write(attributes, "* -text\n")?;
        }
        Ok(())
    }

    /// Commit et push. `false` si un autre PC a poussé entre-temps.
    pub fn publish(&self, message: &str, changed: bool) -> Result<bool> {
        if changed {
            // La copie garde la date d'origine : on vide l'index pour que git relise les contenus.
            self.git(&["rm", "-r", "--quiet", "--cached", "--ignore-unmatch", "."])?;
        }
        self.git(&["add", "--all", "--force"])?;
        if !self.git(&["status", "--porcelain"])?.trim().is_empty() {
            self.git(&["commit", "--quiet", "-m", message])?;
        }
        if !self.has_head()? {
            return Ok(true);
        }
        let pushed = self.try_git(&["push", "--quiet", "origin", "HEAD:main"])?;
        if pushed.success {
            return Ok(true);
        }
        let conflict = ["rejected", "non-fast-forward", "fetch first"];
        if conflict.iter().any(|word| pushed.stderr.contains(word)) {
            return Ok(false);
        }
        fail(format!("git push a échoué : {}", pushed.stderr.trim()))
    }
}

pub fn hostname() -> String {
    std::env::var("COMPUTERNAME")
        .ok()
        .or_else(|| {
            run("hostname", &[], None, &[])
                .ok()
                .map(|o| o.stdout.trim().to_string())
        })
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "pc".to_string())
}
