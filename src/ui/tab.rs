//! A view as a tab: the view, the conditions you add on top of its saved filter, its tiles,
//! and where you are in it.

use ratatui::widgets::{ListState, TableState};

use super::theme;
use crate::fields::{Item, Kind, Registry, Type};
use crate::filter::{self, Cond, Filter, Key, Op, Operand, Query, Test};
use crate::rules::{IssueStatus, Status};
use crate::views::{Sort, View};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Id {
    pub kind: Kind,
    pub number: u64,
}

impl Id {
    pub fn pr(number: u64) -> Self {
        Self {
            kind: Kind::Pr,
            number,
        }
    }

    pub fn issue(number: u64) -> Self {
        Self {
            kind: Kind::Issue,
            number,
        }
    }

    pub fn of(item: Item) -> Self {
        Self {
            kind: item.kind(),
            number: item.number(),
        }
    }
}

/// A condition on top of the view's saved filter. The tiles, `m`, `t`, `l` and `/` add
/// them, and `Esc` clears them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Temp {
    /// The tile at this place among the tab's tiles.
    Tile(usize),
    Mine,
    Target(String),
    Label(String),
    Search(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Paint {
    Status(Status),
    Yellow,
    /// The place of an option of a select field of your own, for a color in turn.
    Other(usize),
}

pub(super) struct Tile {
    pub name: String,
    pub short: String,
    pub paint: Paint,
    pub glyph: Option<&'static str>,
    /// A yes/no tile after the first field's, which is a chip in the tabs row while the
    /// tiles have no room for it.
    pub extra: bool,
    /// One of the first field's options, which the strip splits by.
    pub first: bool,
    /// The field's name, for the keys' help.
    pub field: String,
    filter: Filter,
    pub query: Query,
}

pub(super) struct Tab {
    pub view: View,
    /// The saved filter, or why it does not work.
    pub saved: Result<Query, String>,
    pub badge: Option<Query>,
    /// The kinds of item the saved filter can pass.
    pub prs: bool,
    pub issues: bool,
    pub tiles: Vec<Tile>,
    pub temps: Vec<(Temp, Query)>,
    /// What `/` has typed, which may not be a query yet.
    pub search: String,
    pub sort: Option<Sort>,
    pub selected: Option<Id>,
    pub table: TableState,
    pub list: ListState,
    /// Items read while this tab listed them. They stay until you leave it.
    pub kept: Vec<u64>,
}

impl Tab {
    pub fn new(view: View, registry: &Registry) -> Self {
        let mut tab = Self {
            sort: view.sort.clone(),
            view,
            saved: Err(String::new()),
            badge: None,
            prs: false,
            issues: false,
            tiles: Vec::new(),
            temps: Vec::new(),
            search: String::new(),
            selected: None,
            table: TableState::default(),
            list: ListState::default(),
            kept: Vec::new(),
        };
        tab.compile(registry);
        tab
    }

    /// Reads the view and the conditions again with `registry`, as when plugins load.
    pub fn compile(&mut self, registry: &Registry) {
        self.saved = Query::new(&self.view.filter, registry).map_err(|e| e.message);
        let can = |kind| self.saved.as_ref().is_ok_and(|query| query.can_match(kind));
        (self.prs, self.issues) = (can(Kind::Pr), can(Kind::Issue));
        self.badge = self
            .view
            .badge
            .as_ref()
            .and_then(|badge| Query::new(badge, registry).ok());
        self.tiles = tiles(&self.view.tiles, registry, self.prs, self.issues);
        let temps = std::mem::take(&mut self.temps);
        for (temp, _) in temps {
            let _ = self.add(temp, registry);
        }
    }

    pub fn has(&self, temp: &Temp) -> bool {
        self.temps.iter().any(|(other, _)| other == temp)
    }

    /// Adds `temp`, in place of one of its sort: one tile, one target, one label and one
    /// search at a time.
    pub fn add(&mut self, temp: Temp, registry: &Registry) -> Result<(), filter::Error> {
        let filter = match &temp {
            Temp::Tile(place) => match self.tiles.get(*place) {
                Some(tile) => tile.filter.clone(),
                None => return Ok(()),
            },
            Temp::Mine => condition("involves", "@me", false),
            Temp::Target(branch) => condition("base", branch, true),
            Temp::Label(label) => condition("labels", label, true),
            Temp::Search(text) => filter::parse(text)?,
        };
        let query = Query::compile(&filter, registry)?;
        self.temps
            .retain(|(other, _)| std::mem::discriminant(other) != std::mem::discriminant(&temp));
        self.temps.push((temp, query));
        Ok(())
    }

    pub fn remove(&mut self, keep: impl Fn(&Temp) -> bool) {
        self.temps.retain(|(temp, _)| keep(temp));
    }

    pub fn tile(&self) -> Option<usize> {
        self.temps.iter().find_map(|(temp, _)| match temp {
            Temp::Tile(place) => Some(*place),
            _ => None,
        })
    }

    pub fn target(&self) -> Option<&str> {
        self.temps.iter().find_map(|(temp, _)| match temp {
            Temp::Target(branch) => Some(branch.as_str()),
            _ => None,
        })
    }

    pub fn label(&self) -> Option<&str> {
        self.temps.iter().find_map(|(temp, _)| match temp {
            Temp::Label(label) => Some(label.as_str()),
            _ => None,
        })
    }

    pub fn applied_search(&self) -> Option<&str> {
        self.temps.iter().find_map(|(temp, _)| match temp {
            Temp::Search(text) => Some(text.as_str()),
            _ => None,
        })
    }

    /// The words the search looks for in titles, to mark them there.
    pub fn search_words(&self) -> Vec<String> {
        let Some(Ok(Filter::And(terms))) = self.applied_search().map(filter::parse) else {
            return Vec::new();
        };
        terms
            .into_iter()
            .filter_map(|term| match term {
                Filter::Cond(Cond {
                    test: Test::Word(word),
                    ..
                }) => Some(word.to_lowercase()),
                _ => None,
            })
            .collect()
    }

    pub fn keys(&self) -> Keys {
        Keys {
            prs: self.prs,
            issues: self.issues,
            tiles: self.tiles.len(),
        }
    }
}

/// What decides which of gh-tui's keys work in a tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Keys {
    pub prs: bool,
    pub issues: bool,
    pub tiles: usize,
}

