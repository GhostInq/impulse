//! The game list: every installed game with what the app shows about it.

mod find;
mod id;
mod installs;
mod land;
mod links;
mod picked;
pub mod sources;
pub mod titles;

use std::{
    cmp::Ordering,
    collections::{BTreeMap, HashMap, HashSet},
    iter, mem,
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

use model::{Installation, Offer, Origin, Ref, StoreId};

pub use find::{Find, rank};
pub use id::GameId;
pub use land::Landing;
pub use links::Links;
pub use picked::{Picked, PickedSnapshot};

use crate::{
    media::{self, Media},
    storage::Paths,
};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq)]
pub enum Support {
    Ready,
    /// The installed build is newer than the trainer knows.
    UpdatePending,
    /// There is a trainer, but the game version could not be read.
    Unverified,
    NoTrainer,
}

/// What a trainer copy was asked for: it is asked for again when any of it changes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stamp {
    /// The trainer in use, its own record's or the one the user chose.
    pub trainer: Option<Ref>,
    pub revision: Option<String>,
    /// The installed build.
    pub build: Option<u32>,
    /// The release the user chose, in place of the one that fits the build; set by whoever asks, never by the library.
    pub version: Option<String>,
}

#[derive(Clone)]
pub struct Game {
    pub id: GameId,
    /// Upper case, as the app prints it.
    pub name: Arc<str>,
    /// Lower case, for the filter.
    pub search: String,
    /// The launcher's name in upper case; `None` for a picked executable.
    pub store: Option<Arc<str>>,
    pub support: Support,
    pub mods: u32,
    pub stamp: Stamp,
    pub hero: Option<String>,
    pub thumbnail: Option<String>,
    /// As the source knows it, for asking for the trainer and the maps.
    pub source: Arc<model::Game>,
    /// The release whose trainer is used instead of its own, as the user chose (`Library::relink`).
    pub trainer_from: Option<Release>,
    /// The title's other releases with a trainer, one per trainer, other than its own's.
    pub others: Vec<Release>,
    /// The install in use: a launcher's, or an executable the user picked; `None` for a catalog game (`browse`).
    pub install: Option<Installation>,
    /// The other one, when the game has both.
    pub other: Option<Installation>,
    /// The install's page in its launcher: the launcher's name and the URI.
    pub page: Option<(&'static str, String)>,
    /// Where to get a game not installed: a store as printed and its page, one per store of the title (`browse`).
    pub stores: Vec<(String, String)>,
}

impl Game {
    pub fn installed(&self) -> bool {
        self.install.is_some()
    }

    /// Whether `exe` sits in one of the game's install folders.
    pub fn runs_from(&self, exe: &Path) -> bool {
        let installs = [&self.install, &self.other].into_iter().flatten();
        installs.flat_map(|install| iter::once(&install.location).chain(&install.alternates)).any(|dir| exe.starts_with(dir))
    }

    /// The trainer in use: the chosen record's, else its own.
    pub fn offer(&self) -> Option<&Offer> {
        self.trained_by()?.trainer.as_ref()
    }

    /// The record whose trainer is in use; `None` without one.
    pub fn trained_by(&self) -> Option<&model::Game> {
        Some(self.trainer_from.as_ref().map_or(&*self.source, |from| &*from.record)).filter(|record| record.trainer.is_some())
    }

    /// Uses `from`'s trainer, or with `None` its own.
    pub fn retrain(&mut self, from: Option<Release>) {
        self.trainer_from = from;
        self.judge();
    }

    fn switch(&mut self) {
        if let (Some(install), Some(other)) = (&mut self.install, &mut self.other) {
            mem::swap(install, other);
            self.judge();
        }
    }

    /// Uses `picked`, an executable the user picked; the launcher's install stays as the other.
    fn pick(&mut self, picked: Installation) {
        let previous = [self.install.replace(picked), self.other.take()];
        self.other = previous.into_iter().flatten().find(|install| sources::exe(install).is_none());
        self.judge();
    }

    /// Forgets the picked executable. `false`: it was the only install.
    fn unpick(&mut self) -> bool {
        if self.install.as_ref().and_then(sources::exe).is_some() {
            let Some(launcher) = self.other.take() else { return false };
            self.install = Some(launcher);
            self.judge();
        }
        self.other = None;
        true
    }

