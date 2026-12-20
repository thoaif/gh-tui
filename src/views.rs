//! Views: what a tab shows. A view picks its items with a filter, and names its columns,
//! how it sorts, what its tiles count and what the badge beside its name counts. The
//! default views are in `defaults.toml`, built into the binary. `[view.NAME]` in the config
//! adds a view, or replaces the default view of that name, and
//! `[repo."OWNER/NAME".view.NAME]` does the same for one repository. The TUI's tabs and
//! `gh-tui list --view` read them from here.

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::fmt;

use anyhow::{Context as _, Result, anyhow, bail};
use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer};

use crate::computed::Computed;
use crate::config::Config;
use crate::fields::{Context, Item, Kind, Registry, Type, Value};
use crate::filter::{self, Query};
use crate::rules::RepoRules;
use crate::stored::{self, StoredField};

pub const PLUGINS: &str = "plugin.*";

const DEFAULTS: &str = include_str!("defaults.toml");

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Def {
    pub filter: String,
    pub columns: Vec<String>,
    pub drop: Vec<String>,
    pub sort: Option<String>,
    #[serde(deserialize_with = "one_or_more")]
    pub tiles: Vec<String>,
    pub badge: Option<String>,
    pub layout: Layout,
    pub hidden: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    #[default]
    Table,
    Stacks,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Defs(pub Vec<(String, Def)>);

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub order: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub name: String,
    pub filter: String,
    pub columns: Vec<Column>,
    pub sort: Option<Sort>,
    pub tiles: Vec<String>,
    pub badge: Option<String>,
    pub layout: Layout,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    /// A field's key, or [`PLUGINS`].
    pub field: String,
    /// Its place in the order the columns drop on a narrow terminal, 0 the first, or `None`
    /// when it always shows.
    pub drop: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sort {
    pub field: String,
    pub descending: bool,
}

impl Sort {
    pub fn new(text: &str) -> Self {
        let (field, descending) = match text.strip_prefix('-') {
            Some(field) => (field, true),
            None => (text, false),
        };
        Self {
            field: field.to_owned(),
            descending,
        }
    }
}

impl Sort {
    pub fn text(&self) -> String {
        let minus = if self.descending { "-" } else { "" };
        format!("{minus}{}", self.field)
    }

    pub fn compare(&self, a: Item, b: Item, registry: &Registry, cx: &Context) -> Ordering {
        let by_value = match registry.get(&self.field) {
            Some(field) => match (field.value(a, cx), field.value(b, cx)) {
                (Some(x), Some(y)) => {
                    let order = compare_values(&x, &y, &field.ty);
                    if self.descending {
                        order.reverse()
                    } else {
                        order
                    }
                }
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            },
            None => Ordering::Equal,
        };
        by_value
            .then(a.key().cmp(&b.key()))
            .then((a.kind() == Kind::Issue).cmp(&(b.kind() == Kind::Issue)))
    }
}

fn compare_values(a: &Value, b: &Value, ty: &Type) -> Ordering {
    let lower =
        |texts: &[String]| -> Vec<String> { texts.iter().map(|t| t.to_lowercase()).collect() };
    match (a, b) {
        (Value::Text(x), Value::Text(y)) => x.to_lowercase().cmp(&y.to_lowercase()),
        (Value::People(x), Value::People(y)) | (Value::Tags(x), Value::Tags(y)) => {
            lower(x).cmp(&lower(y))
        }
        (Value::Select(x), Value::Select(y)) => {
            let place = |id: &str| match ty {
                Type::Select(options) => options.iter().position(|option| option.id == id),
                _ => None,
            };
            place(x).cmp(&place(y))
        }
        (Value::Number(x), Value::Number(y)) => x.cmp(y),
        (Value::Time(x), Value::Time(y)) => x.cmp(y),
        (Value::YesNo(x), Value::YesNo(y)) => x.cmp(y),
        (Value::Refs(x), Value::Refs(y)) => x.cmp(y),
        _ => Ordering::Equal,
    }
}

impl View {
    pub(crate) fn check_plugins(&self, registry: &Registry) -> Result<()> {
        let columns = self.columns.iter().map(|column| ("columns", &column.field));
        let sort = self.sort.iter().map(|sort| ("sort", &sort.field));
        for (setting, key) in columns.chain(sort) {
            if crate::fields::plugin_value(key) && registry.get(key).is_none() {
                bail!("{setting}: {}", filter::not_a_field(key, registry));
            }
        }
        check_tiles(&self.tiles, registry)
    }

    pub fn title(&self) -> String {
        let mut chars = self.name.chars();
        let Some(first) = chars.next() else {
            return String::new();
        };
        first
            .to_uppercase()
            .chain(chars.map(|c| if c == '_' { ' ' } else { c }))
            .collect()
    }

    fn new(name: String, def: Def) -> Self {
        let columns = def
            .columns
            .into_iter()
            .map(|field| Column {
                drop: def.drop.iter().position(|dropped| *dropped == field),
                field,
            })
            .collect();
        Self {
            name,
            filter: def.filter,
            columns,
            sort: def.sort.as_deref().map(Sort::new),
            tiles: def.tiles,
            badge: def.badge,
            layout: def.layout,
        }
    }
}

pub fn views(config: &Config, repo: &str) -> Vec<View> {
    merged(config, Some(repo))
        .into_iter()
        .filter(|entry| !entry.def.hidden)
        .map(|entry| View::new(entry.name, entry.def))
        .collect()
}

pub fn check(config: &Config) -> Result<()> {
    let mut names: Vec<&str> = Vec::new();
    let defaults = defaults();
    let written =
        std::iter::once(&config.view).chain(config.repo.values().map(|rules| &rules.view));
    for (name, _) in defaults.0.iter().chain(written.flat_map(|defs| &defs.0)) {
        if !names.contains(&name.as_str()) {
            names.push(name);
        }
    }
    if let Some(name) = config
        .views
        .order
        .iter()
        .find(|name| !names.contains(&name.as_str()))
    {
        bail!(
            "[views] order names {name}, which is not a view. The views are {}.",
            names.join(", ")
        );
    }
    let repos = std::iter::once(None).chain(config.repo.keys().map(|repo| Some(repo.as_str())));
    let mut unknown: Vec<&String> = config.unread.fields.iter().collect();
    let mut registry = Registry::new([]);
    for repo in repos {
        let stored = stored_fields(config, repo)?;
        let computed = Computed::new(config, repo);
        for field in computed.fields().iter().filter(|field| field.live) {
            if let Some(key) = config
                .unread
                .fields
                .iter()
                .find(|k| k.eq_ignore_ascii_case(&field.key))
            {
                bail!("[unread] fields: {key} depends on a plugin. Only the TUI runs plugins.");
            }
            if field.manual.is_some() {
                bail!(
                    "{} depends on a plugin. A field with a manual setting needs rules that also work outside the TUI.",
                    field.key
                );
            }
        }
        registry = Registry::new([])
            .with_stored(&stored)
            .with_computed(computed.fields());
        unknown.retain(|key| registry.get(key).is_none());
        let entries = merged(config, repo);
        if entries.iter().all(|entry| entry.def.hidden) {
            let place = repo.map_or_else(String::new, |repo| format!(" in {repo}"));
            bail!("Every view is hidden{place}. Leave one, for gh-tui to open on.");
        }
        for entry in entries {
            check_def(&entry.def, &stored, &computed)
                .with_context(|| format!("in {}", entry.from))?;
        }
    }
    if let Some(key) = unknown.first() {
        let why = match key.strip_prefix("plugin.") {
            Some(_) => format!("{key} is a plugin's, and gh-tui list runs no plugins."),
            None => filter::not_a_field(key, &registry),
        };
        bail!("[unread] fields: {why}");
    }
    let inbox = ["was", "changed"];
    if let Some(key) = config
        .unread
        .fields
        .iter()
        .find(|key| inbox.contains(&key.as_str()))
    {
        bail!("[unread] fields: {key} comes from the inbox, which follows these fields.");
    }
    Ok(())
}

/// The fields of your own that `repo` has, or that a repository the config does not name
/// has: `[field.KEY]`, with `[repo."OWNER/NAME".field.KEY]` in place of the same key.
fn stored_fields(config: &Config, repo: Option<&str>) -> Result<Vec<StoredField>> {
    match repo {
        Some(repo) => stored::fields(config, repo),
        None => stored::defined(config.field.clone()),
    }
}

struct Entry {
    name: String,
    def: Def,
    from: String,
}

fn merged(config: &Config, repo: Option<&str>) -> Vec<Entry> {
    let rules = repo.map(|repo| config.rules(repo)).unwrap_or_default();
    let scope = scope(&rules);
    let mut entries: Vec<Entry> = defaults()
        .0
        .into_iter()
        .map(|(name, mut def)| {
            if !scope.is_empty() && shows_prs(&def.filter) {
                def.filter = format!("{} {scope}", def.filter);
            }
            Entry {
                from: format!("the default view {name}"),
                name,
                def,
            }
        })
        .collect();
    let mut over = |defs: &Defs, table: &str| {
        for (name, def) in &defs.0 {
            let from = format!("[{table}view.{name}]");
            match entries.iter_mut().find(|entry| entry.name == *name) {
                Some(entry) => (entry.def, entry.from) = (def.clone(), from),
                None => entries.push(Entry {
                    name: name.clone(),
                    def: def.clone(),
                    from,
                }),
            }
        }
    };
    over(&config.view, "");
    if let Some(repo) = repo {
        over(&rules.view, &format!("repo.\"{repo}\"."));
    }
    let order = &config.views.order;
    entries.sort_by_key(|entry| {
        let place = order.iter().position(|name| *name == entry.name);
        place.unwrap_or(usize::MAX)
    });
    entries
}

fn scope(rules: &RepoRules) -> String {
    let drafts = (!rules.include_drafts).then(|| "-is:draft".to_owned());
    let bases = rules
        .skip_bases
        .iter()
        .map(|base| format!("-base:\"{base}\""));
    drafts
        .into_iter()
        .chain(bases)
        .collect::<Vec<_>>()
        .join(" ")
}

fn shows_prs(filter: &str) -> bool {
    Query::new(filter, &Registry::new([])).is_ok_and(|query| query.can_match(Kind::Pr))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Defaults {
    view: Defs,
    /// The fields gh-tui ships, which `stored` and `computed` read.
    #[serde(rename = "field")]
    _field: serde::de::IgnoredAny,
}

fn defaults() -> Defs {
    toml::from_str::<Defaults>(DEFAULTS)
        .expect("the tests load defaults.toml")
        .view
}

fn check_def(def: &Def, stored: &[StoredField], computed: &Computed) -> Result<()> {
    let registry = registry(def)
        .with_stored(stored)
        .with_computed(computed.fields());
    let query = |what: &str, text: &str| {
        Query::new(text, &registry).map_err(|e| anyhow!("{what}: {}", e.show(text)))
    };
    let filter = query("filter", &def.filter)?;
    if let Some(badge) = &def.badge {
        query("badge", badge)?;
    }
    let field = |what: &str, key: &str| {
        registry
            .get(key)
            .ok_or_else(|| anyhow!("{what}: {}", filter::not_a_field(key, &registry)))
    };
    for column in def.columns.iter().filter(|column| *column != PLUGINS) {
        field("columns", column)?;
    }
    if let Some(dropped) = def
        .drop
        .iter()
        .find(|dropped| !def.columns.contains(dropped))
    {
        bail!("drop: {dropped} is not one of the columns.");
    }
    if let Some(sort) = &def.sort {
        field("sort", &Sort::new(sort).field)?;
    }
    check_tiles(&def.tiles, &registry)?;
    if def.layout == Layout::Stacks && (filter.can_match(Kind::Issue) || filter.only_units()) {
        bail!("layout = \"stacks\" draws only pull requests, so its filter needs is:pr.");
    }
    Ok(())
}

fn check_tiles(tiles: &[String], registry: &Registry) -> Result<()> {
    for tile in tiles {
        let field = registry
            .get(tile)
            .ok_or_else(|| anyhow!("tiles: {}", filter::not_a_field(tile, registry)))?;
        let ty = &field.ty;
        if !field.pending_plugin() && !matches!(ty, Type::Select(_) | Type::YesNo) {
            bail!(
                "tiles: {tile} is a {} field. Tiles count the options of a select field, or \
                 the yes of a yes/no one.",
                ty.name()
            );
        }
    }
    Ok(())
}

fn registry(def: &Def) -> Registry {
    let mut keys: Vec<String> = def.columns.iter().chain(&def.tiles).cloned().collect();
    keys.extend(def.sort.as_deref().map(|sort| Sort::new(sort).field));
    for text in std::iter::once(&def.filter).chain(&def.badge) {
        if let Ok(filter) = filter::parse(text) {
            keys.extend(filter.keys().into_iter().map(filter::Key::field));
        }
    }
    let mut plugins = BTreeSet::new();
    for key in &mut keys {
        key.make_ascii_lowercase();
        if let Some(name) = key.strip_prefix("plugin.")
            && key != PLUGINS
        {
            plugins.insert(name);
        }
    }
    Registry::new(plugins.into_iter().map(|name| (name, ' ')))
}

fn one_or_more<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMore {
        One(String),
        More(Vec<String>),
    }
    Ok(match OneOrMore::deserialize(deserializer)? {
        OneOrMore::One(one) => vec![one],
        OneOrMore::More(more) => more,
    })
}

impl<'de> Deserialize<'de> for Defs {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct InOrder;
        impl<'de> Visitor<'de> for InOrder {
            type Value = Defs;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("views by name")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Defs, A::Error> {
                let mut defs = Vec::new();
                while let Some(entry) = map.next_entry()? {
                    defs.push(entry);
                }
                Ok(Defs(defs))
            }
        }
        deserializer.deserialize_map(InOrder)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fields::{Context, Item};
    use crate::github;
    use crate::records::Records;
    use crate::rules;

    fn config(text: &str) -> Config {
        toml::from_str(text).unwrap_or_else(|e| panic!("{e}"))
    }

    fn names(views: &[View]) -> Vec<&str> {
        views.iter().map(|view| view.name.as_str()).collect()
    }

    fn view<'v>(views: &'v [View], name: &str) -> &'v View {
        views.iter().find(|view| view.name == name).unwrap()
    }

    fn error(config: &Config) -> String {
        let error = check(config).expect_err("the check fails");
        error
            .chain()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(" / ")
    }

    #[test]
    fn the_default_views_come_in_the_order_of_the_tabs_and_pass_the_check() {
        let config = Config::default();
        check(&config).unwrap();
        let views = views(&config, "acme/rocket");
        assert_eq!(
            names(&views),
            [
                "work",
                "inbox",
                "my_move",
                "reviewing",
                "mine",
                "stacks",
                "issues"
            ]
        );
        let work = view(&views, "work");
        assert_eq!(work.filter, "is:unit");
        assert_eq!(work.tiles, ["stage"]);
        assert_eq!(view(&views, "my_move").filter, "is:unit next:@me");
        assert_eq!(view(&views, "reviewing").filter, "is:unit role:reviewer");
        let inbox = view(&views, "inbox");
        assert_eq!(inbox.badge.as_deref(), Some("is:unread"));
        let changed = Sort {
            field: "changed".into(),
            descending: true,
        };
        assert_eq!(inbox.sort, Some(changed));
        assert_eq!(view(&views, "stacks").layout, Layout::Stacks);
        assert_eq!(view(&views, "issues").tiles, ["status", "quiet"]);
        assert_eq!(view(&views, "mine").tiles, ["status"]);
    }

    #[test]
    fn issues_and_the_views_of_units_have_their_columns() {
        let views = views(&Config::default(), "acme/rocket");
        let columns = |name: &str| -> Vec<(String, Option<usize>)> {
            let view = view(&views, name);
            let columns = view.columns.iter();
            columns.map(|c| (c.field.clone(), c.drop)).collect()
        };
        let units = [
            ("refs", None),
            ("plugin.*", None),
            ("title", None),
            ("stage", None),
            ("next", Some(1)),
            ("updated", Some(0)),
        ];
        let issues = [
            ("number", None),
            ("title", None),
            ("status", None),
            ("fixes", Some(5)),
            ("labels", Some(4)),
            ("notes", Some(3)),
            ("author", Some(2)),
            ("assignees", Some(1)),
            ("comments", Some(0)),
            ("updated", None),
        ];
        let owned = |columns: &[(&str, Option<usize>)]| -> Vec<(String, Option<usize>)> {
            columns.iter().map(|&(f, d)| (f.to_owned(), d)).collect()
        };
        for name in ["work", "my_move", "reviewing"] {
            assert_eq!(columns(name), owned(&units), "{name}");
        }
        assert_eq!(columns("issues"), owned(&issues));
    }

    fn shown(config: &Config, name: &str) -> Vec<u64> {
        let now = "2026-12-08T09:00:00Z".parse().unwrap();
        let pages = include_str!("../tests/fixtures/rocket.json");
        let snapshot = github::parse("acme/rocket", pages, now).unwrap();
        let everything = RepoRules {
            include_drafts: true,
            ..RepoRules::default()
        };
        let prs = rules::rows(&snapshot, &everything);
        let pages = include_str!("../tests/fixtures/issues.json");
        let issues = github::parse_issues("acme/rocket", pages, now).unwrap();
        let issues = rules::issue_rows(&issues, now, 30);
        let views = views(config, "acme/rocket");
        let query = Query::new(&view(&views, name).filter, &Registry::new([])).unwrap();
        let records = Records::default();
        let cx = Context {
            viewer: &snapshot.viewer,
            now,
            records: &records,
            marks: Vec::new(),
        };
        let items = prs
            .iter()
            .map(Item::Pr)
            .chain(issues.iter().map(Item::Issue));
        items
            .filter(|&item| query.matches(item, &cx))
            .map(|item| item.number().unwrap())
            .collect()
    }

    fn listed(config: &Config) -> Vec<u64> {
        let now = "2026-12-08T09:00:00Z".parse().unwrap();
        let pages = include_str!("../tests/fixtures/rocket.json");
        let snapshot = github::parse("acme/rocket", pages, now).unwrap();
        let rows = rules::rows(&snapshot, &config.rules("acme/rocket"));
        rows.iter().map(|row| row.pr.number).collect()
    }

    #[test]
    fn stacks_shows_the_pull_requests_listed_today_issues_every_issue_and_work_neither() {
        let config = Config::default();
        let listed = listed(&config);
        assert!(!listed.contains(&117), "#117 is a draft");
        assert_eq!(shown(&config, "stacks"), listed);
        assert_eq!(shown(&config, "work"), [0; 0], "units only");
        let now = "2026-12-08T09:00:00Z".parse().unwrap();
        let pages = include_str!("../tests/fixtures/issues.json");
        let issues = github::parse_issues("acme/rocket", pages, now).unwrap();
        let open: Vec<u64> = issues.issues.iter().map(|issue| issue.number).collect();
        assert_eq!(shown(&config, "issues"), open);
    }

    #[test]
    fn include_drafts_and_skip_bases_change_the_default_filters() {
        let config = config(
            r#"
            [repo."Acme/Rocket"]
            include_drafts = true
            skip_bases = ["release/1.x", "fusion/stage-1"]
            "#,
        );
        check(&config).unwrap();
        let listed = listed(&config);
        assert!(listed.contains(&117), "#117 is a draft");
        assert!(!listed.contains(&112), "#112 is into release/1.x");
        assert_eq!(shown(&config, "stacks"), listed);
        let views = views(&config, "acme/rocket");
        assert_eq!(
            view(&views, "mine").filter,
            "involves:@me -base:\"release/1.x\" -base:\"fusion/stage-1\""
        );
        assert_eq!(
            view(&views, "issues").filter,
            "is:issue",
            "no pull requests there"
        );
        assert_eq!(
            view(&views, "work").filter,
            "is:unit",
            "a unit keeps its drafts and pull requests into any branch"
        );
        let other = super::views(&config, "acme/other");
        assert_eq!(view(&other, "stacks").filter, "is:pr -is:draft");
    }

    #[test]
    fn a_view_of_the_config_replaces_the_default_of_its_name_and_hidden_hides_it() {
        let config = config(
            r#"
            [view.mine]
            filter = "author:@me"
            columns = ["number", "title"]

            [view.stacks]
            hidden = true

            [view.waiting]
            filter = "is:pr requested:@me"
            "#,
        );
        check(&config).unwrap();
        let views = views(&config, "acme/rocket");
        assert_eq!(
            names(&views),
            [
                "work",
                "inbox",
                "my_move",
                "reviewing",
                "mine",
                "issues",
                "waiting"
            ]
        );
        let mine = view(&views, "mine");
        assert_eq!(mine.filter, "author:@me", "as written: no -is:draft");
        assert_eq!(mine.sort, None, "nothing of the default stays");
        assert_eq!(
            mine.columns,
            [
                Column {
                    field: "number".into(),
                    drop: None
                },
                Column {
                    field: "title".into(),
                    drop: None
                }
            ]
        );
    }

    #[test]
    fn views_order_puts_the_views_it_names_first() {
        let config = config(
            r#"
            [view.zeta]
            filter = "is:pr"

            [view.alpha]
            filter = "is:issue"

            [views]
            order = ["issues", "alpha", "inbox"]
            "#,
        );
        check(&config).unwrap();
        assert_eq!(
            names(&views(&config, "acme/rocket")),
            [
                "issues",
                "alpha",
                "inbox",
                "work",
                "my_move",
                "reviewing",
                "mine",
                "stacks",
                "zeta"
            ],
            "the rest as the defaults and the config write them"
        );
    }

    #[test]
    fn a_repository_view_is_for_that_repository_only() {
        let config = config(
            r#"
            [view.release]
            filter = "is:pr base:main"

            [repo."Acme/Rocket".view.release]
            filter = "is:pr base:release/1.x"

            [repo."Acme/Rocket".view.inbox]
            hidden = true
            "#,
        );
        check(&config).unwrap();
        let rocket = views(&config, "acme/rocket");
        assert_eq!(
            names(&rocket),
            [
                "work",
                "my_move",
                "reviewing",
                "mine",
                "stacks",
                "issues",
                "release"
            ]
        );
        assert_eq!(view(&rocket, "release").filter, "is:pr base:release/1.x");
        let other = super::views(&config, "acme/other");
        assert_eq!(names(&other)[1], "inbox");
        assert_eq!(view(&other, "release").filter, "is:pr base:main");
    }

    #[test]
    fn an_unknown_field_is_an_error_that_lists_the_fields() {
        let message = error(&config("[view.x]\ncolumns = [\"number\", \"efort\"]"));
        assert!(
            message.starts_with(
                "in [view.x] / columns: efort is not a field. The fields are number, kind,"
            ),
            "{message}"
        );
        let message = error(&config("[view.x]\nfilter = \"is:pr efort:>3\""));
        assert!(
            message.starts_with("in [view.x] / filter: efort is not a field."),
            "{message}"
        );
        assert!(
            message.ends_with("\n  is:pr efort:>3\n        ^^^^^"),
            "{message}"
        );
        let message = error(&config("[view.x]\nsort = \"-efort\""));
        assert!(message.starts_with("in [view.x] / sort: efort is not a field."));
        let message = error(&config("[view.x]\ntiles = [\"status\", \"efort\"]"));
        assert!(message.starts_with("in [view.x] / tiles: efort is not a field."));
        let message = error(&config("[view.x]\nbadge = \"has:efort\""));
        assert!(message.starts_with("in [view.x] / badge: efort is not a field."));
    }

    #[test]
    fn a_filter_that_does_not_parse_points_at_the_problem() {
        let message = error(&config("[view.x]\nfilter = 'is:pr title:\"login'"));
        assert_eq!(
            message,
            "in [view.x] / filter: The quote is never closed. Put a \" after the last word.\n  \
             is:pr title:\"login\n              ^^^^^^"
        );
        let message = error(&config(
            "[repo.\"acme/rocket\".view.x]\nfilter = \"status:reviewd\"",
        ));
        assert!(
            message.starts_with("in [repo.\"acme/rocket\".view.x] / filter: status has no option"),
            "{message}"
        );
    }

    #[test]
    fn the_rest_of_a_view_is_checked_too() {
        assert_eq!(
            error(&config(
                "[view.x]\ncolumns = [\"title\"]\ndrop = [\"author\"]"
            )),
            "in [view.x] / drop: author is not one of the columns."
        );
        assert_eq!(
            error(&config("[view.x]\ntiles = \"author\"")),
            "in [view.x] / tiles: author is a people field. Tiles count the options of a \
             select field, or the yes of a yes/no one."
        );
        let stacks = |filter: &str| {
            error(&config(&format!(
                "[view.x]\nfilter = \"{filter}\"\nlayout = \"stacks\""
            )))
        };
        assert_eq!(
            stacks("label:bug"),
            "in [view.x] / layout = \"stacks\" draws only pull requests, so its filter needs \
             is:pr."
        );
        assert!(
            stacks("is:unit").ends_with("needs is:pr."),
            "{}",
            stacks("is:unit")
        );
        assert_eq!(
            error(&config("[views]\norder = [\"inbox\", \"lsit\"]")),
            "[views] order names lsit, which is not a view. The views are work, inbox, \
             my_move, reviewing, mine, stacks, issues."
        );
        let skip = config("[repo.\"acme/rocket\"]\nskip_bases = ['say\"hi']");
        assert!(
            error(&skip).starts_with("in the default view inbox / filter:"),
            "{}",
            error(&skip)
        );
        let hidden = [
            "work",
            "inbox",
            "my_move",
            "reviewing",
            "mine",
            "stacks",
            "issues",
        ]
        .map(|name| format!("[view.{name}]\nhidden = true\n"))
        .concat();
        assert_eq!(
            error(&config(&hidden)),
            "Every view is hidden. Leave one, for gh-tui to open on."
        );
        assert!(toml::from_str::<Config>("[view.x]\nfilters = \"is:pr\"").is_err());
        assert!(toml::from_str::<Config>("[view.x]\nlayout = \"tree\"").is_err());
        assert!(toml::from_str::<Config>("[views]\norder = \"inbox\"").is_err());
    }

    #[test]
    fn a_view_reads_the_fields_of_your_own_that_its_repository_has() {
        let config = config(
            r#"
            [field.effort]
            on = "pr"
            type = "scale"
            min = 1
            max = 5

            [field.area]
            type = "text"

            [view.heavy]
            filter = "is:pr effort:>=3 area:ui"
            columns = ["number", "title", "effort"]
            sort = "-effort"

            [repo."Acme/Rocket".field.area]
            options = ["ui", "core"]

            [repo."Acme/Rocket".field.risk]
            type = "yes/no"

            [repo."Acme/Rocket".view.risky]
            filter = "is:risk"
            tiles = ["area", "risk"]
            "#,
        );
        check(&config).unwrap_or_else(|e| panic!("{e:?}"));

        let mut global = config.clone();
        global.view.0.push((
            "risky".into(),
            Def {
                filter: "is:risk".into(),
                ..Def::default()
            },
        ));
        assert!(
            error(&global).starts_with("in [view.risky] / filter: is: takes pr,"),
            "risk is a field of acme/rocket only: {}",
            error(&global)
        );

        let mut text = config.clone();
        text.repo.clear();
        text.view.0.push((
            "areas".into(),
            Def {
                tiles: vec!["area".into()],
                ..Def::default()
            },
        ));
        assert!(
            error(&text).starts_with("in [view.areas] / tiles: area is a text field."),
            "without the repository's select field: {}",
            error(&text)
        );
    }

    #[test]
    fn a_plugin_field_passes_since_plugins_load_later() {
        let config = config(
            r#"
            [view.ci]
            filter = "is:pr plugin.ci:✓ -has:plugin.lint"
            columns = ["number", "plugin.ci", "plugin.*", "title"]
            "#,
        );
        check(&config).unwrap();
    }

    #[test]
    fn a_config_file_with_a_broken_view_does_not_load() {
        let path = std::env::temp_dir().join(format!("gh-tui-views-{}.toml", std::process::id()));
        std::fs::write(&path, "[view.x]\nfilter = \"efort:3\"\n").unwrap();
        let error = Config::load(Some(&path)).unwrap_err();
        let _ = std::fs::remove_file(&path);
        let chain: Vec<String> = error.chain().map(ToString::to_string).collect();
        assert_eq!(chain[0], format!("in config file {}", path.display()));
        assert_eq!(chain[1], "in [view.x]");
        assert!(chain[2].starts_with("filter: efort is not a field."));
    }

    #[test]
    fn live_rules_cannot_reach_the_inbox_or_values_kept_by_hand() {
        let fields = r#"
            [field.report]
            options = ["bad"]
            rules = [{ when = "PLUGIN.tests.result:failed", then = "bad" }]
            [repo."acme/rocket".field.alert]
            options = ["red"]
            rules = [{ when = "pr.Report:bad", then = "red" }]
        "#;
        check(&config(fields)).unwrap();
        for key in ["report", "ALERT", "plugin.tests.result"] {
            let text = format!("{fields}\n[unread]\nfields = [\"{key}\"]");
            let reason = error(&config(&text));
            assert!(
                reason.contains(key) && reason.contains("plugin"),
                "{reason}"
            );
        }
        let text = format!("{fields}\nmanual = {{ until = \"rules\" }}");
        assert!(error(&config(&text)).contains("manual"));
        let text = format!(
            r#"{fields}
            [[field.status.extra]]
            before = "reviewed"
            when = "report:bad"
            then = "changes_requested"
        "#
        );
        assert!(error(&config(&text)).contains("status"));
    }

    #[test]
    fn unread_fields_name_fields_that_do_not_come_from_the_inbox() {
        let own = "[unread]\nfields = [\"status\", \"effort\"]\n\
                   [repo.\"acme/rocket\".field.effort]\ntype = \"number\"";
        check(&config(own)).unwrap_or_else(|e| panic!("{e:?}"));
        for (text, wanted) in [
            (
                "[unread]\nfields = [\"efort\"]",
                "[unread] fields: efort is not a field. The fields are number,",
            ),
            (
                "[unread]\nfields = [\"plugin.ci\"]",
                "[unread] fields: plugin.ci is a plugin's, and gh-tui list runs no plugins.",
            ),
            (
                "[unread]\nfields = [\"status\", \"was\"]",
                "[unread] fields: was comes from the inbox",
            ),
        ] {
            let error = error(&config(text));
            assert!(error.starts_with(wanted), "{text}: {error}");
        }
    }

    #[test]
    fn a_tab_is_named_after_its_view() {
        let config = config("[view.my_move]\nfilter = \"is:pr\"");
        let views = views(&config, "acme/rocket");
        assert_eq!(view(&views, "inbox").title(), "Inbox");
        assert_eq!(view(&views, "my_move").title(), "My move");
    }

    #[test]
    fn a_sort_puts_items_without_a_value_last_either_way() {
        let now = "2026-12-08T09:00:00Z".parse().unwrap();
        let pages = include_str!("../tests/fixtures/rocket.json");
        let snapshot = github::parse("acme/rocket", pages, now).unwrap();
        let rows = rules::rows(&snapshot, &RepoRules::default());
        let pages = include_str!("../tests/fixtures/issues.json");
        let issues = github::parse_issues("acme/rocket", pages, now).unwrap();
        let issues = rules::issue_rows(&issues, now, 30);
        let records = Records::default();
        let cx = Context {
            viewer: &snapshot.viewer,
            now,
            records: &records,
            marks: Vec::new(),
        };
        let registry = Registry::new([]);
        let sorted = |text: &str| -> Vec<u64> {
            let sort = Sort::new(text);
            let mut items: Vec<Item> = rows.iter().map(Item::Pr).collect();
            items.extend(issues.iter().take(3).map(Item::Issue));
            items.sort_by(|&a, &b| sort.compare(a, b, &registry, &cx));
            items
                .into_iter()
                .map(|item| item.number().unwrap())
                .collect()
        };
        let by_number = sorted("number");
        assert!(by_number.is_sorted(), "{by_number:?}");
        assert_eq!(sorted("-number")[0], 114);
        let updated = sorted("-updated");
        assert_eq!(updated[0], 109, "15 h ago, the latest");
        let base = sorted("base");
        assert_eq!(
            &base[base.len() - 3..],
            [63, 72, 78],
            "issues have no target"
        );
        let base = sorted("-base");
        assert_eq!(&base[base.len() - 3..], [63, 72, 78], "either way");
        let status = sorted("status");
        let first = rows.iter().find(|row| row.pr.number == status[0]).unwrap();
        assert_eq!(
            registry.get("status").unwrap().value(Item::Pr(first), &cx),
            Some(Value::Select("not_reviewed".to_owned())),
            "the options' order"
        );
        assert_eq!(Sort::new("-updated").text(), "-updated");
    }

    #[test]
    fn the_examples_load_and_pass_the_check() {
        let examples = include_str!("../docs/examples/config.toml");
        let config: Config = toml::from_str(examples).unwrap_or_else(|e| panic!("{e}"));
        check(&config).unwrap_or_else(|e| panic!("{e:?}"));
        assert!(!config.view.0.is_empty(), "it has views");
    }
}