impl Keys {
    /// A view of pull requests only, with a tile for each status: the keys a plugin cannot
    /// take.
    pub const PULL_REQUESTS: Self = Self {
        prs: true,
        issues: false,
        tiles: Status::ALL.len(),
    };
}

/// `KEY:VALUE`, the value in quotes when `quoted`, so that it is only ever text.
fn condition(key: &str, value: &str, quoted: bool) -> Filter {
    Filter::Cond(Cond {
        span: 0..0,
        test: Test::Field(
            Key {
                name: key.to_owned(),
                span: 0..0,
            },
            Operand {
                op: Op::Match,
                text: value.to_owned(),
                quoted,
                span: 0..0,
            },
        ),
    })
}

/// The tiles for the fields `keys`: one for each option of a select field, on the kinds of
/// item the tab shows, and one for the yes of a yes/no field. Where pull requests and issues
/// mix, an issue status shares the tile of the pull request status for the same move.
fn tiles(keys: &[String], registry: &Registry, prs: bool, issues: bool) -> Vec<Tile> {
    let mut tiles = Vec::new();
    for (place, key) in keys.iter().enumerate() {
        let Some(field) = registry.get(key) else {
            continue;
        };
        let tile = |name: String, short: String, paint, filter: Filter| Tile {
            name,
            short,
            paint,
            glyph: (field.key == "quiet").then_some(theme::QUIET_GLYPH),
            extra: place > 0 && field.ty == Type::YesNo,
            first: place == 0,
            field: field.name.clone(),
            query: Query::compile(&filter, registry).unwrap_or_else(|_| nothing()),
            filter,
        };
        match &field.ty {
            Type::Select(options) => {
                // The ids each tile counts, its name, its short name and its color.
                let mut found: Vec<(Vec<&str>, String, String, Paint)> = Vec::new();
                for (index, option) in options.iter().enumerate() {
                    let id = option.id.as_str();
                    let (pr_status, issue_status) = (Status::from_id(id), IssueStatus::from_id(id));
                    let on_pr = issue_status.is_none();
                    let on_issue = pr_status.is_none();
                    if !((prs && on_pr) || (issues && on_issue)) {
                        continue;
                    }
                    if let Some(status) = issue_status.filter(|_| prs) {
                        let pr = theme::same_move(status).id();
                        if let Some((ids, name, short, _)) =
                            found.iter_mut().find(|(ids, ..)| ids.first() == Some(&pr))
                        {
                            ids.push(id);
                            *name = format!("{name} / {}", status.name());
                            *short = format!("{short} / {}", status.short_name());
                            continue;
                        }
                    }
                    let (paint, short) = match (pr_status, issue_status) {
                        (Some(status), _) => (Paint::Status(status), status.short_name()),
                        (None, Some(status)) => {
                            (Paint::Status(theme::same_move(status)), status.short_name())
                        }
                        (None, None) => (Paint::Other(index), option.name.as_str()),
                    };
                    found.push((vec![id], option.name.clone(), short.to_owned(), paint));
                }
                for (ids, name, short, paint) in found {
                    let values = ids.iter().map(|id| condition(&field.key, id, true));
                    tiles.push(tile(name, short, paint, Filter::Or(values.collect())));
                }
            }
            Type::YesNo => {
                let filter = Filter::Cond(Cond {
                    span: 0..0,
                    test: Test::Yes(Key {
                        name: field.key.clone(),
                        span: 0..0,
                    }),
                });
                tiles.push(tile(
                    field.name.clone(),
                    field.name.clone(),
                    Paint::Yellow,
                    filter,
                ));
            }
            _ => {}
        }
    }
    tiles
}

