//! Fields: what a column, a filter, a sort key or a tile count reads from an item. A field
//! has a key, a name, a type, and a way to get its value from an item. The [`Registry`]
//! holds the built-in fields, which cover every column of the two tables and what the
//! status rules read, plugin marks and live fields, and the fields of your own.
//! Nothing here draws.

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::Timestamp;

use crate::computed;
use crate::model::{Checks, Decision, MergedPr, ReviewState};
use crate::plugins::{Plugin, Shown};
use crate::records::{self, Records, Seen, Standing, Todo};
use crate::rules::{ChangesAsked, IssueRow, Row};
use crate::stored::{self, StoredField};
use crate::units::{Key, Parts};

const PLUGIN: &str = "plugin.";

/// A declared value (`plugin.NAME.KEY`), as distinct from the mark (`plugin.NAME`).
pub(crate) fn plugin_value(key: &str) -> bool {
    key.split_once('.')
        .is_some_and(|(prefix, name)| prefix.eq_ignore_ascii_case("plugin") && name.contains('.'))
}

const MANUAL: &str = "manual";

/// The field that gives a unit its stage, whose rule names the part whose plugin marks the
/// unit shows.
const STAGE: &str = "stage";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Pr,
    Issue,
    Unit,
}

/// The parts of a unit that `todo.`, `issue.`, `pr.` and `merged.` reach in a filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Todo,
    Issue,
    Pr,
    Merged,
}

impl Part {
    pub const ALL: [Self; 4] = [Self::Todo, Self::Issue, Self::Pr, Self::Merged];

    pub fn name(self) -> &'static str {
        match self {
            Self::Todo => "todo",
            Self::Issue => "issue",
            Self::Pr => "pr",
            Self::Merged => "merged",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Item<'a> {
    Pr(&'a Row),
    Issue(&'a IssueRow),
    Unit(&'a Parts<'a>),
    Merged(&'a MergedPr),
    Todo(u64, &'a Todo),
}

impl<'a> Item<'a> {
    pub fn kind(self) -> Kind {
        match self {
            Self::Pr(_) | Self::Merged(_) => Kind::Pr,
            Self::Issue(_) => Kind::Issue,
            Self::Unit(_) | Self::Todo(..) => Kind::Unit,
        }
    }

    pub fn key(self) -> Key {
        match self {
            Self::Pr(row) => Key::GitHub(row.pr.number),
            Self::Issue(row) => Key::GitHub(row.issue.number),
            Self::Unit(unit) => unit.unit.key(),
            Self::Merged(pr) => Key::GitHub(pr.number),
            Self::Todo(id, _) => Key::Todo(id),
        }
    }

    pub(crate) fn is_unread(self, records: &Records) -> bool {
        match self {
            Self::Unit(parts) => parts
                .unit
                .issues
                .iter()
                .chain(&parts.unit.prs)
                .any(|&number| records.is_unread(number)),
            _ => self
                .number()
                .is_some_and(|number| records.is_unread(number)),
        }
    }

    pub fn number(self) -> Option<u64> {
        self.key().number()
    }

    pub fn pr(self) -> Option<&'a Row> {
        match self {
            Self::Pr(row) => Some(row),
            _ => None,
        }
    }

    pub fn issue(self) -> Option<&'a IssueRow> {
        match self {
            Self::Issue(row) => Some(row),
            _ => None,
        }
    }

    pub fn parts(self, part: Part) -> Vec<Item<'a>> {
        let Self::Unit(unit) = self else {
            return Vec::new();
        };
        match part {
            Part::Todo => unit
                .todos
                .iter()
                .map(|&(id, todo)| Self::Todo(id, todo))
                .collect(),
            Part::Issue => unit.issues.iter().map(|row| Self::Issue(row)).collect(),
            Part::Pr => unit.prs.iter().map(|row| Self::Pr(row)).collect(),
            Part::Merged => unit.merged.iter().map(|pr| Self::Merged(pr)).collect(),
        }
    }

    /// The basis of an open pull request or issue as it is now, which a value kept on it was
    /// set against. `None` for a unit, a todo or a merged pull request.
    pub fn basis(self) -> Option<String> {
        match self {
            Self::Pr(row) => Some(records::basis(&row.pr)),
            Self::Issue(row) => Some(records::issue_basis(&row.issue)),
            Self::Unit(_) | Self::Merged(_) | Self::Todo(..) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Text(String),
    /// Logins. A review request can name a team too.
    People(Vec<String>),
    /// The id of one of the field's options.
    Select(String),
    Tags(Vec<String>),
    /// A number, or a place on a scale.
    Number(i64),
    Time(Timestamp),
    YesNo(bool),
    /// Pull requests or issues, by number.
    Refs(Vec<u64>),
}

impl Value {
    fn is_empty(&self) -> bool {
        match self {
            Self::Text(text) | Self::Select(text) => text.is_empty(),
            Self::People(list) | Self::Tags(list) => list.is_empty(),
            Self::Refs(numbers) => numbers.is_empty(),
            Self::Number(_) | Self::Time(_) | Self::YesNo(_) => false,
        }
    }

    pub fn json(&self) -> serde_json::Value {
        match self {
            Self::Text(text) | Self::Select(text) => text.as_str().into(),
            Self::People(list) | Self::Tags(list) => list.clone().into(),
            Self::Number(number) => (*number).into(),
            Self::Time(at) => at.to_string().into(),
            Self::YesNo(yes) => (*yes).into(),
            Self::Refs(numbers) => numbers.clone().into(),
        }
    }
}

/// What the values of a field are, which decides how a filter compares them and how a
/// column draws them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Type {
    Text,
    People,
    Select(Vec<Choice>),
    Tags,
    /// A whole number from `min` to `max`, held as a [`Value::Number`].
    Scale {
        min: i64,
        max: i64,
    },
    Number,
    Time,
    YesNo,
    Refs,
}

impl Type {
    /// What a config and a message call it.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::People => "people",
            Self::Select(_) => "select",
            Self::Tags => "tags",
            Self::Scale { .. } => "scale",
            Self::Number => "number",
            Self::Time => "time",
            Self::YesNo => "yes/no",
            Self::Refs => "refs",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    /// What a filter writes, such as `changes_requested`.
    pub id: String,
    /// What the table prints, such as `Changes Requested`.
    pub name: String,
}

/// What some fields read besides the item, and what a filter needs to compare values.
#[derive(Clone, Debug)]
pub struct Context<'a> {
    /// The login gh-tui is signed in as, whom `@me` means.
    pub viewer: &'a str,
    /// The time that ages, and times such as `<7d`, count back from.
    pub now: Timestamp,
    pub records: &'a Records,
    /// What each plugin shows for each pull request and issue, by plugin name.
    pub marks: Vec<(&'a str, &'a BTreeMap<u64, Shown>)>,
}

#[derive(Clone, Debug)]
pub struct Field {
    /// What filters, columns and sort keys call it, such as `reviewed_by`.
    pub key: String,
    pub aliases: &'static [&'static str],
    /// The heading of its column, such as `Reviewed by`.
    pub name: String,
    pub ty: Type,
    /// The kind of item it is on, or `None` when every kind has it.
    pub only: Option<Kind>,
    source: Source,
}

#[derive(Clone, Debug)]
enum Source {
    Builtin(fn(Item, &Context) -> Option<Value>),
    Plugin {
        plugin: String,
        key: String,
    },
    Mark {
        plugin: String,
        /// Says which part's mark a unit shows.
        stage: Option<Arc<computed::Field>>,
    },
    Stored,
    Computed(Arc<computed::Field>),
    Manual(Vec<Arc<computed::Field>>),
}

impl Field {
    /// Its value on `item`, or `None` when it has none: the field is not on that kind of
    /// item, the item has no value for it, or the value is empty text or an empty list.
    pub fn value(&self, item: Item, cx: &Context) -> Option<Value> {
        let value = match &self.source {
            Source::Builtin(get) => get(item, cx),
            Source::Plugin { plugin, key } => {
                if matches!(item, Item::Unit(_) | Item::Merged(_)) {
                    return None;
                }
                let (_, shown) = cx.marks.iter().find(|(name, _)| name == plugin)?;
                stored::value(&self.ty, shown.get(&item.number()?)?.fields.get(key)?)
            }
            Source::Mark { .. } => Some(Value::Text(self.shown(item, cx)?.1.mark?.to_string())),
            Source::Stored => self.stored(item, cx),
            Source::Computed(field) => field.read(item, cx),
            Source::Manual(fields) => manual(fields, item, cx),
        }?;
        (!value.is_empty()).then_some(value)
    }

