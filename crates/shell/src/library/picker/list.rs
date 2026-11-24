//! The name list: which catalog game an executable is, a catalog game for one none matched by name, or a listed game's
//! trainer: it opens on the game's own records, and any other trainer is found by name.

use std::{path::PathBuf, sync::Arc};

use gpui_kit::{AnyElement, Context, IntoElement, SharedString, Window, prelude::*};
use i18n::{Arg, Key};
use model::Ref;
use tweak_ui::{
    Role, Text, tokens,
    widgets::{Press, badge, clipped},
};

use super::{GamePicker, Shown};
use crate::{
    library::Found,
    ui::{
        choices::{Filter, area, body, choice, grouped, tags},
        key,
        text::{t, tf},
    },
};
use client::library::{self as listing, GameId, by_name, release_of};

pub(super) enum Purpose {
    /// Which of several catalog games the executable is: its trainer is asked next.
    Which(Found),
    /// A catalog game for an executable none matched, by name: added at once.
    Add { exe: PathBuf },
    /// `current`: the record whose trainer the game uses now; `own`: the leading choices that are the game's own.
    Trainer { game: GameId, current: Option<Ref>, own: usize },
}

impl Purpose {
    /// The dialog's title and its caption over the filter.
    fn words(&self) -> (Key, Key) {
        match self {
            Purpose::Which(_) => (key::PICKER_TITLE, key::PICKER_OWNED),
            Purpose::Add { .. } => (key::PICKER_TITLE, key::PICKER_UNOWNED),
            Purpose::Trainer { .. } => (key::PICKER_TRAINER_TITLE, key::PICKER_TRAINER),
        }
    }
}

/// A record to pick, its texts made once.
struct Choice {
    /// Into `games`.
    at: usize,
    name: SharedString,
    /// Lower case, for the filter.
    search: String,
    store: SharedString,
}

impl Choice {
    fn of(games: &[model::Game], at: usize) -> Self {
        let (name, store) = (games[at].name.clone(), release_of(&games[at]).into());
        Self { at, search: name.to_lowercase(), name: name.into(), store }
    }
}

pub(super) struct List {
    purpose: Purpose,
    games: Arc<Vec<model::Game>>,
    /// In the order shown.
    choices: Vec<Choice>,
    /// The line over the caption: the executable or the game.
    subject: SharedString,
    /// Shows the choices it leaves, by index.
    filter: Filter,
}

impl List {
    pub(super) fn title(&self) -> Key {
        self.purpose.words().0
    }
}

impl GamePicker {
    /// Opens the trainer's choice for the listed game `id`.
    pub fn trainer(&mut self, id: &GameId, window: &mut Window, cx: &mut Context<Self>) {
        let library = self.library.read(cx);
        let (Some(list), Some(game)) = (library.list(), library.game(id)) else { return };
        let (records, own) = list.trainer_records(game);
        let choices = records.into_iter().map(|at| Choice::of(&list.catalog, at)).collect();
        let subject = match &game.store {
            Some(store) => format!("{}  {store}", game.name),
            None => game.name.to_string(),
        };
        let purpose = Purpose::Trainer { game: id.clone(), current: game.trainer_link().cloned(), own };
        let games = list.catalog.clone();
        self.open_list(purpose, games, choices, subject.into(), window, cx);
    }

    /// Which of `found`'s owners the executable is.
    pub(super) fn which(&mut self, found: Found, window: &mut Window, cx: &mut Context<Self>) {
        let mut choices: Vec<Choice> = found.owners.iter().map(|&at| Choice::of(&found.games, at)).collect();
        choices.sort_by(|a, b| by_name(&a.search, &b.search));
        let (games, subject) = (found.games.clone(), found.exe.display().to_string().into());
        self.open_list(Purpose::Which(found), games, choices, subject, window, cx);
    }

    /// Every catalog game with a trainer, by name, for `exe`, which none matched.
    pub(super) fn by_name(&mut self, exe: PathBuf, games: Arc<Vec<model::Game>>, window: &mut Window, cx: &mut Context<Self>) {
        let shown = (0..games.len()).filter(|&at| games[at].trainer.is_some());
        let mut choices: Vec<Choice> = shown.map(|at| Choice::of(&games, at)).collect();
        choices.sort_by(|a, b| by_name(&a.search, &b.search));
        let subject = exe.display().to_string().into();
        self.open_list(Purpose::Add { exe }, games, choices, subject, window, cx);
    }