/// A query no item passes, for a tile whose field went away.
fn nothing() -> Query {
    Query::new("is:pr is:issue", &Registry::new([])).expect("a query of kinds")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn tab(name: &str) -> Tab {
        let views = crate::views::views(&Config::default(), "acme/rocket");
        let view = views.into_iter().find(|view| view.name == name).unwrap();
        Tab::new(view, &Registry::new([]))
    }

    fn names(tab: &Tab) -> Vec<&str> {
        tab.tiles.iter().map(|tile| tile.name.as_str()).collect()
    }

    #[test]
    fn a_tab_knows_the_kinds_its_filter_can_pass() {
        let list = tab("list");
        assert!(list.prs && !list.issues);
        let issues = tab("issues");
        assert!(!issues.prs && issues.issues);
        let mine = tab("mine");
        assert!(mine.prs && mine.issues);
    }

    #[test]
    fn tiles_count_the_statuses_of_the_kinds_shown_and_mixed_ones_share() {
        assert_eq!(
            names(&tab("list")),
            [
                "Not Reviewed",
                "Review Requested",
                "Changes Requested",
                "Author Responded",
                "Reviewed"
            ]
        );
        let issues = tab("issues");
        assert_eq!(
            names(&issues),
            [
                "New",
                "Assigned",
                "Answered",
                "Needs Reply",
                "Fix Open",
                "Quiet"
            ]
        );
        assert!(issues.tiles[5].extra && !issues.tiles[5].first);
        assert_eq!(issues.tiles[5].glyph, Some(theme::QUIET_GLYPH));
        let mine = tab("mine");
        assert_eq!(names(&mine)[3], "Author Responded / Needs Reply");
        assert_eq!(mine.tiles[3].short, "Responded / Reply");
        assert_eq!(mine.tiles[3].paint, Paint::Status(Status::AuthorResponded));
        assert_eq!(mine.tiles.len(), 5);
    }

    #[test]
    fn a_condition_takes_the_place_of_one_of_its_sort() {
        let registry = Registry::new([]);
        let mut tab = tab("issues");
        tab.add(Temp::Tile(2), &registry).unwrap();
        tab.add(Temp::Label("bug".into()), &registry).unwrap();
        tab.add(Temp::Tile(5), &registry).unwrap();
        tab.add(Temp::Label("ui".into()), &registry).unwrap();
        assert_eq!(tab.tile(), Some(5));
        assert_eq!(tab.label(), Some("ui"));
        assert_eq!(tab.temps.len(), 2);
        let error = tab.add(Temp::Search("efort:3".into()), &registry);
        assert!(error.is_err());
        assert_eq!(
            tab.applied_search(),
            None,
            "a search that fails is not added"
        );
        tab.add(
            Temp::Search("Login \"two words\" -bug label:x".into()),
            &registry,
        )
        .unwrap();
        assert_eq!(tab.search_words(), ["login", "two words"]);
    }
}
