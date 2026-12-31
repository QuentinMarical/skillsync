//! Ligne de commande, partagée par `skillsync` et `skillsyncw`.

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use skillsync_core::{self as engine, files, serde_json, setup, Context, Options, Result};

#[derive(Parser)]
#[command(
    name = "skillsync",
    version,
    about = "Synchronise vos skills entre plusieurs PC"
)]
struct Cli {
    /// Dossier de SkillSync (défaut : ~/.skillsync)
    #[arg(long, global = true)]
    home: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, Copy, ValueEnum)]
enum ModeArg {
    Both,
    Push,
    Pull,
}

#[derive(Subcommand)]
enum Command {
    /// Configurer ce PC et activer la synchro automatique
    Init {
        /// Nom ou URL du dépôt privé (défaut : skillsync-data)
        #[arg(long)]
        repo: Option<String>,
        /// both : les deux sens ; push : PC source ; pull : PC receveur
        #[arg(long, value_enum, default_value_t = ModeArg::Both)]
        mode: ModeArg,
        /// Minutes entre deux synchros
        #[arg(long, default_value_t = 15, value_parser = clap::value_parser!(u32).range(1..=59))]
        interval: u32,
        /// Compte GitHub CLI à utiliser, si vous en avez plusieurs
        #[arg(long)]
        gh_user: Option<String>,
        #[arg(long, hide = true)]
        allow_public: bool,
        /// Ne pas planifier la synchro
        #[arg(long)]
        no_task: bool,
    },
    /// Synchroniser maintenant
    #[command(visible_alias = "now")]
    Sync {
        /// Montrer sans rien changer
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        allow_mass_delete: bool,
    },
    /// Voir ce qui serait synchronisé
    Status,
    /// Réinstaller un skill supprimé depuis le dépôt (sans nom : liste les supprimés)
    Restore { name: Option<String> },
    /// Désactiver la synchro automatique (skills conservés)
    Uninstall,
}

fn say(text: &str) {
    let _ = writeln!(std::io::stdout(), "{text}");
}

/// La tâche planifiée utilise la version sans console quand elle est à côté.
fn task_program() -> Result<PathBuf> {
    let current = std::env::current_exe()?;
    let silent = current.with_file_name(if cfg!(windows) {
        "skillsyncw.exe"
    } else {
        "skillsyncw"
    });
    Ok(if silent.is_file() { silent } else { current })
}

fn execute(context: &Context, command: Command) -> Result<()> {
    let config_path = context.home.join("config.json");
    let stored = files::read_json(&config_path)?;
    match command {
        Command::Uninstall => {
            setup::uninstall_task(setup::TASK_NAME)?;
            context.log("synchro automatique désactivée, vos skills restent en place");
        }
        Command::Init {
            repo,
            mode,
            interval,
            gh_user,
            allow_public,
            no_task,
        } => {
            let mut config = stored.unwrap_or_else(|| serde_json::json!({}));
            if let Some(user) = gh_user {
                config["gh_user"] = user.into();
            }
            let wanted = repo.or_else(|| config["repo"].as_str().map(String::from));
            config["repo"] =
                setup::resolve_repo(context, wanted.as_deref(), &config, allow_public)?.into();
            config["mode"] = match mode {
                ModeArg::Both => "both",
                ModeArg::Push => "push",
                ModeArg::Pull => "pull",
            }
            .into();
            if config.get("roots").is_none() {
                config["roots"] = setup::default_roots().into();
            }
            if config.get("lockfile").is_none() {
                config["lockfile"] = setup::DEFAULT_LOCKFILE.into();
            }
            files::write_json(&config_path, &config)?;
            {
                let _lock = context.lock()?;
                engine::sync(context, &config, Options::default())?;
            }
            if !no_task {
                setup::install_task(setup::TASK_NAME, &task_program()?, &context.home, interval)?;
                context.log(&format!(
                    "synchro automatique activée : toutes les {interval} minutes"
                ));
            }
            context.log(&format!(
                "terminé, dépôt : {}",
                config["repo"].as_str().unwrap_or_default()
            ));
        }
        command => {
            let Some(config) = stored else {
                return engine::fail("pas encore configuré : lancez `skillsync init`");
            };
            let _lock = context.lock()?;
            let options = match command {
                Command::Sync {
                    dry_run,
                    allow_mass_delete,
                } => Options {
                    dry_run,
                    allow_mass_delete,
                },
                Command::Status => Options {
                    dry_run: true,
                    ..Options::default()
                },
                Command::Restore { name } => {
                    let names = engine::restore(context, &config, name.as_deref())?;
                    if name.is_some() {
                        engine::sync(context, &config, Options::default())?;
                    } else if names.is_empty() {
                        say("aucun skill supprimé à restaurer");
                    } else {
                        say(&names.join("\n"));
                    }
                    return Ok(());
                }
                Command::Init { .. } | Command::Uninstall => return Ok(()),
            };
            let changes = engine::sync(context, &config, options)?;
            if options.dry_run {
                for change in &changes {
                    say(&format!(
                        "{:8}  {}/{}",
                        change.action.name(),
                        change.collection,
                        change.item
                    ));
                }
            }
            if changes.is_empty() {
                context.log("tout est à jour");
            }
        }
    }
    Ok(())
}

pub fn run(echo: bool) -> ExitCode {
    let cli = Cli::parse();
    let home = cli.home.unwrap_or_else(Context::default_home);
    let home = std::path::absolute(&home).unwrap_or(home);
    let context = Context::new(home, echo);
    setup::refresh_path();
    match execute(&context, cli.command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            context.log(&format!("erreur : {error}"));
            ExitCode::FAILURE
        }
    }
}
