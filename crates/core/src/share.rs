//! Partage d'un ou plusieurs skills sous forme de lignes `npx skills add` à coller.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::git::{environment, run, which};
use crate::{engine, fail, files, Context, Result};

/// Dépôt public où partent les skills sans source publique.
pub const SHARE_REPO: &str = "skills-partage";

#[derive(Clone, Debug)]
pub struct Skill {
    /// Nom du dossier : c'est lui qu'on donne aux commandes.
    pub folder: String,
    /// Nom de l'en-tête `SKILL.md`, attendu par `npx skills --skill`.
    pub title: String,
    pub path: PathBuf,
    /// `propriétaire/dépôt` GitHub et chemin du `SKILL.md`, d'après le lockfile.
    pub source: Option<(String, String)>,
}

#[derive(Default, Debug)]
pub struct Lines {
    /// Une ligne par source publique.
    pub lines: Vec<String>,
    /// Skills sans source publique : les partager demande de les publier.
    pub local: Vec<String>,
}

fn title(skill: &Path) -> Option<String> {
    let text = fs::read_to_string(skill.join("SKILL.md")).ok()?;
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    let name = lines
        .take_while(|line| line.trim() != "---")
        .find_map(|line| line.strip_prefix("name:"))?;
    Some(name.trim().trim_matches(['"', '\'']).to_string()).filter(|name| !name.is_empty())
}

/// Les skills de ce PC, un seul par nom de dossier.
pub fn list(config: &Value) -> Result<Vec<Skill>> {
    let lockfile = config["lockfile"]
        .as_str()
        .unwrap_or(crate::setup::DEFAULT_LOCKFILE);
    let lock = files::read_json(&files::expand(lockfile))?.unwrap_or_default();
    let mut found: BTreeMap<String, Skill> = BTreeMap::new();
    for root in engine::roots(config).values() {
        for entry in fs::read_dir(root).into_iter().flatten().flatten() {
            let folder = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            if !files::safe_name(&folder) || !path.join("SKILL.md").is_file() {
                continue;
            }
            let title = title(&path).unwrap_or_else(|| folder.clone());
            let entry = [&title, &folder]
                .iter()
                .map(|key| &lock["skills"][key.as_str()])
                .find(|entry| entry["sourceType"] == "github");
            let source = entry.and_then(|entry| {
                Some((
                    entry["source"].as_str()?.to_string(),
                    entry["skillPath"].as_str()?.to_string(),
                ))
            });
            found.entry(folder.clone()).or_insert(Skill {
                folder,
                title,
                path,
                source,
            });
        }
    }
    Ok(found.into_values().collect())
}

fn select(config: &Value, names: &[String]) -> Result<Vec<Skill>> {
    let all = list(config)?;
    names
        .iter()
        .map(|name| match all.iter().find(|s| &s.folder == name) {
            Some(skill) => Ok(skill.clone()),
            None => fail(format!("aucun skill nommé « {name} » sur ce PC")),
        })
        .collect()
}

/// Une ligne sera collée dans un terminal : rien qui puisse y être interprété.
fn argument(name: &str) -> Result<String> {
    let allowed = |c: char| c.is_alphanumeric() || " -_.:+()".contains(c);
    if name.is_empty() || name.starts_with('-') || !name.chars().all(allowed) {
        return fail(format!("nom de skill refusé pour le partage : {name:?}"));
    }
    Ok(
        if name
            .chars()
            .all(|c| c.is_alphanumeric() || "-_.".contains(c))
        {
            name.to_string()
        } else {
            format!("\"{name}\"")
        },
    )
}