    /// What follows from the install and the trainer in use: the store, the build's support, the mods, the stamp.
    fn judge(&mut self) {
        let build = self.install.as_ref().and_then(|install| install.build);
        let (offer, borrowed) = (self.offer(), self.trainer_from.is_some());
        let support = match (offer, build) {
            (None, _) => Support::NoTrainer,
            (Some(offer), Some(build)) if offer.builds.contains(&build) => Support::Ready,
            // Another store's builds are not an update of this one.
            (Some(_), Some(_)) if !borrowed => Support::UpdatePending,
            (Some(_), _) => Support::Unverified,
        };
        let mods = offer.map_or(0, |offer| offer.cheats);
        self.stamp = Stamp {
            trainer: offer.map(|offer| offer.id.clone()),
            revision: offer.and_then(|offer| offer.revision.clone()),
            build,
            version: None,
        };
        (self.support, self.mods) = (support, mods);
        let origin = self.install.as_ref().map(|install| &install.origin);
        self.store = origin.map_or_else(|| Some(store_of(&self.source).into()), store);
        self.page = origin.and_then(Origin::store_id).and_then(launchers::page);
    }
}

pub struct Library {
    /// Shared, so a view holds one while it draws.
    pub games: Vec<Arc<Game>>,
    /// Titles with a trainer among all the source's games.
    pub trainers: usize,
    /// The source's games the list was made of: where a game may take another record's trainer from.
    pub catalog: Arc<Vec<model::Game>>,
}

/// Another record of a game's title, whose trainer the game may use instead of its own.
#[derive(Clone)]
pub struct Release {
    pub record: Arc<model::Game>,
    /// Its store, as the app prints it.
    pub store: Arc<str>,
}

impl Release {
    fn of(record: &model::Game) -> Self {
        Self { store: store_of(record).into(), record: Arc::new(record.clone()) }
    }
}

pub enum Forgotten {
    Missing,
    Switched,
    Removed(Library),
}

impl Library {
    fn game_mut(&mut self, id: &GameId) -> Option<&mut Game> {
        self.games.iter_mut().find(|game| game.id == *id).map(Arc::make_mut)
    }

    /// Uses the game's other install and keeps the choice in `picked`.
    pub fn switch(&mut self, id: &GameId, picked: &mut Picked) -> bool {
        let Some(game) = self.game_mut(id) else { return false };
        game.switch();
        let used = game.install.as_ref().and_then(sources::exe).is_some();
        picked.set_used(id, used);
        true
    }

    /// Uses `exe` (`install`) as the game's active source and keeps it in `picked`.
    pub fn pick(&mut self, id: &GameId, exe: PathBuf, install: Installation, picked: &mut Picked) {
        picked.set(id, Some(exe));
        if let Some(game) = self.game_mut(id) {
            game.pick(install);
        }
    }

    /// Forgets the game's picked executable in `picked` and updates the list.
    pub fn forget(&mut self, id: &GameId, picked: &mut Picked) -> Forgotten {
        picked.set(id, None);
        let Some(game) = self.game_mut(id) else { return Forgotten::Missing };
        if game.unpick() {
            return Forgotten::Switched;
        }
        let games = self.games.iter().filter(|game| game.id != *id).cloned().collect();
        Forgotten::Removed(Self { games, trainers: self.trainers, catalog: self.catalog.clone() })
    }

    /// Gives each game the trainer its `link` chose; a link to a record gone, without a trainer or its own means its own.
    pub fn relink(&mut self, link: impl Fn(&GameId) -> Option<Ref>) {
        let catalog = &self.catalog;
        for game in &mut self.games {
            let chosen = link(&game.id).filter(|id| *id != game.source.id).and_then(|id| trainer_record(catalog, &id));
            if game.trainer_from.as_ref().map(|from| &from.record.id) != chosen.map(|record| &record.id) {
                Arc::make_mut(game).retrain(chosen.map(Release::of));
            }
        }
    }

