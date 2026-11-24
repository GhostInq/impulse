use std::{env, fs, path::PathBuf, process};

use super::*;

pub(super) fn record(id: &str, title: &str, store: &str, builds: Option<&[u32]>) -> model::Game {
    let id = Ref::parse(id).unwrap();
    let trainer = builds.map(|builds| Offer { id: id.clone(), cheats: 24, builds: builds.to_vec(), revision: Some("r".into()) });
    model::Game {
        id,
        title_id: title.into(),
        name: "Chained Echoes".into(),
        terms: Vec::new(),
        store_ids: vec![StoreId::parse(store).unwrap()],
        exe: None,
        purchase: Vec::new(),
        standalone: Vec::new(),
        package_apps: Vec::new(),
        cover: None,
        thumbnail: None,
        maps: Vec::new(),
        trainer,
    }
}

pub(super) fn paths() -> Paths {
    Paths::new(env::temp_dir().join(format!("impulse-library-{}", process::id())))
}

fn temp_paths(tag: &str) -> Paths {
    let dir = env::temp_dir().join(format!("impulse-library-{tag}-{}", process::id()));
    let _ = fs::remove_dir_all(&dir);
    Paths::new(dir)
}

/// The `index`-th record, installed from GOG at `build`.
fn listed_at(catalog: Vec<model::Game>, index: usize, build: Option<u32>) -> Library {
    let paths = paths();
    let origin = Origin::Launcher(StoreId::parse("gog:1").unwrap());
    let install = Installation {
        game: catalog[index].id.clone(),
        origin,
        location: "c:/games/echoes".into(),
        alternates: Vec::new(),
        build,
        app: None,
    };
    list(&Arc::new(catalog), vec![install], &Picked::load(&paths).snapshot(), &paths)
}

/// The first record, installed from GOG at `build`.
fn listed(catalog: Vec<model::Game>, build: Option<u32>) -> Library {
    listed_at(catalog, 0, build)
}

fn catalog() -> Vec<model::Game> {
    // An Xbox release with the Steam release's trainer.
    let mut shared = record("wand:5", "t", "xbox:5", Some(&[5]));
    shared.trainer.as_mut().unwrap().id = Ref::parse("wand:2").unwrap();
    vec![
        record("wand:1", "t", "gog:1", None),
        record("wand:2", "t", "steam:2", Some(&[5])),
        record("wand:3", "other", "steam:3", Some(&[5])),
        record("wand:4", "t", "epic:4", None),
        shared,
    ]
}

/// The listed game's link.
fn link(to: &'static str) -> impl Fn(&GameId) -> Option<Ref> {
    move |_| Ref::parse(to)
}

#[test]
fn a_game_without_a_trainer_offers_one_release_per_trainer_of_its_title() {
    let list = listed(catalog(), Some(7));
    let game = &list.games[0];
    assert!(game.support == Support::NoTrainer && game.offer().is_none());
    let others: Vec<_> = game.others.iter().map(|other| (other.record.id.to_string(), &*other.store)).collect();
    assert_eq!(others, [("wand:2".to_owned(), "STEAM")]);
}

#[test]
fn an_executable_belongs_to_the_game_whose_install_folder_holds_it() {
    let list = listed(catalog(), Some(7));
    let game = &list.games[0];
    assert!(game.runs_from(Path::new("c:/games/echoes/bin/game.exe")));
    assert!(!game.runs_from(Path::new("c:/games/echoes-2/game.exe")));
}