fn repository(source: &str) -> bool {
    let part = |p: &str| {
        !p.is_empty()
            && !p.starts_with('-')
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    matches!(source.split_once('/'), Some((owner, repo)) if part(owner) && part(repo))
}

pub fn command_line(source: &str, titles: &[String]) -> Result<String> {
    if !repository(source) {
        return fail(format!("source refusée : {source:?}"));
    }
    let mut line = format!("npx skills add {source}");
    for title in titles {
        line.push_str(&format!(" --skill {}", argument(title)?));
    }
    Ok(line + " -g")
}

fn gh(args: &[&str], env: &[(String, String)]) -> Result<Option<String>> {
    if which("gh").is_none() {
        return fail("GitHub CLI est nécessaire pour partager");
    }
    let output = run("gh", args, None, env)?;
    Ok(output.success.then(|| output.stdout.trim().to_string()))
}

/// Le chemin vient du lockfile : il ne doit pas changer la requête envoyée à GitHub.
pub fn safe_path(path: &str) -> bool {
    !path.is_empty()
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
        && !path.contains(|c: char| c.is_control() || "?#%\\".contains(c))
}

/// La source est-elle publique et contient-elle toujours ce skill ?
fn online(source: &str, path: &str, env: &[(String, String)]) -> Result<bool> {
    if !repository(source) || !safe_path(path) {
        return Ok(false);
    }
    let visibility = gh(
        &["api", &format!("repos/{source}"), "-q", ".visibility"],
        env,
    )?;
    Ok(visibility.as_deref() == Some("public")
        && gh(
            &[
                "api",
                &format!("repos/{source}/contents/{path}"),
                "-q",
                ".path",
            ],
            env,
        )?
        .is_some())
}

/// Lignes pour les skills qui ont une source publique ; les autres sont listés à part.
pub fn lines(config: &Value, names: &[String]) -> Result<Lines> {
    let env = environment(config)?;
    let mut by_source: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut result = Lines::default();
    for skill in select(config, names)? {
        match &skill.source {
            Some((source, path)) if online(source, path, &env)? => {
                by_source
                    .entry(source.clone())
                    .or_default()
                    .push(skill.title);
            }
            _ => result.local.push(skill.folder),
        }
    }
    for (source, titles) in by_source {
        result.lines.push(command_line(&source, &titles)?);
    }
    Ok(result)
}

/// Les fichiers qui deviendraient publics, à montrer avant de publier.
pub fn preview(config: &Value, names: &[String]) -> Result<Vec<String>> {
    let mut all = Vec::new();
    for skill in select(config, names)? {
        for file in files::skill_files(&skill.path)?.into_keys() {
            all.push(format!("{}/{file}", skill.folder));
        }
    }
    Ok(all)
}

/// Publie les skills dans le dépôt public du compte. L'appelant a déjà obtenu la confirmation.
pub fn publish(context: &Context, config: &Value, names: &[String]) -> Result<String> {
    let skills = select(config, names)?;
    let titles: Vec<String> = skills.iter().map(|s| s.title.clone()).collect();
    for title in &titles {
        argument(title)?;
    }
    let env = environment(config)?;
    let Some(user) = gh(&["api", "user", "-q", ".login"], &env)? else {
        return fail("GitHub CLI non connecté : lancez `gh auth login`");
    };
    let repo = format!("{user}/{SHARE_REPO}");
    match gh(
        &["api", &format!("repos/{repo}"), "-q", ".visibility"],
        &env,
    )? {
        Some(visibility) if visibility != "public" => {
            return fail(format!("{repo} existe mais n'est pas public"));
        }
        Some(_) => {}
        None => {
            let description = "Skills partagés avec SkillSync";
            let created = gh(
                &[
                    "repo",
                    "create",
                    &repo,
                    "--public",
                    "--description",
                    description,
                ],
                &env,
            )?;
            if created.is_none() {
                return fail(format!("création de {repo} impossible"));
            }
        }
    }
    let work = context.home.join("share");
    files::remove_tree(&work)?;
    let pushed = push(&work, &repo, &skills, &env);
    let cleaned = files::remove_tree(&work);
    pushed?;
    cleaned?;
    context.log(&format!(
        "partagé publiquement dans {repo} : {}",
        names.join(", ")
    ));
    command_line(&repo, &titles)
}

fn push(work: &Path, repo: &str, skills: &[Skill], env: &[(String, String)]) -> Result<()> {
    let url = format!("https://github.com/{repo}.git");
    let git = |args: &[&str], dir: Option<&Path>| -> Result<()> {
        let mut all = vec![
            "-c",
            "core.longpaths=true",
            "-c",
            "core.autocrlf=false",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "credential.helper=",
            "-c",
            "credential.helper=!gh auth git-credential",
            "-c",
            "user.name=SkillSync",
            "-c",
            "user.email=skillsync@localhost",
        ];
        all.extend_from_slice(args);
        let output = run("git", &all, dir, env)?;
        if output.success {
            Ok(())
        } else {
            fail(format!(
                "git {} a échoué : {}",
                args[0],
                output.stderr.trim()
            ))
        }
    };
    git(&["clone", "--quiet", &url, &work.to_string_lossy()], None)?;
    for skill in skills {
        files::mirror(&skill.path, &work.join("skills").join(&skill.folder))?;
    }
    git(&["add", "-A"], Some(work))?;
    if !run("git", &["status", "--porcelain"], Some(work), &[])?
        .stdout
        .trim()
        .is_empty()
    {
        git(
            &["commit", "--quiet", "-m", "Partage de skills"],
            Some(work),
        )?;
        git(&["push", "--quiet", "origin", "HEAD:main"], Some(work))?;
    }
    Ok(())
}
