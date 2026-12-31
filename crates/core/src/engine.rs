//! Fusion à trois voies, application et restauration.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::files::{self, Hashes, Roots, LINK};
use crate::git::{self, Repo};
use crate::{fail, Context, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Both,
    Push,
    Pull,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Pull,
    Push,
    Conflict,
}

impl Action {
    pub fn name(self) -> &'static str {
        match self {
            Action::Pull => "pull",
            Action::Push => "push",
            Action::Conflict => "conflict",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub collection: String,
    pub item: String,
    pub action: Action,
}

#[derive(Default, Clone, Copy)]
pub struct Options {
    pub dry_run: bool,
    pub allow_mass_delete: bool,
}

/// `local` / `remote` / `base` : empreintes ici, dans le dépôt, à la dernière synchro.
pub fn decide(
    local: Option<&str>,
    remote: Option<&str>,
    base: Option<&str>,
    mode: Mode,
) -> Option<Action> {
    if local == remote {
        return None;
    }
    match mode {
        Mode::Pull => (remote.is_some() || base.is_some()).then_some(Action::Pull),
        Mode::Push => (local.is_some() || base.is_some()).then_some(Action::Push),
        Mode::Both if local == base => Some(Action::Pull),
        Mode::Both if remote == base => Some(Action::Push),
        // Modifié des deux côtés : une modification l'emporte toujours sur une suppression.
        Mode::Both if local.is_none() => Some(Action::Pull),
        Mode::Both if remote.is_none() => Some(Action::Push),
        Mode::Both => Some(Action::Conflict),
    }
}

struct Read {
    local: Hashes,
    remote: Hashes,
    unreadable: BTreeSet<String>,
}

enum Collection {
    Folder {
        name: String,
        roots: Roots,
        root: PathBuf,
        store: PathBuf,
        links: PathBuf,
    },
    Lock {
        path: PathBuf,
        store: PathBuf,
        local: Map<String, Value>,
        remote: Map<String, Value>,
    },
}

fn object(value: Option<Value>) -> Map<String, Value> {
    match value {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

fn entry_hashes(entries: &Map<String, Value>) -> Hashes {
    entries
        .iter()
        .map(|(name, entry)| {
            let mut stable = entry.clone();
            if let Some(map) = stable.as_object_mut() {
                map.remove("installedAt");
                map.remove("updatedAt");
            }
            let hash = files::hex(&Sha256::digest(files::python_json(&stable).as_bytes()));
            (name.clone(), hash)
        })
        .collect()
}

fn link_target(roots: &Roots, value: &str) -> Result<PathBuf> {
    let (root, skill) = value.split_once('/').unwrap_or((value, ""));
    match roots.get(root) {
        Some(folder) if !matches!(skill, "" | "." | "..") && !skill.contains(['/', '\\']) => {
            Ok(folder.join(skill))
        }
        _ => fail(format!("lien impossible vers {value}")),
    }
}

impl Collection {
    fn name(&self) -> &str {
        match self {
            Collection::Folder { name, .. } => name,
            Collection::Lock { .. } => "lockfile",
        }
    }

    /// `None` : élément local absent alors qu'on le connaissait, on ne touche à rien.
    fn read(&mut self, context: &Context, known: bool) -> Result<Option<Read>> {
        match self {
            Collection::Folder {
                name,
                roots,
                root,
                store,
                links,
            } => {
                if known && !root.is_dir() {
                    context.log(&format!(
                        "{name} : dossier {} absent, ignoré (aucune suppression)",
                        root.display()
                    ));
                    return Ok(None);
                }
                let (mut local, unreadable) = files::scan(root, roots)?;
                let (mut remote, _) = files::scan(store, &Roots::new())?;
                for (item, target) in object(files::read_json(links)?) {
                    if let Some(target) = target.as_str() {
                        remote.insert(item, format!("{LINK}{target}"));
                    }
                }
                let unsafe_names: Vec<String> = local
                    .keys()
                    .chain(remote.keys())
                    .filter(|item| !files::safe_name(item))
                    .cloned()
                    .collect();
                for item in &unsafe_names {
                    context.log(&format!("{name} : nom refusé, ignoré : {item:?}"));
                }
                for item in unreadable.iter().chain(&unsafe_names) {
                    local.remove(item);
                    remote.remove(item);
                }
                Ok(Some(Read {
                    local,
                    remote,
                    unreadable,
                }))
            }
            Collection::Lock {
                path,
                store,
                local,
                remote,
            } => {
                if known && !path.is_file() {
                    return Ok(None);
                }
                *local = object(files::read_json(path)?.map(|mut d| d["skills"].take()));
                *remote = object(files::read_json(store)?);
                Ok(Some(Read {
                    local: entry_hashes(local),
                    remote: entry_hashes(remote),
                    unreadable: BTreeSet::new(),
                }))
            }
        }
    }

    fn push(&mut self, item: &str, value: Option<&String>) -> Result<()> {
        match self {
            Collection::Folder {
                root, store, links, ..
            } => {
                let mut map = object(files::read_json(links)?);
                match value.and_then(|v| v.strip_prefix(LINK)) {
                    Some(target) => {
                        map.insert(item.to_string(), json!(target));
                        files::remove_tree(&store.join(item))?;
                    }
                    None => {
                        map.remove(item);
                        if value.is_some() {
                            files::mirror(&root.join(item), &store.join(item))?;
                        } else {
                            files::remove_tree(&store.join(item))?;
                        }
                    }
                }
                if !map.is_empty() || links.exists() {
                    files::write_json(links, &Value::Object(map))?;
                }
            }
            Collection::Lock {
                store,
                local,
                remote,
                ..
            } => {
                match local.get(item) {
                    Some(entry) => remote.insert(item.to_string(), entry.clone()),
                    None => remote.remove(item),
                };
                files::write_json(store, &Value::Object(remote.clone()))?;
            }
        }
        Ok(())
    }

    fn pull(
        &mut self,
        context: &Context,
        item: &str,
        value: Option<&String>,
        stamp: &str,
    ) -> Result<()> {
        let saved = context.home.join("backups").join(stamp).join(self.name());
        match self {
            Collection::Folder {
                roots, root, store, ..
            } => {
                let target = root.join(item);
                let linked_to = match value.and_then(|v| v.strip_prefix(LINK)) {
                    Some(spec) => Some(link_target(roots, spec)?),
                    None => None,
                };
                if let Some(to) = linked_to.as_deref().filter(|to| !to.is_dir()) {
                    return fail(format!("cible du lien absente : {}", to.display()));
                }
                if target.is_dir() {
                    files::mirror(&target, &saved.join(item))?;
                }
                if let Some(to) = linked_to {
                    if files::exists_or_link(&target) {
                        files::remove_skill(&target)?;
                    }
                    files::make_link(&to, &target)?;
                } else if value.is_some() {
                    if files::internal_link(&target, roots).is_some() {
                        files::remove_skill(&target)?; // sinon on écrirait à travers le lien
                    }
                    files::mirror(&store.join(item), &target)?;
                } else {
                    files::remove_skill(&target)?;
                }
            }
            Collection::Lock { path, remote, .. } => {
                let copy = saved.join(path.file_name().unwrap_or_default());
                if path.is_file() && !copy.exists() {
                    fs::create_dir_all(&saved)?;
                    fs::copy(&path, copy)?;
                }
                let mut document = files::read_json(path)?
                    .unwrap_or_else(|| json!({"version": 3, "skills": {}, "dismissed": {}}));
                if !document["skills"].is_object() {
                    document["skills"] = json!({});
                }
                if let Some(skills) = document["skills"].as_object_mut() {
                    match remote.get(item) {
                        Some(entry) => skills.insert(item.to_string(), entry.clone()),
                        None => skills.remove(item),
                    };
                }
                files::write_json(path, &document)?;
            }
        }
        Ok(())
    }
}

pub(crate) fn roots(config: &Value) -> Roots {
    let configured = match config["roots"].as_object() {
        Some(map) => map.clone(),
        None => crate::setup::default_roots(),
    };
    configured
        .iter()
        .filter_map(|(name, path)| Some((name.clone(), files::expand(path.as_str()?))))
        .collect()
}

fn collections(config: &Value, repo: &Path) -> Vec<Collection> {
    let roots = roots(config);
    let mut all: Vec<Collection> = roots
        .iter()
        .map(|(name, root)| Collection::Folder {
            name: name.clone(),
            roots: roots.clone(),
            root: root.clone(),
            store: repo.join("skills").join(name),
            links: repo.join("links").join(format!("{name}.json")),
        })
        .collect();
    let lockfile = match config.get("lockfile") {
        Some(value) => value.as_str().unwrap_or("").to_string(),
        None => crate::setup::DEFAULT_LOCKFILE.to_string(),
    };
    if !lockfile.is_empty() {
        all.push(Collection::Lock {
            path: files::expand(&lockfile),
            store: repo.join("lock").join("skills.json"),
            local: Map::new(),
            remote: Map::new(),
        });
    }
    all
}

struct Work {
    collection: Collection,
    plan: BTreeMap<String, Action>,
    read: Read,
    base: Hashes,
}

fn mode(config: &Value) -> Result<Mode> {
    match config["mode"].as_str().unwrap_or("both") {
        "both" => Ok(Mode::Both),
        "push" => Ok(Mode::Push),
        "pull" => Ok(Mode::Pull),
        other => fail(format!("mode inconnu : {other}")),
    }
}

fn prune_backups(context: &Context) {
    let limit = SystemTime::now() - Duration::from_secs(30 * 86_400);
    for entry in fs::read_dir(context.home.join("backups"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t < limit);
        if old {
            let _ = files::remove_tree(&entry.path());
        }
    }
}

fn plan(
    context: &Context,
    config: &Value,
    repo: &Repo,
    state: &Value,
    options: Options,
) -> Result<Vec<Work>> {
    let mode = mode(config)?;
    let mut work = Vec::new();
    for mut collection in collections(config, &repo.path) {
        let mut base: Hashes = state[collection.name()]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
            .collect();
        let Some(read) = collection.read(context, !base.is_empty())? else {
            continue;
        };
        let items: BTreeSet<String> = read
            .local
            .keys()
            .chain(read.remote.keys())
            .chain(base.keys())
            .filter(|item| !read.unreadable.contains(*item))
            .cloned()
            .collect();
        let mut plan = BTreeMap::new();
        for item in items {
            let (local, remote) = (read.local.get(&item), read.remote.get(&item));
            let decision = decide(
                local.map(String::as_str),
                remote.map(String::as_str),
                base.get(&item).map(String::as_str),
                mode,
            );
            match decision {
                Some(action) => {
                    plan.insert(item, action);
                }
                None if local == remote => match local {
                    Some(value) => {
                        base.insert(item, value.clone());
                    }
                    None => {
                        base.remove(&item);
                    }
                },
                None => {}
            }
        }
        let deletions = plan
            .iter()
            .filter(|(item, action)| match action {
                Action::Pull => !read.remote.contains_key(*item),
                Action::Push => !read.local.contains_key(*item),
                Action::Conflict => false,
            })
            .count();
        if !options.allow_mass_delete && deletions > 5 && deletions * 2 > base.len() {
            return fail(format!(
                "{} : {deletions} suppressions sur {} éléments. Par prudence rien n'est fait. \
                 Si c'est voulu : sync --allow-mass-delete",
                collection.name(),
                base.len()
            ));
        }
        work.push(Work {
            collection,
            plan,
            read,
            base,
        });
    }
    Ok(work)
}

/// Synchronise ce PC avec le dépôt. L'appelant détient le verrou (`Context::lock`).
pub fn sync(context: &Context, config: &Value, options: Options) -> Result<Vec<Change>> {
    let state_path = context.home.join("state.json");
    let repo = Repo::new(context, config)?;
    let mut attempts = 0;
    let (mut state, mut work, changes) = loop {
        repo.refresh()?;
        let mut state = files::read_json(&state_path)?.unwrap_or_else(|| json!({}));
        if state["repo"].as_str() != Some(repo.url.as_str()) {
            state = json!({ "repo": repo.url });
        }
        let mut work = plan(context, config, &repo, &state, options)?;
        let changes: Vec<Change> = work
            .iter()
            .flat_map(|w| {
                w.plan.iter().map(|(item, action)| Change {
                    collection: w.collection.name().to_string(),
                    item: item.clone(),
                    action: *action,
                })
            })
            .collect();
        if options.dry_run {
            return Ok(changes);
        }
        // Envoyer d'abord : si le push est refusé, ce PC n'a encore rien subi.
        for w in &mut work {
            for (item, action) in &w.plan {
                if *action == Action::Push {
                    w.collection.push(item, w.read.local.get(item))?;
                }
            }
        }
        let pushed = changes.iter().filter(|c| c.action == Action::Push).count();
        let message = format!("sync {} : {pushed} changement(s)", git::hostname());
        if repo.publish(&message, pushed > 0)? {
            break (state, work, changes);
        }
        attempts += 1;
        if attempts == 3 {
            return fail("push refusé trois fois de suite, réessai à la prochaine synchro");
        }
        context.log("un autre PC a poussé en même temps, nouvel essai");
    };

    let stamp = files::timestamp("", "-", "");
    let mut jobs: Vec<(usize, String, Action)> = work
        .iter()
        .enumerate()
        .flat_map(|(i, w)| w.plan.iter().map(move |(item, a)| (i, item.clone(), *a)))
        .collect();
    // Les liens en dernier : leur cible doit déjà être arrivée.
    jobs.sort_by_key(|(i, item, action)| {
        *action != Action::Push
            && work[*i]
                .read
                .remote
                .get(item)
                .is_some_and(|v| v.starts_with(LINK))
    });
    let mut failures = Vec::new();
    for (index, item, action) in jobs {
        let w = &mut work[index];
        let value = match action {
            Action::Push => w.read.local.get(&item),
            _ => w.read.remote.get(&item),
        }
        .cloned();
        if action != Action::Push {
            if let Err(error) = w.collection.pull(context, &item, value.as_ref(), &stamp) {
                failures.push(format!("{}/{item} : {error}", w.collection.name()));
                continue;
            }
        }
        let verb = match action {
            Action::Pull => "reçu",
            Action::Push => "envoyé",
            Action::Conflict => "CONFLIT (version du dépôt gardée, la vôtre est dans backups/)",
        };
        let gone = if value.is_none() {
            " (désinstallé)"
        } else {
            ""
        };
        context.log(&format!("{}/{item} : {verb}{gone}", w.collection.name()));
        match value {
            Some(value) => w.base.insert(item, value),
            None => w.base.remove(&item),
        };
    }
    for w in &work {
        state[w.collection.name()] = json!(w.base);
    }
    files::write_json(&state_path, &state)?;
    prune_backups(context);
    if !failures.is_empty() {
        return fail(format!(
            "certains éléments ont échoué (fichier ouvert ?) : {}",
            failures.join("; ")
        ));
    }
    Ok(changes)
}

/// {skill : {racine : commit qui le contenait encore}} pour les skills retirés du dépôt.
fn deleted_skills(
    repo: &Repo,
    roots: &Roots,
) -> Result<BTreeMap<String, BTreeMap<String, String>>> {
    let mut found: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    if !repo.has_head()? {
        return Ok(found);
    }
    let listing = repo.git(&[
        "-c",
        "core.quotepath=false",
        "log",
        "--diff-filter=D",
        "--no-renames",
        "--name-only",
        "--format=commit %H",
        "--",
        "skills",
    ])?;
    let mut commit = "";
    for line in listing.lines() {
        if let Some(hash) = line.strip_prefix("commit ") {
            commit = hash;
            continue;
        }
        let parts: Vec<&str> = line.split('/').collect();
        if parts.len() > 2 && roots.contains_key(parts[1]) && files::safe_name(parts[2]) {
            let (root, name) = (parts[1], parts[2]);
            if !repo.path.join("skills").join(root).join(name).exists() {
                found
                    .entry(name.to_string())
                    .or_default()
                    .entry(root.to_string())
                    .or_insert_with(|| format!("{commit}^")); // le plus récent gagne
            }
        }
    }
    Ok(found)
}

/// Sans nom : liste les skills supprimés. Avec : les réinstalle depuis l'historique du dépôt.
pub fn restore(context: &Context, config: &Value, name: Option<&str>) -> Result<Vec<String>> {
    let repo = Repo::new(context, config)?;
    repo.refresh()?;
    let roots = roots(config);
    let deleted = deleted_skills(&repo, &roots)?;
    let Some(name) = name else {
        return Ok(deleted.into_keys().collect());
    };
    let Some(places) = deleted.get(name) else {
        return fail(format!(
            "aucun skill supprimé nommé « {name} » (voir `restore` sans nom)"
        ));
    };
    for (root, commit) in places {
        let Some(folder) = roots.get(root) else {
            continue;
        };
        if files::exists_or_link(&folder.join(name)) {
            context.log(&format!("{root}/{name} existe déjà ici, laissé tel quel"));
            continue;
        }
        let spec = format!("skills/{root}/{name}");
        repo.git(&["checkout", "--quiet", commit, "--", &spec])?;
        files::mirror(&repo.path.join(&spec), &folder.join(name))?;
        context.log(&format!(
            "{root}/{name} : réinstallé depuis la copie du dépôt"
        ));
    }
    // Les liens qui visaient ce skill depuis une autre racine sont recréés.
    for (root, folder) in &roots {
        for target_root in places.keys() {
            let needle = format!("{target_root}/{name}");
            let history = format!("links/{root}.json");
            let seen = repo.try_git(&["log", "--format=%H", "-S", &needle, "--", &history])?;
            let link = folder.join(name);
            if let Some(to) = roots.get(target_root) {
                if !seen.stdout.trim().is_empty() && !files::exists_or_link(&link) {
                    files::make_link(&to.join(name), &link)?;
                    context.log(&format!("{root}/{name} : lien recréé"));
                }
            }
        }
    }
    Ok(vec![name.to_string()])
}