#[test]
fn a_link_lends_another_records_trainer_and_the_game_keeps_its_own_install() {
    let mut list = listed(catalog(), Some(7));
    list.relink(link("wand:2"));
    let game = &list.games[0];
    assert_eq!(game.offer().map(|offer| offer.id.to_string()).as_deref(), Some("wand:2"));
    assert_eq!((game.id.as_str(), game.store.as_deref(), game.mods), ("wand:1", Some("GOG"), 24));
    assert!(game.support == Support::Unverified, "another store's build is not an update");
    assert_eq!(game.stamp.trainer.as_ref().map(Ref::to_string).as_deref(), Some("wand:2"));

    let mut fits = listed(catalog(), Some(5));
    fits.relink(link("wand:2"));
    assert!(fits.games[0].support == Support::Ready);
    fits.relink(|_| None);
    assert!(fits.games[0].support == Support::NoTrainer && fits.games[0].trainer_from.is_none());
}

#[test]
fn a_link_to_a_record_gone_without_a_trainer_or_its_own_means_its_own() {
    let mut all = catalog();
    all.push(record("wand:6", "t", "epic:6", Some(&[8])));
    for to in ["wand:9", "wand:4", "wand:2"] {
        let mut list = listed_at(all.clone(), 1, Some(5));
        list.relink(link("wand:6"));
        assert_eq!(list.games[0].offer().map(|o| o.id.to_string()).as_deref(), Some("wand:6"));
        list.relink(link(to));
        let game = &list.games[0];
        assert!(game.trainer_from.is_none(), "{to}");
        assert!(game.support == Support::Ready, "{to}");
        assert_eq!(game.offer().map(|o| o.id.to_string()).as_deref(), Some("wand:2"), "{to}");
    }
}

#[test]
fn a_catalog_game_has_no_install_and_its_trainer_is_unverified() {
    let mut all = catalog();
    all[0].purchase = vec!["https://www.gog.com/game/echoes".into()];
    all[1].purchase = vec!["steam://run/2".into(), "https://store.steampowered.com/app/2".into()];
    let game = browse(&all, &Ref::parse("wand:2").unwrap(), &paths()).unwrap();
    assert!(!game.installed() && game.support == Support::Unverified && game.stamp.build.is_none() && game.page.is_none());
    assert_eq!((game.id.as_str(), game.store.as_deref(), game.mods), ("wand:2", Some("STEAM"), 24));
    let stores: Vec<_> = game.stores.iter().map(|(store, link)| (store.as_str(), link.as_str())).collect();
    assert_eq!(stores, [("GOG", "https://www.gog.com/game/echoes"), ("STEAM", "https://store.steampowered.com/app/2")]);
    assert!(browse(&catalog(), &Ref::parse("wand:9").unwrap(), &paths()).is_none());

    // Multi-store URIs in one record and a mismatched record store label both follow destination store.
    let mut single = record("wand:2", "single", "steam:2", Some(&[5]));
    single.purchase = vec!["https://www.gog.com/game/echoes".into(), "https://store.steampowered.com/app/2".into()];
    let browsed = browse(&[single], &Ref::parse("wand:2").unwrap(), &paths()).unwrap();
    let stores: Vec<_> = browsed.stores.iter().map(|(store, link)| (store.as_str(), link.as_str())).collect();
    assert_eq!(stores, [("GOG", "https://www.gog.com/game/echoes"), ("STEAM", "https://store.steampowered.com/app/2")]);
}

#[test]
fn the_search_holds_the_listed_games_and_a_record_per_other_title_with_a_trainer_steams_first() {
    let mut all = catalog();
    all[0].exe = Some("echoes.exe".into());
    all.extend([record("wand:6", "x", "epic:6", Some(&[1])), record("wand:7", "x", "steam:7", Some(&[1]))]);
    // Another title's record of the listed install, with its files: the listed game stands for that title.
    let edition =
        model::Game { name: "Chained Echoes: Deluxe".into(), ..with_exe(record("wand:8", "dx", "gog:1", Some(&[1])), "Echoes.exe") };
    all.extend([edition, record("wand:9", "dx", "steam:9", Some(&[1]))]);
    // A collection's other game shares the store id, not the files.
    all.push(with_exe(record("wand:10", "pack", "gog:1", Some(&[1])), "other.exe"));
    let list = listed(all, None);
    let finds: Vec<_> = list.finds().iter().map(|find| (list.catalog[find.at].id.to_string(), find.listed)).collect();
    let row = |id: &str, listed| (id.to_owned(), listed);
    assert_eq!(finds, [row("wand:1", true), row("wand:3", false), row("wand:7", false), row("wand:10", false)]);
    assert_eq!(rank(&list.finds(), "deluxe"), [0], "the edition's name finds the install standing for it");
}

