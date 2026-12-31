//! Fichiers, empreintes, liens et JSON.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::Result;

/// Empreinte d'un lien entre racines : `link:<racine>/<skill>`.
pub const LINK: &str = "link:";

const IGNORED_DIRS: [&str; 5] = [".git", "node_modules", "__pycache__", ".venv", "venv"];
const IGNORED_FILES: [&str; 4] = [".DS_Store", "Thumbs.db", "desktop.ini", ".env"];
const IGNORED_SUFFIXES: [&str; 4] = [".pyc", ".pyo", ".pem", ".key"];
const SHARED_ENV_FILES: [&str; 3] = [".env.example", ".env.sample", ".env.template"];

pub type Hashes = BTreeMap<String, String>;
pub type Roots = BTreeMap<String, PathBuf>;

pub fn user_home() -> PathBuf {
    let key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(key).map(PathBuf::from).unwrap_or_default()
}

/// `~`, `$VAR`, `${VAR}` (et `%VAR%` sous Windows), en une seule passe comme Python.
pub fn expand(text: &str) -> PathBuf {
    let home = user_home().display().to_string();
    let (mut out, mut rest) = match text.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => (home, rest),
        _ => (String::new(), text),
    };
    while let Some(at) = rest.find(['$', '%']) {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 1..];
        // (nom de la variable, longueur consommée après le `$` ou le `%`)
        let found = if rest[at..].starts_with('%') {
            let end = tail.find('%').filter(|_| cfg!(windows));
            end.map(|end| (&tail[..end], end + 1))
        } else if let Some(braced) = tail.strip_prefix('{') {
            braced.find('}').map(|end| (&braced[..end], end + 2))
        } else {
            let end = tail
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .unwrap_or(tail.len());
            (end > 0).then(|| (&tail[..end], end))
        };
        match found.and_then(|(name, used)| Some((std::env::var(name).ok()?, used))) {
            Some((value, used)) => {
                out.push_str(&value);
                rest = &tail[used..];
            }
            None => {
                out.push_str(&rest[at..at + 1]);
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    PathBuf::from(out)
}

/// Un nom venu du dépôt ne doit désigner qu'un élément à l'intérieur de sa racine.
pub fn safe_name(name: &str) -> bool {
    let windows = cfg!(windows) && (name.contains(':') || name.ends_with(['.', ' ']));
    !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\']) && !windows
}

pub fn ignored_file(name: &str) -> bool {
    if SHARED_ENV_FILES.contains(&name) {
        return false;
    }
    IGNORED_FILES.contains(&name)
        || name.starts_with(".env.")
        || IGNORED_SUFFIXES.iter().any(|suffix| name.ends_with(suffix))
}

/// {chemin relatif avec `/` : chemin complet} des fichiers synchronisables d'un skill.
pub fn skill_files(skill: &Path) -> io::Result<BTreeMap<String, PathBuf>> {
    fn walk(dir: &Path, prefix: &str, found: &mut BTreeMap<String, PathBuf>) -> io::Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            if path.is_dir() {
                let linked = entry.file_type()?.is_symlink();
                if !linked && !IGNORED_DIRS.contains(&name.as_str()) {
                    walk(&path, &format!("{prefix}{name}/"), found)?;
                }
            } else if !ignored_file(&name) {
                found.insert(format!("{prefix}{name}"), path);
            }
        }
        Ok(())
    }
    let mut found = BTreeMap::new();
    if skill.is_dir() {
        walk(skill, "", &mut found)?;
    }
    Ok(found)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn digest(skill: &Path) -> io::Result<Option<String>> {
    let files = skill_files(skill)?;
    if files.is_empty() {
        return Ok(None);
    }
    let mut total = Sha256::new();
    for (relative, full) in files {
        let content = hex(&Sha256::digest(fs::read(full)?));
        total.update(format!("{relative}\0{content}\n").as_bytes());
    }
    Ok(Some(hex(&total.finalize())))
}

pub fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

pub fn exists_or_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// Résout `.` et `..` sans toucher au disque.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

fn comparable(path: &Path) -> String {
    let real = fs::canonicalize(path).unwrap_or_else(|_| normalize(path));
    let text = real.to_string_lossy().into_owned();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text).to_string();
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text
    }
}

/// `link:<racine>/<skill>` si `entry` vise un skill d'une racine synchronisée.
pub fn internal_link(entry: &Path, roots: &Roots) -> Option<String> {
    if !is_link(entry) {
        return None;
    }
    let raw = fs::read_link(entry).ok()?.to_string_lossy().into_owned();
    let raw = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let target = normalize(&entry.parent()?.join(raw));
    let parent = comparable(target.parent()?);
    let name = target.file_name()?.to_string_lossy().into_owned();
    roots
        .iter()
        .find(|(_, root)| comparable(root) == parent)
        .map(|(root, _)| format!("{LINK}{root}/{name}"))
}

/// Jonction sous Windows (sans droits particuliers), lien symbolique relatif ailleurs.
pub fn make_link(target: &Path, path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    platform_link(target, path)
}