    pub fn plugin(&self) -> Option<&str> {
        match &self.source {
            Source::Mark { plugin, .. } => Some(plugin),
            _ => None,
        }
    }

    pub(crate) fn is_plugin_value(&self) -> bool {
        matches!(self.source, Source::Plugin { .. })
    }

    /// Before loading manifests, views register a placeholder mark for each plugin key.
    /// A real mark never has a dot in its plugin name.
    pub(crate) fn pending_plugin(&self) -> bool {
        self.plugin().is_some_and(|name| name.contains('.'))
    }

    /// For a plugin's mark: what the plugin shows for `item`, with the number of the item
    /// it shows it for. A unit shows the mark of the pull request that gives it its stage,
    /// else of its issue, else of another of its pull requests.
    pub fn shown<'c>(&self, item: Item, cx: &Context<'c>) -> Option<(u64, &'c Shown)> {
        let Source::Mark { plugin, stage } = &self.source else {
            return None;
        };
        let (_, shown) = cx.marks.iter().find(|(name, _)| name == plugin)?;
        let Item::Unit(unit) = item else {
            let number = match item {
                Item::Pr(row) => row.pr.number,
                Item::Issue(row) => row.issue.number,
                Item::Merged(_) | Item::Unit(_) | Item::Todo(..) => return None,
            };
            return Some((number, shown.get(&number)?));
        };
        let staged = stage
            .as_ref()
            .and_then(|stage| stage.rule(item, cx))
            .map(|(_, rule)| rule.picks(item, cx, Part::Pr))
            .unwrap_or_default();
        let issues = unit.issues.iter().map(|row| row.issue.number);
        let prs = unit.prs.iter().map(|row| row.pr.number);
        staged
            .into_iter()
            .chain(issues)
            .chain(prs)
            .find_map(|number| {
                let shown = shown.get(&number)?;
                shown.mark.map(|_| (number, shown))
            })
    }

    pub fn computed(&self) -> Option<&computed::Field> {
        match &self.source {
            Source::Computed(field) => Some(field),
            _ => None,
        }
    }

    pub fn is_whole(&self) -> bool {
        self.key == "base" || self.plugin().is_some()
    }

    fn stored(&self, item: Item, cx: &Context) -> Option<Value> {
        if self.only.is_some_and(|only| only != item.kind()) {
            return None;
        }
        let kept = cx.records.field(own(item)?, &self.key)?;
        if stored::ended(kept, item, cx.now, None) {
            return None;
        }
        stored::value(&self.ty, &kept.v)
    }

    fn is_named(&self, key: &str) -> bool {
        self.key.eq_ignore_ascii_case(key)
            || self
                .aliases
                .iter()
                .any(|alias| alias.eq_ignore_ascii_case(key))
    }

    fn also_named(mut self, aliases: &'static [&'static str]) -> Self {
        self.aliases = aliases;
        self
    }
}

#[derive(Clone, Debug)]
pub struct Registry {
    fields: Vec<Field>,
}