    /// The catalog's records with a trainer, by index, in the trainer picker's order, and how many lead it as `game`'s
    /// own: its title's and the one in use, its install's other records, those named alike. The rest follow by likeness.
    pub fn trainer_records(&self, game: &Game) -> (Vec<usize>, usize) {
        let with: Vec<usize> = (0..self.catalog.len()).filter(|&at| self.catalog[at].trainer.is_some()).collect();
        let likest = titles::likeness(&game.name, with.iter().map(|&at| self.catalog[at].name.as_str())).into_iter().map(|at| with[at]);
        let (same, in_use) = (one_install(game), game.trained_by());
        let group = |record: &model::Game| {
            let title = record.title_id == game.source.title_id || in_use.is_some_and(|used| used.id == record.id);
            [title, same(record), titles::alike(&record.name, &game.source.name)].iter().position(|&is| is).unwrap_or(3)
        };
        let mut order: Vec<(usize, usize)> = likest.map(|at| (group(&self.catalog[at]), at)).collect();
        order.sort_by_key(|&(group, _)| group);
        let own = order.iter().take_while(|&&(group, _)| group < 3).count();
        (order.into_iter().map(|(_, at)| at).collect(), own)
    }
}

fn trainer_record<'a>(catalog: &'a [model::Game], id: &Ref) -> Option<&'a model::Game> {
    catalog.iter().find(|record| record.id == *id && record.trainer.is_some())
}

/// Whether a record is one install with `game`'s launcher install: the scan listed `game` for it.
fn one_install(game: &Game) -> impl Fn(&model::Game) -> bool + '_ {
    let store_id = [&game.install, &game.other].into_iter().flatten().find_map(|install| install.origin.store_id());
    move |record| store_id.is_some_and(|id| launchers::same_install(record, &game.source, id))
}

fn trainer_id(record: &model::Game) -> Option<&Ref> {
    record.trainer.as_ref().map(|offer| &offer.id)
}

/// Lower-case names in the list's order: a leading "the" is skipped, as Steam's library does.
pub fn by_name(a: &str, b: &str) -> Ordering {
    let (x, y) = (a.strip_prefix("the ").unwrap_or(a), b.strip_prefix("the ").unwrap_or(b));
    x.cmp(y).then(a.cmp(b))
}

/// A record's first store in upper case, as the app prints it.
pub fn store_of(record: &model::Game) -> String {
    record.store_ids.first().map_or(String::new(), |id| launchers::store_name(id.store()))
}

/// The list the last scan's installs make, shown while the launchers are read again; `None` before a first scan
/// (blocking). A kept picked executable counts only while it is still the picked one.
pub fn kept(all: &Arc<Vec<model::Game>>, picked: &PickedSnapshot, paths: &Paths) -> Option<Library> {
    let still = |install: &Installation| match &install.origin {
        Origin::Picked(exe) => picked.has(&install.game, exe),
        Origin::Launcher(_) => true,
    };
    let kept: Vec<Installation> = installs::kept(paths)?.into_iter().filter(still).collect();
    (!kept.is_empty()).then(|| list(all, kept, picked, paths))
}

/// A scan's installs, kept for the next start only once its list is shown.
pub struct Installs(Vec<Installation>);

impl Installs {
    /// Writes `installs.json` (blocking).
    pub fn keep(&self, paths: &Paths) {
        installs::keep(paths, &self.0);
    }
}

/// Reads the launchers and the picked executables now (blocking; minutes on a cold disk with hundreds of games).
pub fn scan(all: &Arc<Vec<model::Game>>, picked: &PickedSnapshot, paths: &Paths) -> (Library, Installs) {
    let installed = installed(all, picked);
    (list(all, installed.clone(), picked, paths), Installs(installed))
}

fn installed(all: &[model::Game], picked: &PickedSnapshot) -> Vec<Installation> {
    let started = Instant::now();
    let installed = launchers::scan(all, &picked.custom());
    let mut per_store = BTreeMap::<Option<Arc<str>>, usize>::new();
    for found in &installed {
        *per_store.entry(store(&found.origin)).or_default() += 1;
        let build = found.build.map_or("?".to_owned(), |v| v.to_string());
        log::debug!("{} [{:?}] v{build} @ {}", found.game, found.origin, found.location.display());
    }
    let stores: Vec<String> = per_store.iter().map(|(s, n)| format!("{} {n}", s.as_deref().unwrap_or("CUSTOM"))).collect();
    log::info!("Library: {} installed in {:?}: {}", installed.len(), started.elapsed(), stores.join(", "));
    installed
}