#[cfg(windows)]
fn platform_link(target: &Path, path: &Path) -> Result<()> {
    use std::os::windows::process::CommandExt;
    // Les chemins passent par des variables à expansion différée : cmd ne les réinterprète pas.
    let status = std::process::Command::new("cmd")
        .raw_arg(r#"/d /v:on /c mklink /J "!SKILLSYNC_LINK!" "!SKILLSYNC_TARGET!""#)
        .env("SKILLSYNC_LINK", std::path::absolute(path)?)
        .env("SKILLSYNC_TARGET", std::path::absolute(target)?)
        .creation_flags(crate::git::NO_WINDOW)
        .output()?;
    if status.status.success() {
        Ok(())
    } else {
        crate::fail(format!("jonction impossible : {}", path.display()))
    }
}

#[cfg(not(windows))]
fn platform_link(target: &Path, path: &Path) -> Result<()> {
    let from = fs::canonicalize(path.parent().unwrap_or(Path::new(".")))?;
    let to = fs::canonicalize(target)?;
    let common = from
        .components()
        .zip(to.components())
        .take_while(|(a, b)| a == b)
        .count();
    let mut relative: PathBuf = from.components().skip(common).map(|_| "..").collect();
    relative.extend(to.components().skip(common));
    std::os::unix::fs::symlink(relative, path)?;
    Ok(())
}

/// Retourne ({skill : empreinte}, {skills illisibles à ne surtout pas toucher}).
pub fn scan(root: &Path, roots: &Roots) -> io::Result<(Hashes, BTreeSet<String>)> {
    let (mut skills, mut unreadable) = (Hashes::new(), BTreeSet::new());
    if !root.is_dir() {
        return Ok((skills, unreadable));
    }
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        if name.starts_with('.') {
            continue;
        }
        if !path.is_dir() {
            if is_link(&path) {
                unreadable.insert(name); // lien cassé : surtout pas une désinstallation
            }
            continue;
        }
        let value = match internal_link(&path, roots) {
            Some(link) => Ok(Some(link)),
            None => digest(&path),
        };
        match value {
            Ok(Some(value)) => {
                skills.insert(name, value);
            }
            Ok(None) => {}
            Err(_) => {
                unreadable.insert(name);
            }
        }
    }
    Ok((skills, unreadable))
}

fn make_writable(path: &Path) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if meta.file_type().is_symlink() {
        return;
    }
    let mut permissions = meta.permissions();
    if permissions.readonly() {
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        let _ = fs::set_permissions(path, permissions);
    }
    if meta.is_dir() {
        for entry in fs::read_dir(path).into_iter().flatten().flatten() {
            make_writable(&entry.path());
        }
    }
}

/// Supprime un dossier, y compris les objets Git en lecture seule. Absent : rien à faire.
pub fn remove_tree(path: &Path) -> io::Result<()> {
    if !path.is_dir() {
        return Ok(());
    }
    if fs::remove_dir_all(path).is_ok() {
        return Ok(());
    }
    make_writable(path);
    fs::remove_dir_all(path)
}

/// Retire un skill. Pour un lien, on retire le lien, jamais le contenu qu'il vise.
pub fn remove_skill(path: &Path) -> io::Result<()> {
    if is_link(path) {
        return fs::remove_file(path).or_else(|_| fs::remove_dir(path));
    }
    remove_tree(path)
}

fn prune_empty_dirs(dir: &Path) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            prune_empty_dirs(&entry.path())?;
            if fs::read_dir(entry.path())?.next().is_none() {
                fs::remove_dir(entry.path())?;
            }
        }
    }
    Ok(())
}

/// Rend `destination` identique à `source`, sans toucher aux fichiers ignorés.
pub fn mirror(source: &Path, destination: &Path) -> io::Result<()> {
    let wanted = skill_files(source)?;
    fs::create_dir_all(destination)?;
    for (relative, full) in skill_files(destination)? {
        if !wanted.contains_key(&relative) {
            fs::remove_file(full)?;
        }
    }
    for (relative, full) in wanted {
        let target = destination.join(relative);
        if target.is_dir() {
            remove_tree(&target)?;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(full, target)?;
    }
    prune_empty_dirs(destination)
}

pub fn read_json(path: &Path) -> Result<Option<Value>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(serde_json::from_str(&text)?)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// Clés triées et indentation de 2, comme la version Python ; écriture atomique.
pub fn write_json(path: &Path, value: &Value) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, serde_json::to_string_pretty(value)? + "\n")?;
    fs::rename(temporary, path)?;
    Ok(())
}

/// Reproduit `json.dumps(value, sort_keys=True)` de Python, dont dépendent les empreintes.
pub fn python_json(value: &Value) -> String {
    fn string(text: &str, out: &mut String) {
        out.push('"');
        for unit in text.encode_utf16() {
            match unit {
                0x22 => out.push_str("\\\""),
                0x5c => out.push_str("\\\\"),
                0x0a => out.push_str("\\n"),
                0x0d => out.push_str("\\r"),
                0x09 => out.push_str("\\t"),
                0x08 => out.push_str("\\b"),
                0x0c => out.push_str("\\f"),
                0x20..=0x7e => out.push(unit as u8 as char),
                _ => out.push_str(&format!("\\u{unit:04x}")),
            }
        }
        out.push('"');
    }
    fn write(value: &Value, out: &mut String) {
        match value {
            Value::String(text) => string(text, out),
            Value::Array(items) => {
                out.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push_str(", ");
                    }
                    write(item, out);
                }
                out.push(']');
            }
            Value::Object(map) => {
                out.push('{');
                for (index, (key, item)) in map.iter().enumerate() {
                    if index > 0 {
                        out.push_str(", ");
                    }
                    string(key, out);
                    out.push_str(": ");
                    write(item, out);
                }
                out.push('}');
            }
            other => out.push_str(&other.to_string()),
        }
    }
    let mut out = String::new();
    write(value, &mut out);
    out
}

/// Date et heure UTC, sans dépendance (algorithme civil_from_days).
pub fn timestamp(date_separator: &str, middle: &str, time_separator: &str) -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default();
    let z = (seconds / 86_400) as i64 + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let (h, m, s) = (seconds / 3600 % 24, seconds / 60 % 60, seconds % 60);
    format!(
        "{year}{d}{month:02}{d}{day:02}{middle}{h:02}{t}{m:02}{t}{s:02}",
        d = date_separator,
        t = time_separator
    )
}
