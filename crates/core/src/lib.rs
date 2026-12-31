//! Cœur de SkillSync : mêmes règles et mêmes formats que la version Python.

mod engine;
pub mod files;
pub mod git;
pub mod setup;
pub mod share;

use std::fmt;
use std::fs;
use std::io::Write;
use std::path::PathBuf;

pub use serde_json;

pub use engine::{decide, restore, sync, Action, Change, Mode, Options};

#[derive(Debug)]
pub struct Error(pub String);

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Error(error.to_string())
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Error(format!("JSON illisible : {error}"))
    }
}

pub fn fail<T>(message: impl Into<String>) -> Result<T> {
    Err(Error(message.into()))
}

/// Dossier de travail (`~/.skillsync`) et journal.
pub struct Context {
    pub home: PathBuf,
    /// Recopier le journal sur la sortie d'erreur (ligne de commande).
    pub echo: bool,
}

impl Context {
    pub fn new(home: PathBuf, echo: bool) -> Self {
        Context { home, echo }
    }

    pub fn default_home() -> PathBuf {
        std::env::var_os("SKILLSYNC_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| files::user_home().join(".skillsync"))
    }

    pub fn log(&self, message: &str) {
        if self.echo {
            let _ = writeln!(std::io::stderr(), "{message}");
        }
        let path = self.home.join("skillsync.log");
        if fs::metadata(&path).is_ok_and(|m| m.len() > 500_000) {
            let _ = fs::rename(&path, self.home.join("skillsync.log.1"));
        }
        let _ = fs::create_dir_all(&self.home);
        if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(file, "{} {message}", files::timestamp("-", " ", ":"));
        }
    }

    /// Empêche deux synchros simultanées ; le verrou tient tant que le fichier est ouvert.
    pub fn lock(&self) -> Result<fs::File> {
        fs::create_dir_all(&self.home)?;
        // `read` : sous Windows, un fichier ouvert en ajout seul ne peut pas être verrouillé.
        let file = fs::OpenOptions::new()
            .read(true)
            .create(true)
            .append(true)
            .open(self.home.join("sync.lock"))?;
        match file.try_lock() {
            Ok(()) => Ok(file),
            Err(fs::TryLockError::WouldBlock) => fail("une synchronisation est déjà en cours"),
            Err(fs::TryLockError::Error(error)) => fail(format!("verrou impossible : {error}")),
        }
    }
}