impl Registry {
    /// The built-in fields, with those that the shipped rules work out, such as `status`,
    /// and a field for the marks of each of `plugins`, given by its name and its heading. A
    /// plugin's field is `plugin.` and its name. [`Registry::with_computed`] puts a
    /// repository's rules in place of the shipped ones.
    pub fn new<'p>(plugins: impl IntoIterator<Item = (&'p str, char)>) -> Self {
        let shipped = computed::Computed::default();
        let mut registry = Self::builtin([]).with_computed(shipped.fields());
        let stage = shipped.fields().iter().find(|field| field.key == STAGE);
        registry.fields.extend(marks(plugins, stage));
        registry
    }

    /// The fields of [`Registry::new`] without those that rules work out, which rules are
    /// compiled against.
    pub fn builtin<'p>(plugins: impl IntoIterator<Item = (&'p str, char)>) -> Self {
        let mut fields = builtin();
        fields.extend(signals());
        fields.extend(on_units());
        fields.push(by_hand());
        fields.extend(marks(plugins, None));
        Self { fields }
    }

    pub(crate) fn with_plugins<'p>(mut self, plugins: impl Iterator<Item = &'p Plugin>) -> Self {
        for plugin in plugins {
            self.fields
                .extend(plugin.fields.iter().map(|(key, def)| Field {
                    key: format!("{PLUGIN}{}.{key}", plugin.name),
                    aliases: &[],
                    name: def.name.clone(),
                    ty: def.ty.clone(),
                    only: None,
                    source: Source::Plugin {
                        plugin: plugin.name.clone(),
                        key: key.clone(),
                    },
                }));
        }
        self
    }

    pub fn with_stored(mut self, stored: &[StoredField]) -> Self {
        self.fields.extend(stored.iter().map(|field| Field {
            key: field.key.clone(),
            aliases: &[],
            name: field.name.clone(),
            ty: field.ty.clone(),
            only: field.only,
            source: Source::Stored,
        }));
        self
    }

    /// Adds `computed`, each in place of a field that rules work out with the same key. A
    /// built-in field or a field you set keeps its key.
    pub fn with_computed<'c>(
        mut self,
        computed: impl IntoIterator<Item = &'c Arc<computed::Field>>,
    ) -> Self {
        for field in computed {
            if field.key == STAGE {
                for other in &mut self.fields {
                    if let Source::Mark { stage, .. } = &mut other.source {
                        *stage = Some(Arc::clone(field));
                    }
                }
            }
            if let Some(Source::Manual(fields)) = self
                .fields
                .iter_mut()
                .find(|other| other.key == MANUAL)
                .map(|other| &mut other.source)
            {
                fields.retain(|other| !other.key.eq_ignore_ascii_case(&field.key));
                if field.manual.is_some() {
                    fields.push(Arc::clone(field));
                }
            }
            let new = Field {
                key: field.key.clone(),
                aliases: &[],
                name: field.name.clone(),
                ty: field.ty(),
                only: field.only,
                source: Source::Computed(Arc::clone(field)),
            };
            match self
                .fields
                .iter_mut()
                .find(|other| other.is_named(&field.key))
            {
                Some(other) if other.computed().is_some() => *other = new,
                Some(_) => continue,
                None => self.fields.push(new),
            }
            if field.key == "status"
                && let Some(was) = self.fields.iter_mut().find(|other| other.key == "was")
            {
                was.ty = Type::Select(field.choices.clone());
            }
        }
        self
    }

    /// The field that `key`, or one of its aliases, names, ignoring case.
    pub fn get(&self, key: &str) -> Option<&Field> {
        self.fields.iter().find(|field| field.is_named(key))
    }

    /// Every field: the built-in ones, then the plugins' in their order, then those of your
    /// own.
    pub fn fields(&self) -> &[Field] {
        &self.fields
    }

    /// The values of the fields `keys` on `item`, as the inbox keeps them, with `null` for
    /// no value. A key that names no field is left out.
    pub fn seen(&self, keys: &[String], item: Item, cx: &Context) -> Seen {
        keys.iter()
            .filter_map(|key| {
                let field = self.get(key)?;
                let value = field.value(item, cx);
                Some((
                    field.key.clone(),
                    value.map_or(serde_json::Value::Null, |v| v.json()),
                ))
            })
            .collect()
    }
}

fn marks<'p>(
    plugins: impl IntoIterator<Item = (&'p str, char)>,
    stage: Option<&Arc<computed::Field>>,
) -> impl Iterator<Item = Field> {
    plugins.into_iter().map(move |(name, heading)| Field {
        key: format!("{PLUGIN}{name}"),
        aliases: &[],
        name: heading.to_string(),
        ty: Type::Text,
        only: Some(Kind::Pr),
        source: Source::Mark {
            plugin: name.to_owned(),
            stage: stage.cloned(),
        },
    })
}

fn field(
    key: &str,
    name: &str,
    ty: Type,
    only: Option<Kind>,
    get: fn(Item, &Context) -> Option<Value>,
) -> Field {
    Field {
        key: key.to_owned(),
        aliases: &[],
        name: name.to_owned(),
        ty,
        only,
        source: Source::Builtin(get),
    }
}

