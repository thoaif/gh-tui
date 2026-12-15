//! A view as a tab: the view, the conditions you add on top of its saved filter, its tiles,
//! and where you are in it.

use ratatui::widgets::{ListState, TableState};

use super::theme;
use crate::fields::{Choice, Item, Kind, Registry, Type};
use crate::filter::{self, Cond, Filter, Key, Op, Operand, Query, Test};
use crate::stored::{COLORS, OptionConfig};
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

/// A condition on top of the view's saved filter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Temp {
    Tile(usize),
    Mine,
    Target(String),
    Label(String),
    Search(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Paint {
    /// The color an option names.
    Named(&'static str),
    Yellow,
    /// The place of an option of a select field of your own, for a color in turn.
    Other(usize),
}

pub(super) struct Tile {
    pub name: String,
    pub short: String,
    pub paint: Paint,
    pub glyph: Option<&'static str>,
    pub extra: bool,
    pub first: bool,
    pub field: String,
    filter: Filter,
    pub query: Query,
}

pub(super) struct Tab {
    pub view: View,
    pub saved: Result<Query, String>,
    pub badge: Option<Query>,
    pub prs: bool,
    pub issues: bool,
    pub tiles: Vec<Tile>,
    pub temps: Vec<(Temp, Query)>,
    pub search: String,
    pub sort: Option<Sort>,
    pub selected: Option<Id>,
    pub table: TableState,
    pub list: ListState,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Keys {
    pub prs: bool,
    pub issues: bool,
    pub tiles: usize,
}

impl Keys {
    /// A view of pull requests with the tiles of the shipped statuses.
    pub const PULL_REQUESTS: Self = Self {
        prs: true,
        issues: false,
        tiles: 5,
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
                for found in option_tiles(field, options, prs, issues) {
                    let values = found.ids.iter().map(|id| condition(&field.key, id, true));
                    let filter = Filter::Or(values.collect());
                    tiles.push(tile(found.name, found.short, found.paint, filter));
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

/// One tile of a select field: the options it counts, its name, its short name and its
/// color, and the number key its options give it.
struct Found<'f> {
    ids: Vec<&'f str>,
    name: String,
    short: String,
    paint: Paint,
    key: Option<u8>,
}

/// The tiles of the options of `field` that the items of the kinds shown can have, in the
/// order of their keys. Of a field that rules work out, those are the options a rule can give
/// those kinds. In a view of pull requests and issues, an option shares the tile of the
/// option it names in `same_as`.
fn option_tiles<'f>(
    field: &'f crate::fields::Field,
    options: &'f [Choice],
    prs: bool,
    issues: bool,
) -> Vec<Found<'f>> {
    let computed = field.computed();
    let shown = |id: &str| match computed {
        Some(computed) => {
            (prs && computed.gives(id, Kind::Pr)) || (issues && computed.gives(id, Kind::Issue))
        }
        None => true,
    };
    let config = |id: &str| computed.and_then(|computed| computed.option(id));
    let short = |choice: &Choice, option: Option<&OptionConfig>| {
        let short = option.and_then(|option| option.short.clone());
        short.unwrap_or_else(|| choice.name.clone())
    };
    let own = |index: usize, choice: &'f Choice| {
        let option = config(&choice.id);
        let color = option.and_then(|option| option.color.as_deref());
        let named = color.and_then(|color| COLORS.into_iter().find(|&known| known == color));
        Found {
            ids: vec![choice.id.as_str()],
            name: choice.name.clone(),
            short: short(choice, option),
            paint: named.map_or(Paint::Other(index), Paint::Named),
            key: option.and_then(|option| option.key),
        }
    };
    let mut found: Vec<Found> = Vec::new();
    let mut joining: Vec<(usize, &Choice, &str)> = Vec::new();
    for (index, choice) in options.iter().enumerate().filter(|(_, c)| shown(&c.id)) {
        let same = config(&choice.id).and_then(|option| option.same_as.as_deref());
        match same.filter(|&same| prs && issues && shown(same)) {
            Some(same) => joining.push((index, choice, same)),
            None => found.push(own(index, choice)),
        }
    }
    for (index, choice, same) in joining {
        match found.iter_mut().find(|found| found.ids.contains(&same)) {
            Some(shared) => {
                shared.ids.push(&choice.id);
                shared.name = format!("{} / {}", shared.name, choice.name);
                shared.short = format!("{} / {}", shared.short, short(choice, config(&choice.id)));
            }
            None => found.push(own(index, choice)),
        }
    }
    found.sort_by_key(|found| found.key.unwrap_or(u8::MAX));
    found
}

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
        assert_eq!(mine.tiles[3].paint, Paint::Named("mauve"));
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
