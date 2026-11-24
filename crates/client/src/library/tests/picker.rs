use super::*;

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
    list.relink(link("wand:10"), &[], &[engine()]);
    let (order, own) = list.trainer_records(&list.games[0]);
    assert_eq!(&order[..own], [1, 4, 7, 5, 2]);
}