/// One field for each column of the two tables, and one for each other fact those columns
/// draw: `note` is the text the Notes column starts with, `depends_on` colors the target,
/// and `quiet` marks the age of an issue. The aliases are the singulars a GitHub search
/// writes, as in `label:bug`, and `fix`, the name of the Fix column. `kind`, `draft`,
/// `involves`, `was` and `changed` are for the filters and columns of the default views.
fn builtin() -> Vec<Field> {
    vec![
        field("number", "#", Type::Number, None, |item, _| {
            i64::try_from(item.number()?).ok().map(Value::Number)
        }),
        field("kind", "Kind", Type::Select(kinds()), None, |item, _| {
            Some(Value::Select(kind_id(item.kind()).to_owned()))
        }),
        field("title", "Title", Type::Text, None, |item, _| {
            Some(Value::Text(match item {
                Item::Pr(row) => row.pr.title.clone(),
                Item::Issue(row) => row.issue.title.clone(),
                Item::Unit(unit) => unit.title().to_owned(),
                Item::Merged(pr) => pr.title.clone(),
                Item::Todo(_, todo) => todo.title.clone(),
            }))
        }),
        field("notes", "Notes", Type::Select(notes()), None, |item, cx| {
            let word = if standing(item, cx)?.is_stale() {
                "stale"
            } else {
                "noted"
            };
            Some(Value::Select(word.to_owned()))
        }),
        field("note", "Note", Type::Text, None, |item, cx| {
            let note = match item {
                Item::Todo(_, todo) => &todo.note,
                _ => &standing(item, cx)?.record().note,
            };
            Some(Value::Text(note.clone()))
        }),
        field("author", "Author", Type::People, None, |item, cx| {
            let author = match item {
                Item::Pr(row) => &row.pr.author,
                Item::Issue(row) => &row.issue.author,
                Item::Merged(pr) => &pr.author,
                Item::Todo(_, todo) => todo.author(cx.viewer),
                Item::Unit(_) => return None,
            };
            Some(Value::People(vec![author.to_owned()]))
        }),
        field("base", "Target", Type::Text, Some(Kind::Pr), |item, _| {
            let base = match item {
                Item::Merged(pr) => &pr.base,
                _ => &item.pr()?.pr.base,
            };
            Some(Value::Text(base.clone()))
        }),
        field("draft", "Draft", Type::YesNo, Some(Kind::Pr), |item, _| {
            Some(Value::YesNo(item.pr()?.pr.is_draft))
        }),
        field(
            "depends_on",
            "Depends on",
            Type::Refs,
            Some(Kind::Pr),
            |item, _| Some(Value::Refs(vec![item.pr()?.depends_on?])),
        ),
        field(
            "reviewed_by",
            "Reviewed by",
            Type::People,
            Some(Kind::Pr),
            |item, _| {
                let standing = &item.pr()?.standing;
                Some(Value::People(
                    standing.iter().map(|(login, _)| login.clone()).collect(),
                ))
            },
        ),
        field(
            "requested",
            "Requested",
            Type::People,
            Some(Kind::Pr),
            |item, _| Some(Value::People(item.pr()?.pr.requested.clone())),
        ),
        field("assignees", "Assignees", Type::People, None, |item, _| {
            Some(Value::People(match item {
                Item::Pr(row) => row.pr.assignees.clone(),
                Item::Issue(row) => row.issue.assignees.clone(),
                Item::Unit(_) | Item::Merged(_) | Item::Todo(..) => return None,
            }))
        })
        .also_named(&["assignee"]),
        field("involves", "Involves", Type::People, None, |item, cx| {
            Some(Value::People(involved(item, cx.viewer)))
        }),
        field("labels", "Labels", Type::Tags, None, |item, _| {
            Some(Value::Tags(match item {
                Item::Pr(row) => row.pr.labels.clone(),
                Item::Issue(row) => row.issue.labels.clone(),
                Item::Unit(_) | Item::Merged(_) | Item::Todo(..) => return None,
            }))
        })
        .also_named(&["label"]),
        field("fixes", "Fix", Type::Refs, Some(Kind::Issue), |item, _| {
            Some(Value::Refs(item.issue()?.issue.fixes.clone()))
        })
        .also_named(&["fix"]),
        field(
            "comments",
            "Comments",
            Type::Number,
            Some(Kind::Issue),
            |item, _| Some(Value::Number(item.issue()?.issue.comment_count.into())),
        ),
        field("updated", "Updated", Type::Time, None, |item, _| {
            Some(Value::Time(match item {
                Item::Pr(row) => row.pr.updated_at,
                Item::Issue(row) => row.issue.updated_at,
                Item::Unit(unit) => unit.updated()?,
                Item::Merged(pr) => pr.merged_at,
                Item::Todo(_, todo) => todo.done.unwrap_or(todo.at),
            }))
        }),
        field("was", "Was", Type::Select(Vec::new()), None, |item, cx| {
            Some(Value::Select(cx.records.was(own(item)?)?.to_owned()))
        }),
        field("changed", "Changed", Type::Time, None, |item, cx| {
            Some(Value::Time(cx.records.inbox.get(&own(item)?)?.changed?))
        }),
        field(
            "quiet",
            "Quiet",
            Type::YesNo,
            Some(Kind::Issue),
            |item, _| Some(Value::YesNo(item.issue()?.quiet)),
        ),
    ]
}

fn signals() -> Vec<Field> {
    vec![
        field(
            "responded",
            "Responded",
            Type::YesNo,
            Some(Kind::Pr),
            |item, _| {
                let asked = item.pr()?.changes_asked.as_ref();
                Some(Value::YesNo(asked.is_some_and(ChangesAsked::responded)))
            },
        ),
        field(
            "comment_review",
            "Commented",
            Type::People,
            Some(Kind::Pr),
            |item, _| {
                let standing = &item.pr()?.standing;
                Some(Value::People(
                    standing
                        .iter()
                        .filter(|(_, state)| *state == ReviewState::Commented)
                        .map(|(login, _)| login.clone())
                        .collect(),
                ))
            },
        ),
        field(
            "changes_by",
            "Changes by",
            Type::People,
            Some(Kind::Pr),
            |item, _| {
                let asked = item.pr()?.changes_asked.as_ref()?;
                Some(Value::People(vec![asked.by.clone()]))
            },
        ),
        field(
            "decision",
            "Decision",
            Type::Select(decisions()),
            Some(Kind::Pr),
            |item, _| {
                let id = decision_id(item.pr()?.pr.decision?);
                Some(Value::Select(id.to_owned()))
            },
        ),
        field(
            "checks",
            "Checks",
            Type::Select(checks()),
            Some(Kind::Pr),
            |item, _| {
                let checks = item.pr()?.pr.checks?;
                Some(Value::Select(checks.words().to_owned()))
            },
        ),
        field(
            "last_word",
            "Last word",
            Type::Select(sides()),
            Some(Kind::Issue),
            |item, _| {
                let team = item.issue()?.last_word_on_team()?;
                Some(Value::Select(side_id(team).to_owned()))
            },
        ),
        field(
            "team_commented",
            "Team commented",
            Type::YesNo,
            Some(Kind::Issue),
            |item, _| {
                let team = item.issue()?.last_from_team().is_some();
                Some(Value::YesNo(team))
            },
        ),
        field(
            "latest_words",
            "Latest words",
            Type::Number,
            Some(Kind::Issue),
            |item, _| {
                let words = item.issue()?.latest_words()?;
                i64::try_from(words).ok().map(Value::Number)
            },
        ),
    ]
}

fn on_units() -> Vec<Field> {
    vec![
        field("role", "Role", Type::Tags, Some(Kind::Unit), |item, cx| {
            let Item::Unit(unit) = item else {
                return None;
            };
            Some(Value::Tags(roles(unit, cx.viewer)))
        }),
        field(
            "refs",
            "Issue ← PR",
            Type::Refs,
            Some(Kind::Unit),
            |item, _| {
                let Item::Unit(unit) = item else {
                    return None;
                };
                Some(Value::Refs(unit.unit.numbers().collect()))
            },
        ),
    ]
}