/// The list `installed` makes with `all`; art known to be missing is a file per game.
fn list(all: &Arc<Vec<model::Game>>, installed: Vec<Installation>, picked: &PickedSnapshot, paths: &Paths) -> Library {
    let art_cache = &Media::Pictures.dir(paths);
    // Steam art also serves an Epic or GOG install when the title has a Steam release.
    let mut steam_apps = HashMap::<&str, u32>::new();
    let mut with_trainer = HashMap::<&str, Vec<Release>>::new();
    let mut seen_trainers = HashSet::<(&str, &Ref)>::new();
    for game in all.iter() {
        if let Some(offer) = &game.trainer
            && seen_trainers.insert((&game.title_id, &offer.id))
        {
            with_trainer.entry(&game.title_id).or_default().push(Release::of(game));
        }
        if let Some(app) = game.store_ids.iter().find_map(StoreId::steam_app) {
            steam_apps.entry(&game.title_id).or_insert(app);
        }
    }
    let by_id: HashMap<&Ref, &model::Game> = all.iter().map(|game| (&game.id, game)).collect();
    let mut games = Vec::<Game>::new();
    let mut at = HashMap::<Ref, usize>::new();
    for found in installed {
        // A launcher's install comes first, a picked executable after it.
        if let Some(&index) = at.get(&found.game) {
            let game = &mut games[index];
            game.other = Some(found);
            if picked.used(&game.id) {
                game.switch();
            }
        } else if let Some(&entry) = by_id.get(&found.game) {
            at.insert(found.game.clone(), games.len());
            let title_app = steam_apps.get(entry.title_id.as_str()).copied();
            let mut listed = game(entry.clone(), Some(found), title_app, art_cache);
            if let Some(releases) = with_trainer.get(entry.title_id.as_str()) {
                let own = trainer_id(entry);
                listed.others.extend(releases.iter().filter(|release| trainer_id(&release.record) != own).cloned());
            }
            games.push(listed);
        }
    }
    games.sort_by(|a, b| by_name(&a.search, &b.search));
    Library { games: games.into_iter().map(Arc::new).collect(), trainers: with_trainer.len(), catalog: all.clone() }
}

/// The catalog record `id` as a game not installed, with its title's stores (blocking: the art known to be missing is
/// a file per game, the store apps are in the registry); `None` once the record is gone.
pub fn browse(all: &[model::Game], id: &Ref, paths: &Paths) -> Option<Game> {
    let entry = all.iter().find(|record| record.id == *id)?;
    let siblings = || all.iter().filter(|record| record.title_id == entry.title_id);
    let title_app = siblings().flat_map(|record| &record.store_ids).find_map(StoreId::steam_app);
    let mut game = game(entry.clone(), None, title_app, &Media::Pictures.dir(paths));
    let uris = siblings().flat_map(|record| record.purchase.iter().map(String::as_str));
    game.stores = launchers::store_links(uris).into_iter().map(|(store, link)| (store.to_owned(), link.to_owned())).collect();
    Some(game)
}

/// `title_app`: the Steam app of the title, whose art serves any of its records.
fn game(entry: model::Game, install: Option<Installation>, title_app: Option<u32>, art_cache: &Path) -> Game {
    let app = install.as_ref().and_then(|install| install.origin.store_id()).and_then(StoreId::steam_app).or(title_app);
    let mut game = Game {
        id: GameId::of(&entry.id),
        name: entry.name.to_uppercase().into(),
        search: entry.name.to_lowercase(),
        store: None,
        support: Support::NoTrainer,
        mods: 0,
        stamp: Stamp::default(),
        // Not every Steam app has hero art.
        hero: app.map(media::steam_hero).filter(|url| !media::known_missing(art_cache, url)).or_else(|| entry.cover.clone()),
        thumbnail: entry.thumbnail.clone(),
        source: Arc::new(entry),
        trainer_from: None,
        others: Vec::new(),
        install,
        other: None,
        page: None,
        stores: Vec::new(),
    };
    game.judge();
    game
}

/// The launcher's name; `None` for a picked executable.
fn store(origin: &Origin) -> Option<Arc<str>> {
    origin.store_id().map(|id| launchers::store_name(id.store()).into())
}