    fn open_list(
        &mut self,
        purpose: Purpose,
        games: Arc<Vec<model::Game>>,
        choices: Vec<Choice>,
        subject: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let filter = Filter::new(key::PICKER_FILTER, Self::filter_mut, Self::refilter, Self::choose, window, cx);
        self.open(Shown::List(List { purpose, games, choices, subject, filter }), window, cx);
        // After the dialog took the focus for its card.
        if let Some(list) = self.list_mut() {
            list.filter.focus(window, cx);
        }
        self.refilter(cx);
    }

    fn filter_mut(&mut self) -> Option<&mut Filter> {
        self.list_mut().map(|list| &mut list.filter)
    }

    fn list_mut(&mut self) -> Option<&mut List> {
        match &mut self.shown {
            Some(Shown::List(list)) => Some(list),
            _ => None,
        }
    }

    /// The rows for the filter's text, the first selected.
    fn refilter(&mut self, cx: &mut Context<Self>) {
        let Some(list) = self.list_mut() else { return };
        let query = list.filter.query(cx);
        let choices = &list.choices;
        let rows = match &list.purpose {
            // The whole catalog waits for a name.
            Purpose::Add { .. } if query.is_empty() => Vec::new(),
            Purpose::Trainer { own, .. } if query.is_empty() => (0..*own).collect(),
            _ => (0..choices.len()).filter(|&at| choices[at].search.contains(&query)).collect(),
        };
        list.filter.show(rows);
        cx.notify();
    }

    /// `index`: into the choices.
    fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Shown::List(list)) = self.shown.as_ref().filter(|_| self.is_open(cx)) else { return };
        let (at, library) = (list.choices[index].at, self.library.clone());
        match &list.purpose {
            // Which game it is goes on to its trainer.
            Purpose::Which(found) => {
                let found = Found { owners: vec![at], ..found.clone() };
                return self.offer(found, window, cx);
            }
            Purpose::Add { exe } => {
                let (exe, games) = (exe.clone(), list.games.clone());
                library.update(cx, |library, cx| library.add(exe, games, Some(at), cx)).detach();
            }
            Purpose::Trainer { game, .. } => {
                let (game, trainer) = (game.clone(), listing::Choice::record(&list.games[at]));
                library.update(cx, |library, cx| library.set_trainer(&game, trainer, cx));
            }
        }
        self.dismiss(window, cx);
    }

    pub(super) fn list_body(&self, list: &List, cx: &mut Context<Self>) -> AnyElement {
        let tk = tokens(cx);
        let library = self.library.read(cx);
        let rows: Vec<_> = list
            .filter
            .shown
            .iter()
            .enumerate()
            .map(|(row, &index)| {
                let pick = &list.choices[index];
                let record = &list.games[pick.at];
                let in_library = || tf(cx, key::PICKER_IN_LIBRARY, &[("store", Arg::Str(&pick.store))]);
                let (tag, mods, in_use) = match &list.purpose {
                    // Picking it adds a source to the listed game.
                    Purpose::Which(_) | Purpose::Add { .. } if library.row_of(&record.id).is_some() => (in_library(), None, false),
                    Purpose::Which(_) | Purpose::Add { .. } => (pick.store.clone(), None, false),
                    Purpose::Trainer { current, .. } => {
                        let mods =
                            record.trainer.as_ref().map(|offer| tf(cx, key::TRAINER_MODS, &[("count", Arg::Num(offer.cheats.into()))]));
                        (pick.store.clone(), mods, current.as_ref() == Some(&record.id))
                    }
                };
                let trailing = tags(mods, tag, cx).when(in_use, |tags| tags.child(badge(t(cx, key::PICKER_IN_USE), Role::Accent)));
                choice(("choice", index), pick.name.clone(), None, row == list.filter.selected, cx)
                    .on_activate(cx.listener(move |view, _, window, cx| view.choose(index, window, cx)))
                    .child(trailing)
            })
            .collect();
        let (title, caption) = list.purpose.words();
        let title = t(cx, title);
        let field = list.filter.driving(title.clone(), Vec::new(), Self::filter_mut, cx);
        let (scroll, selected) = (&list.filter.scroll, list.filter.selected);
        let choices = grouped(area("choices", scroll), title, rows, &[], selected, cx);
        let none = list.filter.shown.is_empty() && !list.filter.query(cx).is_empty();
        let subject = clipped("picker-subject", Text::Code, list.subject.clone()).text_color(tk.color.text_3).min_w_0();
        body(Some(subject.into_any_element()), caption, field, choices, scroll, none, cx)
    }
}