fn roles(unit: &Parts, viewer: &str) -> Vec<String> {
    let me = |login: &String| login.eq_ignore_ascii_case(viewer);
    let implementer = unit
        .issues
        .iter()
        .any(|row| row.issue.assignees.iter().any(me))
        || unit.prs.iter().any(|row| me(&row.pr.author))
        || unit.merged.iter().any(|pr| me(&pr.author))
        || unit
            .todo()
            .is_some_and(|todo| todo.author(viewer).eq_ignore_ascii_case(viewer));
    let reviewer = unit.prs.iter().any(|row| {
        row.pr.requested.iter().any(me) || row.standing.iter().any(|(login, _)| me(login))
    });
    let reporter = unit.issues.iter().any(|row| me(&row.issue.author));
    [
        (implementer, "implementer"),
        (reviewer, "reviewer"),
        (reporter, "reporter"),
    ]
    .into_iter()
    .filter(|(is, _)| *is)
    .map(|(_, role)| role.to_owned())
    .collect()
}

/// `manual`: whether a value set by hand is in force on one of an item's fields worked out by
/// rules, or has ended. [`Registry::with_computed`] gives it the fields that take one.
fn by_hand() -> Field {
    Field {
        key: MANUAL.to_owned(),
        aliases: &[],
        name: "By hand".to_owned(),
        ty: Type::Select(
            [("yes", "yes"), ("stale", "stale")]
                .into_iter()
                .map(choice)
                .collect(),
        ),
        only: None,
        source: Source::Manual(Vec::new()),
    }
}

fn manual(fields: &[Arc<computed::Field>], item: Item, cx: &Context) -> Option<Value> {
    let mut stale = false;
    for hand in fields.iter().filter_map(|field| field.hand(item, cx)) {
        match hand.state {
            computed::HandState::Live => return Some(Value::Select("yes".to_owned())),
            computed::HandState::Ended => stale = true,
            computed::HandState::Retired => {}
        }
    }
    stale.then(|| Value::Select("stale".to_owned()))
}

fn standing<'c>(item: Item, cx: &Context<'c>) -> Option<Standing<'c>> {
    match item {
        Item::Pr(row) => cx.records.standing(&row.pr),
        Item::Issue(row) => cx.records.issue_standing(&row.issue),
        Item::Unit(_) | Item::Merged(_) | Item::Todo(..) => None,
    }
}

/// The number an item's own records are kept under.
fn own(item: Item) -> Option<u64> {
    item.number().filter(|_| item.kind() != Kind::Unit)
}

fn involved(item: Item, viewer: &str) -> Vec<String> {
    let logins: Vec<&String> = match item {
        Item::Pr(row) => std::iter::once(&row.pr.author)
            .chain(&row.pr.requested)
            .chain(&row.pr.assignees)
            .chain(row.standing.iter().map(|(login, _)| login))
            .collect(),
        Item::Issue(row) => std::iter::once(&row.issue.author)
            .chain(&row.issue.assignees)
            .chain(row.issue.comments.iter().map(|comment| &comment.author))
            .collect(),
        Item::Merged(pr) => vec![&pr.author],
        Item::Todo(_, todo) => return vec![todo.author(viewer).into()],
        Item::Unit(_) => Vec::new(),
    };
    let mut people: Vec<String> = Vec::new();
    for login in logins {
        if !people.contains(login) {
            people.push(login.clone());
        }
    }
    people
}

fn kinds() -> Vec<Choice> {
    [
        (kind_id(Kind::Pr), "PR"),
        (kind_id(Kind::Issue), "Issue"),
        (kind_id(Kind::Unit), "Unit"),
    ]
    .into_iter()
    .map(choice)
    .collect()
}

fn kind_id(kind: Kind) -> &'static str {
    match kind {
        Kind::Pr => "pr",
        Kind::Issue => "issue",
        Kind::Unit => "unit",
    }
}

fn notes() -> Vec<Choice> {
    [("noted", "noted"), ("stale", "stale")]
        .into_iter()
        .map(choice)
        .collect()
}

fn decisions() -> Vec<Choice> {
    [
        Decision::Approved,
        Decision::ChangesRequested,
        Decision::ReviewRequired,
    ]
    .map(|decision| (decision_id(decision), decision_name(decision)))
    .into_iter()
    .map(choice)
    .collect()
}

fn decision_id(decision: Decision) -> &'static str {
    match decision {
        Decision::Approved => "approved",
        Decision::ChangesRequested => "changes_requested",
        Decision::ReviewRequired => "review_required",
    }
}

fn decision_name(decision: Decision) -> &'static str {
    match decision {
        Decision::Approved => "Approved",
        Decision::ChangesRequested => "Changes Requested",
        Decision::ReviewRequired => "Review Required",
    }
}

fn checks() -> Vec<Choice> {
    [
        (Checks::Success, "Passing"),
        (Checks::Failure, "Failing"),
        (Checks::Pending, "Running"),
    ]
    .map(|(checks, name)| (checks.words(), name))
    .into_iter()
    .map(choice)
    .collect()
}

fn sides() -> Vec<Choice> {
    [(side_id(true), "Team"), (side_id(false), "Outside")]
        .into_iter()
        .map(choice)
        .collect()
}

fn side_id(team: bool) -> &'static str {
    if team { "team" } else { "outside" }
}