#[test]
fn the_trainer_picker_opens_on_the_games_own_records_its_titles_its_installs_records_then_alike_names() {
    let mut all = catalog();
    all[0].exe = Some("echoes.exe".into());
    // A collection's other game lists the same store id with its own version file: not the game's own.
    let collected = model::Game { name: "Another Game".into(), ..with_exe(record("wand:9", "c", "gog:1", Some(&[1])), "other.exe") };
    let unrelated = model::Game { name: "007 First Light".into(), ..record("wand:10", "z", "steam:10", Some(&[1])) };
    all.extend([with_exe(record("wand:8", "dx", "gog:1", Some(&[1])), "echoes.exe"), collected, unrelated]);
    let mut list = listed(all, None);
    let (order, own) = list.trainer_records(&list.games[0]);
    assert_eq!((&order[..own], order.len()), (&[1, 4, 5, 2][..], 6));
    // The trainer in use is the game's own, whatever its name.
    list.relink(link("wand:10"));
    let (order, own) = list.trainer_records(&list.games[0]);
    assert_eq!(&order[..own], [1, 4, 7, 5, 2]);
}

#[test]
fn library_mutations_keep_picked_and_list_in_sync() {
    let paths = temp_paths("sync");
    let all = Arc::new(catalog());
    let gog = GameId::of(&all[0].id);
    let steam = GameId::of(&all[1].id);
    let picked_exe = PathBuf::from(r"C:\custom\echoes.exe");
    let picked_only_exe = PathBuf::from(r"C:\custom\steam.exe");
    let installs = vec![
        Installation {
            game: all[0].id.clone(),
            origin: Origin::Launcher(StoreId::parse("gog:1").unwrap()),
            location: "c:/games/echoes".into(),
            alternates: Vec::new(),
            build: Some(1),
            app: None,
        },
        Installation {
            game: all[1].id.clone(),
            origin: Origin::Picked(picked_only_exe.clone()),
            location: "c:/custom".into(),
            alternates: Vec::new(),
            build: None,
            app: None,
        },
    ];
    let mut picked = Picked::load(&paths);
    picked.set(&steam, Some(picked_only_exe.clone()));
    let mut lib = list(&all, installs, &picked.snapshot(), &paths);
    let custom_install = Installation {
        game: all[0].id.clone(),
        origin: Origin::Picked(picked_exe.clone()),
        location: "c:/custom".into(),
        alternates: Vec::new(),
        build: None,
        app: None,
    };
    lib.pick(&gog, picked_exe.clone(), custom_install, &mut picked);
    assert!(picked.snapshot().has(&all[0].id, &picked_exe) && picked.snapshot().used(&gog));
    assert!(lib.switch(&gog, &mut picked));
    assert!(!picked.snapshot().used(&gog));
    assert!(matches!(lib.forget(&gog, &mut picked), Forgotten::Switched));
    assert!(!picked.snapshot().has(&all[0].id, &picked_exe));
    let Forgotten::Removed(without) = lib.forget(&steam, &mut picked) else { panic!("expected removal") };
    assert!(!picked.snapshot().has(&all[1].id, &picked_only_exe));
    assert_eq!(without.games.len(), 1);
    let _ = fs::remove_dir_all(paths.installs().parent().unwrap());
}

fn with_exe(mut record: model::Game, exe: &str) -> model::Game {
    record.exe = Some(exe.into());
    record
}