fn choice((id, name): (&str, &str)) -> Choice {
    Choice {
        id: id.to_owned(),
        name: name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Issue, Pr, Threads};
    use crate::records::{Record, basis, issue_basis};

    fn at(day: i8) -> Timestamp {
        format!("2026-12-{day:02}T12:00:00Z").parse().unwrap()
    }

    fn pr_row() -> Row {
        Row {
            pr: Pr {
                number: 7,
                title: "Fix the login".into(),
                url: String::new(),
                author: "ann".into(),
                base: "feature".into(),
                head: "fix-login".into(),
                base_oid: String::new(),
                head_oid: "0123456789abcdef".into(),
                is_draft: false,
                is_fork: false,
                updated_at: at(3),
                decision: Some(Decision::ChangesRequested),
                labels: vec!["ui".into()],
                assignees: vec!["cat".into()],
                requested: vec!["bob".into()],
                reviews: Vec::new(),
                pushed_at: None,
                checks: None,
                comments: Vec::new(),
                threads: Threads::default(),
                closes: Vec::new(),
            },
            standing: vec![
                ("dan".into(), ReviewState::ChangesRequested),
                ("eve".into(), ReviewState::Approved),
            ],
            changes_asked: None,
            depends_on: Some(5),
        }
    }

    fn issue_row() -> IssueRow {
        IssueRow {
            issue: Issue {
                number: 9,
                title: "Login fails".into(),
                url: String::new(),
                author: "ann".into(),
                author_on_team: false,
                created_at: at(1),
                updated_at: at(2),
                milestone: None,
                labels: vec!["bug".into(), "ui".into()],
                assignees: Vec::new(),
                thumbs_up: 0,
                comment_count: 4,
                comments: Vec::new(),
                latest: None,
                fixes: vec![7, 8],
            },
            quiet: true,
        }
    }

    fn record(note: &str, basis: String) -> Record {
        Record {
            note: note.into(),
            by: "me".into(),
            at: at(4),
            basis,
        }
    }

    fn context<'a>(records: &'a Records, marks: &'a BTreeMap<u64, Shown>) -> Context<'a> {
        Context {
            viewer: "me",
            now: at(10),
            records,
            marks: vec![("ci", marks)],
        }
    }

    fn people(logins: &[&str]) -> Option<Value> {
        Some(Value::People(
            logins.iter().map(|&s| s.to_owned()).collect(),
        ))
    }

    fn text(text: &str) -> Option<Value> {
        Some(Value::Text(text.to_owned()))
    }

    fn select(id: &str) -> Option<Value> {
        Some(Value::Select(id.to_owned()))
    }

    #[test]
    fn every_column_of_both_tables_has_a_field_on_its_kind() {
        let registry = Registry::new([]);
        let prs = [
            "number",
            "title",
            "status",
            "notes",
            "author",
            "base",
            "reviewed_by",
            "requested",
            "assignees",
            "updated",
        ];
        let issues = [
            "number",
            "title",
            "status",
            "fixes",
            "labels",
            "notes",
            "author",
            "assignees",
            "comments",
            "updated",
        ];
        for (kind, keys) in [(Kind::Pr, prs), (Kind::Issue, issues)] {
            for key in keys {
                let field = registry.get(key).unwrap_or_else(|| panic!("no {key}"));
                assert!(field.only.is_none_or(|only| only == kind), "{key}");
            }
        }
    }

    #[test]
    fn a_pull_request_gives_what_its_row_shows() {
        let row = pr_row();
        let mut records = Records::default();
        records
            .records
            .insert(7, record("Reads well", basis(&row.pr)));
        let marks = BTreeMap::from([(
            7,
            Shown {
                mark: Some('✓'),
                ..Shown::default()
            },
        )]);
        let registry = Registry::new([("ci", 'c')]);
        let cx = context(&records, &marks);
        let value = |key: &str| registry.get(key).unwrap().value(Item::Pr(&row), &cx);
        assert_eq!(value("number"), Some(Value::Number(7)));
        assert_eq!(value("title"), text("Fix the login"));
        assert_eq!(value("status"), select("changes_requested"));
        assert_eq!(value("notes"), select("noted"));
        assert_eq!(value("note"), text("Reads well"));
        assert_eq!(value("author"), people(&["ann"]));
        assert_eq!(value("base"), text("feature"));
        assert_eq!(value("depends_on"), Some(Value::Refs(vec![5])));
        assert_eq!(value("reviewed_by"), people(&["dan", "eve"]));
        assert_eq!(value("requested"), people(&["bob"]));
        assert_eq!(value("assignees"), people(&["cat"]));
        assert_eq!(value("labels"), Some(Value::Tags(vec!["ui".into()])));
        assert_eq!(value("updated"), Some(Value::Time(at(3))));
        assert_eq!(value("plugin.ci"), text("✓"));
        for key in ["fixes", "comments", "quiet"] {
            assert_eq!(value(key), None, "{key} is on issues");
        }
    }

    #[test]
    fn an_issue_gives_what_its_row_shows() {
        let row = issue_row();
        let mut records = Records::default();
        let older = format!("{}0", issue_basis(&row.issue));
        records.records.insert(9, record("Asked for steps", older));
        let marks = BTreeMap::new();
        let registry = Registry::new([("ci", 'c')]);
        let cx = context(&records, &marks);
        let value = |key: &str| registry.get(key).unwrap().value(Item::Issue(&row), &cx);
        assert_eq!(value("number"), Some(Value::Number(9)));
        assert_eq!(value("title"), text("Login fails"));
        assert_eq!(value("status"), select("fix_open"));
        assert_eq!(value("notes"), select("stale"));
        assert_eq!(value("note"), text("Asked for steps"));
        assert_eq!(value("author"), people(&["ann"]));
        let tags = Value::Tags(vec!["bug".into(), "ui".into()]);
        assert_eq!(value("labels"), Some(tags));
        assert_eq!(value("fixes"), Some(Value::Refs(vec![7, 8])));
        assert_eq!(value("comments"), Some(Value::Number(4)));
        assert_eq!(value("updated"), Some(Value::Time(at(2))));
        assert_eq!(value("quiet"), Some(Value::YesNo(true)));
        for key in [
            "base",
            "depends_on",
            "reviewed_by",
            "requested",
            "plugin.ci",
        ] {
            assert_eq!(value(key), None, "{key} is on pull requests");
        }
    }

    #[test]
    fn empty_text_and_empty_lists_are_no_value() {
        let mut row = pr_row();
        row.pr.assignees.clear();
        row.depends_on = None;
        let mut records = Records::default();
        records.records.insert(7, record("", basis(&row.pr)));
        let marks = BTreeMap::new();
        let registry = Registry::new([("ci", 'c')]);
        let cx = context(&records, &marks);
        let value = |key: &str| registry.get(key).unwrap().value(Item::Pr(&row), &cx);
        assert_eq!(value("assignees"), None);
        assert_eq!(value("depends_on"), None);
        assert_eq!(value("note"), None, "a note with no text");
        assert_eq!(value("notes"), select("noted"));
        assert_eq!(value("plugin.ci"), None, "the plugin showed nothing");
    }

    #[test]
    fn a_field_is_found_by_an_alias_and_in_any_case() {
        let registry = Registry::new([("ci", 'c')]);
        let key = |name: &str| registry.get(name).map(|field| field.key.as_str());
        assert_eq!(key("label"), Some("labels"));
        assert_eq!(key("Assignee"), Some("assignees"));
        assert_eq!(key("fix"), Some("fixes"));
        assert_eq!(key("REVIEWED_BY"), Some("reviewed_by"));
        assert_eq!(key("plugin.ci"), Some("plugin.ci"));
        assert_eq!(key("ci"), None, "a plugin's field has the prefix");
        assert_eq!(key("reviewed-by"), None);
        let ci = registry.get("plugin.ci").unwrap();
        assert_eq!((ci.plugin(), ci.name.as_str()), (Some("ci"), "c"));
        assert_eq!(registry.get("status").unwrap().plugin(), None);
    }

    #[test]
    fn no_two_fields_share_a_name() {
        let registry = Registry::new([("ci", 'c'), ("lint", 'l')]);
        let mut names: Vec<String> = registry
            .fields()
            .iter()
            .flat_map(|field| {
                std::iter::once(field.key.clone())
                    .chain(field.aliases.iter().map(|&alias| String::from(alias)))
            })
            .map(|name| name.to_ascii_lowercase())
            .collect();
        let count = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), count);
    }

    #[test]
    fn a_pull_request_gives_what_its_status_rests_on() {
        let mut row = pr_row();
        row.pr.decision = Some(Decision::ChangesRequested);
        row.pr.checks = Some(Checks::Failure);
        row.standing.push(("fay".into(), ReviewState::Commented));
        row.changes_asked = Some(ChangesAsked {
            by: "dan".into(),
            at: at(2),
            pushed: true,
            replied: false,
        });
        let records = Records::default();
        let marks = BTreeMap::new();
        let registry = Registry::new([]);
        let cx = context(&records, &marks);
        let value = |row: &Row, key: &str| registry.get(key).unwrap().value(Item::Pr(row), &cx);
        assert_eq!(value(&row, "decision"), select("changes_requested"));
        assert_eq!(value(&row, "checks"), select("failing"));
        assert_eq!(value(&row, "changes_by"), people(&["dan"]));
        assert_eq!(value(&row, "comment_review"), people(&["fay"]));
        assert_eq!(value(&row, "responded"), Some(Value::YesNo(false)));
        row.changes_asked.as_mut().unwrap().replied = true;
        assert_eq!(value(&row, "responded"), Some(Value::YesNo(true)));

        row.pr.decision = None;
        row.pr.checks = None;
        row.changes_asked = None;
        row.standing.clear();
        assert_eq!(value(&row, "decision"), None);
        assert_eq!(value(&row, "checks"), None);
        assert_eq!(value(&row, "changes_by"), None);
        assert_eq!(value(&row, "comment_review"), None);
        assert_eq!(
            value(&row, "responded"),
            Some(Value::YesNo(false)),
            "no request for changes to respond to"
        );
        for key in ["last_word", "team_commented", "latest_words"] {
            assert_eq!(value(&row, key), None, "{key} is on issues");
        }
    }

    #[test]
    fn an_issue_gives_who_spoke_last_and_how_much() {
        use crate::model::IssueComment;
        let said = |author: &str, on_team: bool, is_bot: bool| IssueComment {
            author: author.into(),
            on_team,
            is_bot,
            at: at(3),
        };
        let mut row = issue_row();
        let records = Records::default();
        let marks = BTreeMap::new();
        let registry = Registry::new([]);
        let cx = context(&records, &marks);
        let value =
            |row: &IssueRow, key: &str| registry.get(key).unwrap().value(Item::Issue(row), &cx);
        assert_eq!(value(&row, "last_word"), None, "nobody has commented");
        assert_eq!(value(&row, "team_commented"), Some(Value::YesNo(false)));
        assert_eq!(value(&row, "latest_words"), None);

        row.issue.comments = vec![said("ann", true, false), said("kai", false, false)];
        row.issue.latest = Some("Thanks, works now!".into());
        assert_eq!(value(&row, "last_word"), select("outside"));
        assert_eq!(value(&row, "team_commented"), Some(Value::YesNo(true)));
        assert_eq!(value(&row, "latest_words"), Some(Value::Number(3)));

        row.issue.comments.push(said("ci", false, true));
        row.issue.latest = Some("Coverage went down by 0.2%".into());
        assert_eq!(
            value(&row, "last_word"),
            select("outside"),
            "bots do not count"
        );
        assert_eq!(value(&row, "latest_words"), None, "a bot wrote the latest");

        row.issue.comments.push(said("ann", true, false));
        row.issue.latest = None;
        assert_eq!(value(&row, "last_word"), select("team"));
        assert_eq!(value(&row, "latest_words"), None, "a comment with no text");
        for key in [
            "responded",
            "decision",
            "checks",
            "changes_by",
            "comment_review",
        ] {
            assert_eq!(value(&row, key), None, "{key} is on pull requests");
        }
    }

    #[test]
    fn a_field_of_your_own_reads_its_value_from_the_records_file() {
        use crate::config::Config;
        use crate::records::FieldValue;
        let config: Config = toml::from_str(
            r#"
            [field.addressed]
            on = "pr"
            options = ["yes", "partly", "no"]
            [field.effort]
            type = "scale"
            min = 1
            max = 5
            "#,
        )
        .unwrap();
        let stored = stored::fields(&config, "acme/rocket").unwrap();
        let registry = Registry::new([("ci", 'c')]).with_stored(&stored);
        let kept = |v: serde_json::Value| FieldValue {
            v,
            by: "me".into(),
            at: at(4),
            basis: String::new(),
            until: "never".into(),
            why: None,
            rules_said: None,
            seen: BTreeMap::new(),
        };
        let mut records = Records::default();
        records.set_field(7, "addressed", Some(kept("partly".into())));
        records.set_field(7, "effort", Some(kept(4.into())));
        records.set_field(9, "addressed", Some(kept("yes".into())));
        records.set_field(9, "effort", Some(kept(9.into())));
        let marks = BTreeMap::new();
        let cx = context(&records, &marks);
        let (pr, issue) = (pr_row(), issue_row());
        let value = |item: Item, key: &str| registry.get(key).unwrap().value(item, &cx);
        assert_eq!(value(Item::Pr(&pr), "addressed"), select("partly"));
        assert_eq!(value(Item::Pr(&pr), "Effort"), Some(Value::Number(4)));
        assert_eq!(
            value(Item::Issue(&issue), "addressed"),
            None,
            "a value on an item of the wrong kind"
        );
        assert_eq!(value(Item::Issue(&issue), "effort"), None, "off the scale");
        let addressed = registry.get("addressed").unwrap();
        assert_eq!(
            (addressed.name.as_str(), addressed.only),
            ("Addressed", Some(Kind::Pr))
        );
        let keys: Vec<&str> = registry.fields().iter().map(|f| f.key.as_str()).collect();
        assert!(
            keys.ends_with(&["plugin.ci", "addressed", "effort", "started"]),
            "after the plugins' fields, with the one gh-tui ships: {keys:?}"
        );
    }

    #[test]
    fn a_value_of_your_own_ends_when_its_until_passes() {
        use crate::config::Config;
        use crate::model::{Comment, IssueComment};
        use crate::records::FieldValue;
        let config: Config = toml::from_str("[field.area]\noptions = [\"ui\", \"core\"]").unwrap();
        let stored = stored::fields(&config, "acme/rocket").unwrap();
        let registry = Registry::new([]).with_stored(&stored);
        let area = registry.get("area").unwrap();
        let (row, issue) = (pr_row(), issue_row());
        let mut commented = row.clone();
        commented.pr.comments.push(Comment {
            author: "bob".into(),
            is_bot: false,
            at: at(5),
        });
        let mut pushed = row.clone();
        pushed.pr.head_oid = "fedcba9876543210".into();
        let mut answered = issue.clone();
        answered.issue.comments.push(IssueComment {
            author: "bob".into(),
            on_team: true,
            is_bot: false,
            at: at(5),
        });
        let cases = [
            ("change", Item::Pr(&row), at(10), true),
            ("change", Item::Pr(&commented), at(10), false),
            ("push", Item::Pr(&commented), at(10), true),
            ("push", Item::Pr(&pushed), at(10), false),
            ("change", Item::Issue(&issue), at(10), true),
            ("change", Item::Issue(&answered), at(10), false),
            ("2026-12-12", Item::Pr(&pushed), at(10), true),
            ("2026-12-12", Item::Pr(&row), at(14), false),
            ("never", Item::Pr(&pushed), at(14), true),
        ];
        for (until, item, now, reads) in cases {
            let basis = match item {
                Item::Issue(_) => issue_basis(&issue.issue),
                _ => basis(&row.pr),
            };
            let value = FieldValue {
                v: "ui".into(),
                by: "me".into(),
                at: at(4),
                basis,
                until: until.into(),
                why: None,
                rules_said: None,
                seen: BTreeMap::new(),
            };
            let mut records = Records::default();
            records.set_field(item.number().unwrap(), "area", Some(value));
            let marks = BTreeMap::new();
            let cx = Context {
                now,
                ..context(&records, &marks)
            };
            let case = format!("until {until} on {} at {now}", item.key());
            assert_eq!(area.value(item, &cx).is_some(), reads, "{case}");
        }
    }

    #[test]
    fn the_status_options_are_the_ids_the_plan_gives() {
        let registry = Registry::new([]);
        let Type::Select(options) = &registry.get("status").unwrap().ty else {
            panic!("status is a select field");
        };
        let ids: Vec<&str> = options.iter().map(|option| option.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "not_reviewed",
                "review_requested",
                "changes_requested",
                "author_responded",
                "review_addressed",
                "reviewed",
                "new",
                "assigned",
                "answered",
                "needs_reply",
                "fix_open",
            ]
        );
        assert_eq!(options[3].name, "Author Responded");
    }

    #[test]
    fn kind_draft_and_involves_come_from_the_row() {
        let mut pr = pr_row();
        pr.pr.is_draft = true;
        pr.pr.requested.push("ann".into());
        let mut issue = issue_row();
        issue.issue.assignees = vec!["bob".into()];
        issue.issue.comments = vec![crate::model::IssueComment {
            author: "cat".into(),
            on_team: true,
            is_bot: false,
            at: at(2),
        }];
        let records = Records::default();
        let marks = BTreeMap::new();
        let registry = Registry::new([]);
        let cx = context(&records, &marks);
        let value = |key: &str, item| registry.get(key).unwrap().value(item, &cx);
        assert_eq!(value("kind", Item::Pr(&pr)), select("pr"));
        assert_eq!(value("kind", Item::Issue(&issue)), select("issue"));
        assert_eq!(value("draft", Item::Pr(&pr)), Some(Value::YesNo(true)));
        assert_eq!(value("draft", Item::Issue(&issue)), None);
        assert_eq!(
            value("involves", Item::Pr(&pr)),
            people(&["ann", "bob", "cat", "dan", "eve"]),
            "once each: the author, those asked, the assignees and the reviewers"
        );
        assert_eq!(
            value("involves", Item::Issue(&issue)),
            people(&["ann", "bob", "cat"]),
            "the author, the assignees and those who commented"
        );
    }

    #[test]
    fn was_and_changed_come_from_the_inbox() {
        let row = pr_row();
        let mut records = Records::default();
        let kind = crate::records::Kind::Pr;
        let status = |id: &str| Seen::from([(crate::records::STATUS.to_owned(), id.into())]);
        records.observe(kind, &[7], &[(7, status("author_responded"))], at(4));
        let marks = BTreeMap::new();
        let registry = Registry::new([]);
        let value = |key: &str, records: &Records| {
            let cx = context(records, &marks);
            registry.get(key).unwrap().value(Item::Pr(&row), &cx)
        };
        assert_eq!(value("was", &records), None, "read on the first run");
        assert_eq!(value("changed", &records), None, "never seen to change");
        records.observe(kind, &[7], &[(7, status("changes_requested"))], at(5));
        assert_eq!(value("was", &records), select("author_responded"));
        assert_eq!(value("changed", &records), Some(Value::Time(at(5))));
        records.mark(7, true, at(6));
        assert_eq!(value("was", &records), None, "only while unread");
        assert_eq!(value("changed", &records), Some(Value::Time(at(5))));
    }

    #[test]
    fn a_branch_and_a_plugin_mark_are_matched_whole() {
        let registry = Registry::new([("ci", 'c')]);
        let whole = |key: &str| registry.get(key).unwrap().is_whole();
        assert!(whole("base"));
        assert!(whole("plugin.ci"));
        assert!(!whole("title"));
        assert!(!whole("note"));
    }
}
