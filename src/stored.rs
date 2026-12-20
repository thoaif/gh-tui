//! Fields of your own. `[field.KEY]` in the config defines one, and `gh-tui set` keeps its
//! value on a pull request or an issue in the records file. The registry reads them like any
//! other field, through [`crate::fields::Registry::with_stored`]. A `[field.KEY]` with rules
//! is worked out by them instead: see [`crate::computed`].
//! docs/adr/0008b-values-of-your-own-are-read-through-the-config.md says why they are
//! kept as they are.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;
use std::str::FromStr;

use anyhow::{Result, anyhow, bail};
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde::de::value::MapAccessDeserializer;
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};

use crate::computed::{self, Computed, Extra, Step};
use crate::config::Config;
use crate::fields::{Choice, Context, Item, Kind, Registry, Type, Value};
use crate::records::{self, FieldValue, Records, is_issue_basis};

const RESERVED: [&str; 4] = ["pr", "issue", "merged", "all"];

/// The colors of the theme's palette that an option can name, as Catppuccin names them.
pub const COLORS: [&str; 24] = [
    "rosewater",
    "pink",
    "mauve",
    "red",
    "peach",
    "yellow",
    "green",
    "teal",
    "sky",
    "sapphire",
    "blue",
    "lavender",
    "text",
    "subtext1",
    "subtext0",
    "overlay2",
    "overlay1",
    "overlay0",
    "surface2",
    "surface1",
    "surface0",
    "base",
    "mantle",
    "crust",
];

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FieldConfig {
    pub on: Option<On>,
    #[serde(rename = "type")]
    pub ty: Option<TypeName>,
    pub name: Option<String>,
    /// The question the field answers, for whoever sets it.
    pub description: Option<String>,
    pub options: Vec<OptionConfig>,
    pub min: Option<i64>,
    pub max: Option<i64>,
    pub until: Option<Until>,
    pub manual: Option<ManualConfig>,
    pub rules: Option<Vec<Step>>,
    pub extra: Vec<Extra>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ManualConfig {
    /// How long a value set by hand lasts, unless `gh-tui set --until` says otherwise. The
    /// default is `change`.
    pub until: Option<Until>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum On {
    Pr,
    Issue,
    Unit,
}

impl On {
    pub(crate) fn kind(self) -> Kind {
        match self {
            Self::Pr => Kind::Pr,
            Self::Issue => Kind::Issue,
            Self::Unit => Kind::Unit,
        }
    }
}

/// The types a config can name, as [`Type::name`] gives them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TypeName {
    Text,
    People,
    Select,
    Tags,
    Scale,
    Number,
    Time,
    #[serde(rename = "yes/no")]
    YesNo,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OptionConfig {
    pub id: String,
    pub name: Option<String>,
    /// A color of the theme's palette, such as `green`.
    pub color: Option<String>,
    /// The number key of its tile.
    pub key: Option<u8>,
    /// The option whose tile it shares in a view of pull requests and issues.
    pub same_as: Option<String>,
    /// A shorter name, for where the name does not fit.
    pub short: Option<String>,
    /// What the option means, which the details print under its name.
    pub meaning: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub enum Until {
    /// Until the item changes: a new push, review or comment by a person on a pull
    /// request, a new comment by a person on an issue.
    Change,
    Push,
    /// Until the rules give something else than when it was set.
    Rules,
    Never,
    /// Until that day has passed.
    Date(Date),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredField {
    pub key: String,
    pub name: String,
    pub description: Option<String>,
    pub ty: Type,
    /// The options of a select field, or the tags a tags field allows. Empty for other
    /// types, and for a tags field that takes any tag.
    pub options: Vec<Choice>,
    pub colors: BTreeMap<String, String>,
    /// The kind of item it is on, or `None` for pull requests and issues.
    pub only: Option<Kind>,
    pub until: Until,
    /// Worked out by rules, and set by hand over them.
    pub by_hand: bool,
}

impl<'de> Deserialize<'de> for OptionConfig {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        /// The table form, read with the derived code of a twin type, which has no
        /// string form and so does not come back here.
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Table {
            id: String,
            #[serde(default)]
            name: Option<String>,
            #[serde(default)]
            color: Option<String>,
            #[serde(default)]
            key: Option<u8>,
            #[serde(default)]
            same_as: Option<String>,
            #[serde(default)]
            short: Option<String>,
            #[serde(default)]
            meaning: Option<String>,
        }

        struct Either;

        impl<'de> Visitor<'de> for Either {
            type Value = OptionConfig;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an option's id, or a table with its `id`")
            }

            fn visit_str<E: de::Error>(self, id: &str) -> Result<OptionConfig, E> {
                Ok(OptionConfig {
                    id: id.to_owned(),
                    ..OptionConfig::default()
                })
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<OptionConfig, A::Error> {
                let Table {
                    id,
                    name,
                    color,
                    key,
                    same_as,
                    short,
                    meaning,
                } = Table::deserialize(MapAccessDeserializer::new(map))?;
                Ok(OptionConfig {
                    id,
                    name,
                    color,
                    key,
                    same_as,
                    short,
                    meaning,
                })
            }
        }

        deserializer.deserialize_any(Either)
    }
}

impl FromStr for Until {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        Ok(match text {
            "change" => Self::Change,
            "push" => Self::Push,
            "rules" => Self::Rules,
            "never" => Self::Never,
            _ => Self::Date(text.parse().map_err(|_| {
                format!("`{text}` is not change, push, rules, never or a date such as 2027-01-15")
            })?),
        })
    }
}

impl TryFrom<String> for Until {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        text.parse()
    }
}

impl fmt::Display for Until {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Change => f.write_str("change"),
            Self::Push => f.write_str("push"),
            Self::Rules => f.write_str("rules"),
            Self::Never => f.write_str("never"),
            Self::Date(date) => write!(f, "{date}"),
        }
    }
}

impl Until {
    pub(crate) fn check(self, on: Option<Kind>, by_hand: bool) -> Result<(), String> {
        match self {
            Self::Rules if !by_hand => Err("`rules` needs a field worked out by rules".to_owned()),
            Self::Push if on != Some(Kind::Pr) => {
                Err("an issue has no commits, so `push` cannot end a value on one".to_owned())
            }
            _ => Ok(()),
        }
    }
}

impl FieldConfig {
    pub fn is_computed(&self, key: &str) -> bool {
        self.rules.is_some() || !self.extra.is_empty() || computed::ships(key)
    }

    pub fn stored(&self, key: &str) -> Result<StoredField, String> {
        check_key(key)?;
        let options = choices(&self.options)?;
        let ty = match (self.ty, options.is_empty()) {
            (Some(ty), _) => ty,
            (None, false) => TypeName::Select,
            (None, true) => {
                return Err(
                    "it needs a `type`: select, tags, scale, number, text or yes/no, \
                     or `options` for a select field"
                        .to_owned(),
                );
            }
        };
        if !options.is_empty() && !matches!(ty, TypeName::Select | TypeName::Tags) {
            return Err("only a select field or a tags field has `options`".to_owned());
        }
        if (self.min.is_some() || self.max.is_some()) && ty != TypeName::Scale {
            return Err("only a scale has `min` and `max`".to_owned());
        }
        if self.manual.is_some() {
            return Err("`manual` is for a field worked out by rules".to_owned());
        }
        let ty = match ty {
            TypeName::Select if options.is_empty() => {
                return Err("a select field needs `options`".to_owned());
            }
            TypeName::Select => Type::Select(options.clone()),
            TypeName::Tags => Type::Tags,
            TypeName::Scale => match (self.min, self.max) {
                (Some(min), Some(max)) if min < max => Type::Scale { min, max },
                (Some(_), Some(_)) => return Err("`min` must be less than `max`".to_owned()),
                _ => return Err("a scale needs `min` and `max`".to_owned()),
            },
            TypeName::Number => Type::Number,
            TypeName::Text => Type::Text,
            TypeName::YesNo => Type::YesNo,
            TypeName::People | TypeName::Time => {
                return Err(
                    "a field you set is select, tags, scale, number, text or yes/no".to_owned(),
                );
            }
        };
        let only = self.on.map(On::kind);
        if only == Some(Kind::Unit) {
            return Err(
                "a unit keeps no values of its own: put the field on its issue or pull request"
                    .to_owned(),
            );
        }
        let until = self.until.unwrap_or(Until::Change);
        until
            .check(only, false)
            .map_err(|e| format!("`until`: {e}"))?;
        Ok(StoredField {
            key: key.to_owned(),
            name: self.name.clone().unwrap_or_else(|| words(key, true)),
            description: self.description.clone(),
            ty,
            options,
            colors: colors(&self.options),
            only,
            until,
            by_hand: false,
        })
    }
}

pub(crate) fn choices(options: &[OptionConfig]) -> Result<Vec<Choice>, String> {
    let choices = options
        .iter()
        .map(OptionConfig::choice)
        .collect::<Result<Vec<_>, _>>()?;
    for (at, option) in options.iter().enumerate() {
        let id = &option.id;
        if options[..at].iter().any(|earlier| earlier.id == *id) {
            return Err(format!("the option `{id}` is there twice"));
        }
        if let Some(same) = &option.same_as
            && (same == id || !options.iter().any(|other| other.id == *same))
        {
            return Err(format!(
                "the option `{id}` is the same as `{same}`, which is not another of its options"
            ));
        }
        if option.key.is_some_and(|key| !(1..=9).contains(&key)) {
            return Err(format!(
                "the option `{id}` needs a `key` from 1 to 9, a number key"
            ));
        }
        if let Some(color) = option.color.as_deref().filter(|c| !COLORS.contains(c)) {
            return Err(format!(
                "the option `{id}` has the color `{color}`, which is not one of the theme's: {}",
                COLORS.join(", ")
            ));
        }
    }
    Ok(choices)
}

impl OptionConfig {
    fn choice(&self) -> Result<Choice, String> {
        let id = &self.id;
        let fits = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-';
        if id.is_empty() || !id.chars().all(fits) {
            return Err(format!("`{id}` is not an option id: use a-z, 0-9, _ and -"));
        }
        Ok(Choice {
            id: id.clone(),
            name: self.name.clone().unwrap_or_else(|| words(id, false)),
        })
    }
}

fn colors(options: &[OptionConfig]) -> BTreeMap<String, String> {
    let colored = options.iter().filter_map(|option| {
        let color = option.color.clone()?;
        Some((option.id.clone(), color))
    });
    colored.collect()
}

pub(crate) fn words(key: &str, heading: bool) -> String {
    let words = key.replace('_', " ");
    let mut chars = words.chars();
    match chars.next() {
        Some(first) if heading => first.to_uppercase().chain(chars).collect(),
        _ => words,
    }
}

pub(crate) fn check_key(key: &str) -> Result<(), String> {
    let fits = key.starts_with(|c: char| c.is_ascii_lowercase())
        && key
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if !fits {
        return Err(format!(
            "`{key}` is not a field key: use a-z, 0-9 and _, starting with a letter"
        ));
    }
    if RESERVED.contains(&key) {
        return Err(format!(
            "a filter reads `{key}` as a part of a unit or as all:, so yours needs another key"
        ));
    }
    if Registry::builtin([]).get(key).is_some() {
        return Err(format!(
            "gh-tui has a field `{key}` already, so yours needs another key"
        ));
    }
    Ok(())
}

pub fn tables<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, FieldConfig>, D::Error> {
    let tables = BTreeMap::<String, FieldConfig>::deserialize(deserializer)?;
    for (key, table) in &tables {
        let checked = if table.is_computed(key) {
            computed::check(key, table)
        } else {
            table.stored(key).map(drop)
        };
        checked.map_err(|e| de::Error::custom(format!("field `{key}`: {e}")))?;
    }
    Ok(tables)
}

pub fn fields(config: &Config, repo: &str) -> Result<Vec<StoredField>> {
    let mut tables = config.field.clone();
    if let Some((_, rules)) = config.written(repo) {
        tables.extend(rules.field.clone());
    }
    defined(tables)
}

pub fn defined(tables: BTreeMap<String, FieldConfig>) -> Result<Vec<StoredField>> {
    #[derive(Deserialize)]
    struct Defaults {
        field: BTreeMap<String, FieldConfig>,
    }
    let mut all = toml::from_str::<Defaults>(include_str!("defaults.toml"))
        .expect("the tests load defaults.toml")
        .field;
    all.extend(tables);
    all.iter()
        .filter(|(key, table)| !table.is_computed(key))
        .map(|(key, table)| table.stored(key).map_err(|e| anyhow!("field `{key}`: {e}")))
        .collect()
}

impl StoredField {
    pub fn parse(&self, text: &str) -> Result<serde_json::Value, String> {
        let text = text.trim();
        let key = &self.key;
        match &self.ty {
            Type::Select(_) => Ok(self.option(text)?.into()),
            Type::Tags => {
                let mut tags: Vec<String> = Vec::new();
                for tag in text.split(',').map(str::trim).filter(|tag| !tag.is_empty()) {
                    let tag = if self.options.is_empty() {
                        tag.to_owned()
                    } else {
                        self.option(tag)?
                    };
                    if !tags.contains(&tag) {
                        tags.push(tag);
                    }
                }
                if tags.is_empty() {
                    return Err(format!("give `{key}` a tag, or nothing to clear it"));
                }
                Ok(tags.into())
            }
            Type::Scale { min, max } => match text.parse::<i64>() {
                Ok(n) if (*min..=*max).contains(&n) => Ok(n.into()),
                _ => Err(format!("`{key}` takes a whole number from {min} to {max}")),
            },
            Type::Number => text
                .parse::<i64>()
                .map(Into::into)
                .map_err(|_| format!("`{key}` takes a whole number")),
            Type::Text => Ok(text.into()),
            Type::YesNo => match text.to_ascii_lowercase().as_str() {
                "yes" | "true" => Ok(true.into()),
                "no" | "false" => Ok(false.into()),
                _ => Err(format!("`{key}` takes yes or no")),
            },
            Type::People | Type::Time | Type::Refs => {
                Err(format!("`{key}` is not a field gh-tui keeps"))
            }
        }
    }

    fn option(&self, text: &str) -> Result<String, String> {
        let found = self
            .options
            .iter()
            .find(|o| o.id.eq_ignore_ascii_case(text));
        found.map(|option| option.id.clone()).ok_or_else(|| {
            format!(
                "`{text}` is not an option of `{}`: {}",
                self.key,
                ids(&self.options)
            )
        })
    }

    fn summary(&self) -> String {
        let takes = match &self.ty {
            Type::Select(options) => ids(options),
            Type::Tags if self.options.is_empty() => "tags".to_owned(),
            Type::Tags => format!("tags: {}", ids(&self.options)),
            Type::Scale { min, max } => format!("{min} to {max}"),
            Type::Number => "a whole number".to_owned(),
            Type::YesNo => "yes or no".to_owned(),
            ty => ty.name().to_owned(),
        };
        let on = match self.only {
            Some(Kind::Pr) => "on pull requests",
            Some(Kind::Issue) => "on issues",
            Some(Kind::Unit) => "on units",
            None => "on pull requests and issues",
        };
        format!("{} ({takes}), {on}", self.key)
    }
}

fn ids(options: &[Choice]) -> String {
    let ids: Vec<&str> = options.iter().map(|option| option.id.as_str()).collect();
    ids.join(", ")
}

pub fn value(ty: &Type, kept: &serde_json::Value) -> Option<Value> {
    match ty {
        Type::Select(options) => {
            let id = kept.as_str()?;
            options
                .iter()
                .any(|option| option.id == id)
                .then(|| Value::Select(id.to_owned()))
        }
        Type::Tags => {
            let tags = kept
                .as_array()?
                .iter()
                .map(|tag| tag.as_str().map(str::to_owned));
            tags.collect::<Option<_>>().map(Value::Tags)
        }
        Type::Scale { min, max } => kept
            .as_i64()
            .filter(|n| (*min..=*max).contains(n))
            .map(Value::Number),
        Type::Number => kept.as_i64().map(Value::Number),
        Type::Text => kept.as_str().map(|text| Value::Text(text.to_owned())),
        Type::YesNo => kept.as_bool().map(Value::YesNo),
        Type::People | Type::Time | Type::Refs => None,
    }
}

#[derive(Clone, Debug)]
pub struct Setting<'a> {
    pub assignment: &'a str,
    pub basis: Option<String>,
    pub by: String,
    pub until: Option<&'a str>,
    pub why: Option<String>,
    pub at: Timestamp,
}

/// The key and the value of `KEY=VALUE`, as `gh-tui set` takes them. The value is empty
/// to clear one.
pub fn split(assignment: &str) -> Result<(&str, &str)> {
    let Some((key, text)) = assignment.split_once('=') else {
        bail!("`{assignment}` is not KEY=VALUE: give a value, or KEY= to clear one");
    };
    Ok((key.trim(), text.trim()))
}

/// The field `key` names among those you can set: `fields`, the fields of your own in the
/// repository, and the fields of `computed` that take a value set by hand.
pub fn settable(fields: &[StoredField], computed: &Computed, key: &str) -> Result<StoredField> {
    let by_hand = computed.fields().iter().filter_map(|field| by_hand(field));
    let mut all = fields.iter().cloned().chain(by_hand);
    let found = all.find(|field| field.key.eq_ignore_ascii_case(key));
    found.ok_or_else(|| anyhow!("{}", unknown(fields, computed, key)))
}

pub fn all_settable(fields: &[StoredField], computed: &Computed) -> Vec<StoredField> {
    let by_hand = computed.fields().iter().filter_map(|field| by_hand(field));
    by_hand.chain(fields.iter().cloned()).collect()
}

fn by_hand(field: &computed::Field) -> Option<StoredField> {
    let manual = field.manual.as_ref()?;
    Some(StoredField {
        key: field.key.clone(),
        name: field.name.clone(),
        description: None,
        ty: Type::Select(field.choices.clone()),
        options: field.choices.clone(),
        colors: colors(&field.options),
        only: field.only,
        until: manual.until,
        by_hand: true,
    })
}

/// What `gh-tui set` keeps on item `number`: the key of the field, and its value, or `None`
/// to clear it. `fields` are the fields of your own in the repository, and `computed` its
/// fields worked out by rules. A value set by hand on one of those also needs what the
/// rules say: see [`computed::Field::set_by_hand`].
pub fn assign(
    fields: &[StoredField],
    computed: &Computed,
    number: u64,
    setting: Setting,
) -> Result<(String, Option<FieldValue>)> {
    let (key, text) = split(setting.assignment)?;
    let field = settable(fields, computed, key)?;
    if text.is_empty() {
        return Ok((field.key, None));
    }
    let v = field.parse(text).map_err(|e| anyhow!(e))?;
    let Some(basis) = setting.basis else {
        bail!(
            "--basis is needed to set a value: the basis `list --json` or `list --issues --json` \
             gave for #{number}"
        );
    };
    let kind = if is_issue_basis(&basis) {
        Kind::Issue
    } else {
        Kind::Pr
    };
    if let Some(only) = field.only.filter(|&only| only != kind) {
        let (on, other) = match only {
            Kind::Issue => ("issues", "a pull request's"),
            _ => ("pull requests", "an issue's"),
        };
        bail!(
            "`{}` is on {on}, and `{basis}` is {other} basis, so #{number} is not one",
            field.key
        );
    }
    let until = match setting.until {
        Some(text) => text.parse().map_err(|e: String| anyhow!("--until: {e}"))?,
        None => field.until,
    };
    until
        .check(Some(kind), field.by_hand)
        .map_err(|e| anyhow!("--until: {e}"))?;
    let value = FieldValue {
        v,
        by: setting.by,
        at: setting.at,
        basis,
        until: until.to_string(),
        why: setting.why.filter(|why| !why.trim().is_empty()),
        rules_said: None,
        seen: BTreeMap::new(),
    };
    Ok((field.key, Some(value)))
}

pub fn kept(
    fields: &[StoredField],
    computed: &Computed,
    item: Item,
    cx: &Context,
    setting: Setting,
) -> Result<(String, Option<FieldValue>)> {
    let number = item
        .number()
        .ok_or_else(|| anyhow!("a todo keeps no fields of its own"))?;
    let basis = item
        .basis()
        .expect("an open pull request or issue has a basis");
    if let Some(given) = &setting.basis
        && *given != basis
    {
        bail!(
            "#{number} has changed since you read it: its basis is {basis} now, not {given}. \
             Read it again before you set it"
        );
    }
    let setting = Setting {
        basis: Some(basis),
        ..setting
    };
    let (key, value) = assign(fields, computed, number, setting)?;
    let by_hand = computed.get(&key).filter(|field| field.manual.is_some());
    let value = match (value, by_hand) {
        (Some(value), Some(field)) => {
            Some(field.set_by_hand(item, cx, value).map_err(|e| anyhow!(e))?)
        }
        (value, _) => value,
    };
    Ok((key, value))
}

pub struct Watched<'a> {
    pub registry: &'a Registry,
    pub watching: &'a [String],
    pub viewer: &'a str,
}

pub fn keep(
    path: &Path,
    values: Vec<(Item, String, Option<FieldValue>)>,
    watched: &Watched,
    now: Timestamp,
) -> Result<Records> {
    Records::update(path, |records| {
        for (item, key, value) in values {
            let Some(number) = item.number() else {
                continue;
            };
            records.set_field(number, &key, value);
            let Some(before) = records
                .inbox
                .get(&number)
                .filter(|kept| kept.read.is_some())
            else {
                continue;
            };
            let cx = Context {
                viewer: watched.viewer,
                now,
                records,
                marks: Vec::new(),
            };
            let seen = watched.registry.seen(watched.watching, item, &cx);
            if before.seen != seen {
                let kind = match item.kind() {
                    Kind::Issue => records::Kind::Issue,
                    _ => records::Kind::Pr,
                };
                records.set_here(number, kind, seen, now);
            }
        }
    })
}

fn unknown(fields: &[StoredField], computed: &Computed, key: &str) -> String {
    let why = if let Some(field) = computed.get(key) {
        format!(
            "`{}` is worked out by rules, and has no `manual` setting to set it by hand",
            field.key
        )
    } else if let Some(field) = Registry::new([]).get(key) {
        format!(
            "`{}` comes from GitHub, or is worked out from it, so it cannot be set",
            field.key
        )
    } else {
        format!("there is no field `{key}`")
    };
    let by_hand = computed.fields().iter().filter_map(|field| by_hand(field));
    let list: Vec<String> = fields
        .iter()
        .cloned()
        .chain(by_hand)
        .map(|field| format!("  {}", field.summary()))
        .collect();
    format!("{why}. The fields you can set:\n{}", list.join("\n"))
}

/// Whether `kept`, a value kept on `item`, has ended because its `until` has passed. `rules`
/// is what the rules give the item now, which ends a value set by hand with
/// `until = "rules"` when it differs from what they gave then. On an item gh-tui knows no
/// basis of, a merged pull request, `change` and `push` cannot tell, and the value lasts.
pub fn ended(kept: &FieldValue, item: Item, now: Timestamp, rules: Option<&str>) -> bool {
    fn commit(basis: &str) -> &str {
        basis.split_once('.').map_or(basis, |(commit, _)| commit)
    }
    match kept.until.parse().unwrap_or(Until::Change) {
        Until::Never => false,
        Until::Date(date) => now.to_zoned(TimeZone::system()).date() > date,
        Until::Change => item.basis().is_some_and(|basis| basis != kept.basis),
        Until::Push => item
            .basis()
            .is_some_and(|basis| commit(&basis) != commit(&kept.basis)),
        Until::Rules => rules != kept.rules_said.as_deref(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const CONFIG: &str = r#"
        [field.addressed]
        on = "pr"
        description = "Does the answer deal with every point of the last request for changes?"
        options = [
          { id = "yes",    color = "green" },
          { id = "partly", color = "yellow" },
          { id = "no",     color = "red" },
        ]
        until = "change"

        [field.effort]
        on   = "issue"
        type = "scale"
        min  = 1
        max  = 5

        [field.started]
        on = "issue"
        type = "yes/no"
        until = "never"

        [field.area]
        type = "tags"
        options = ["ui", "cli", { id = "release_notes", name = "Release notes" }]

        [repo."Acme/Rocket".field.effort]
        on = "issue"
        type = "number"
        name = "Points"
    "#;

    fn config(text: &str) -> Result<Config, String> {
        toml::from_str(text).map_err(|e| e.message().to_owned())
    }

    fn fields(repo: &str) -> Vec<StoredField> {
        super::fields(&config(CONFIG).unwrap(), repo).unwrap()
    }

    fn field<'a>(fields: &'a [StoredField], key: &str) -> &'a StoredField {
        fields.iter().find(|field| field.key == key).unwrap()
    }

    fn setting(assignment: &str) -> Setting<'_> {
        Setting {
            assignment,
            basis: Some("a1b2c3d.1765706400".into()),
            by: "me".into(),
            until: None,
            why: None,
            at: "2026-12-14T10:00:00Z".parse().unwrap(),
        }
    }

    fn on_issue(assignment: &str) -> Setting<'_> {
        Setting {
            basis: Some("issue.1765706400".into()),
            ..setting(assignment)
        }
    }

    fn error(fields: &[StoredField], number: u64, setting: Setting) -> String {
        assign(fields, &Computed::default(), number, setting)
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn the_plans_fields_load_as_written() {
        let fields = fields("other/repo");
        let keys: Vec<&str> = fields.iter().map(|field| field.key.as_str()).collect();
        assert_eq!(keys, ["addressed", "area", "effort", "started"]);

        let addressed = field(&fields, "addressed");
        let Type::Select(options) = &addressed.ty else {
            panic!("options without a type make a select field");
        };
        let ids: Vec<&str> = options.iter().map(|option| option.id.as_str()).collect();
        assert_eq!(ids, ["yes", "partly", "no"]);
        assert_eq!(addressed.name, "Addressed");
        assert_eq!(addressed.only, Some(Kind::Pr));
        assert_eq!(addressed.until, Until::Change);
        assert!(
            addressed
                .description
                .as_deref()
                .unwrap()
                .starts_with("Does")
        );

        assert_eq!(field(&fields, "effort").ty, Type::Scale { min: 1, max: 5 });
        let started = field(&fields, "started");
        assert_eq!((&started.ty, started.until), (&Type::YesNo, Until::Never));
        let area = field(&fields, "area");
        assert_eq!((&area.ty, area.only), (&Type::Tags, None));
        assert_eq!(area.options[2].name, "Release notes");
        assert_eq!(area.options[0].name, "ui", "the id when no name is given");
    }

    #[test]
    fn an_existing_field_named_todo_still_loads() {
        let config = config("[field.todo]\non = 'issue'\ntype = 'text'").unwrap();
        let own = super::fields(&config, "acme/rocket").unwrap();
        assert!(own.iter().any(|field| field.key == "todo"));
    }

    #[test]
    fn a_repositorys_field_takes_the_place_of_the_one_of_its_key() {
        let fields = fields("acme/rocket");
        let effort = field(&fields, "effort");
        assert_eq!(
            (&effort.ty, effort.name.as_str()),
            (&Type::Number, "Points")
        );
        assert_eq!(fields.len(), 4, "the others stay");
    }

    #[test]
    fn gh_tui_ships_addressed_and_started_and_a_field_of_yours_replaces_one() {
        let shipped = super::fields(&Config::default(), "a/b").unwrap();
        assert_eq!(shipped.len(), 2);
        let addressed = &shipped[0];
        let options: Vec<&str> = addressed.options.iter().map(|o| o.id.as_str()).collect();
        assert_eq!(
            (
                addressed.key.as_str(),
                options,
                addressed.only,
                addressed.until
            ),
            (
                "addressed",
                vec!["yes", "partly", "no"],
                Some(Kind::Pr),
                Until::Change
            )
        );
        let started = &shipped[1];
        assert_eq!(
            (
                started.key.as_str(),
                &started.ty,
                started.only,
                started.until
            ),
            ("started", &Type::YesNo, Some(Kind::Issue), Until::Never)
        );
        let config = config("[field.started]\ntype = \"text\"").unwrap();
        let yours = super::fields(&config, "a/b").unwrap();
        assert_eq!((yours.len(), &yours[1].ty), (2, &Type::Text));
        assert_eq!(yours[1].only, None, "nothing of the shipped one stays");
    }

    #[test]
    fn a_field_the_config_gets_wrong_is_an_error_that_says_what() {
        let cases = [
            (
                "[field.effort]\ntype = \"scale\"\nmin = 1",
                "a scale needs `min` and `max`",
            ),
            (
                "[field.effort]\ntype = \"scale\"\nmin = 5\nmax = 1",
                "`min` must be less",
            ),
            ("[field.effort]\nmin = 1", "it needs a `type`"),
            (
                "[field.x]\ntype = \"select\"",
                "a select field needs `options`",
            ),
            (
                "[field.x]\ntype = \"text\"\noptions = [\"a\"]",
                "only a select field or",
            ),
            ("[field.x]\ntype = \"number\"\nmax = 3", "only a scale has"),
            ("[field.x]\ntype = \"people\"", "a field you set is select"),
            (
                "[field.x]\noptions = [\"a\", \"a\"]",
                "the option `a` is there twice",
            ),
            (
                "[field.x]\noptions = [\"Yes\"]",
                "`Yes` is not an option id",
            ),
            (
                "[field.Effort]\ntype = \"text\"",
                "`Effort` is not a field key",
            ),
            (
                "[field.\"plugin.ci\"]\ntype = \"text\"",
                "is not a field key",
            ),
            (
                "[field.status]\ntype = \"select\"",
                "`type` is for a field you set, and rules work out this one",
            ),
            (
                "[field.x]\noptions = [{ id = \"a\", color = \"grene\" }]",
                "the option `a` has the color `grene`, which is not one of the theme's",
            ),
            ("[field.label]\ntype = \"tags\"", "a field `label` already"),
            (
                "[field.x]\noptions = [{ id = \"a\", same_as = \"b\" }]",
                "`a` is the same as `b`, which is not another of its options",
            ),
            (
                "[field.x]\noptions = [{ id = \"a\", key = 10 }]",
                "the option `a` needs a `key` from 1 to 9",
            ),
            (
                "[field.merged]\ntype = \"yes/no\"",
                "a filter reads `merged` as a part of a unit",
            ),
            ("[field.all]\ntype = \"text\"", "reads `all` as a part"),
            (
                "[field.x]\ntype = \"text\"\nuntil = \"rules\"",
                "`rules` needs a field",
            ),
            (
                "[field.x]\non = \"issue\"\ntype = \"text\"\nuntil = \"push\"",
                "an issue has no commits",
            ),
            (
                "[field.x]\ntype = \"text\"\nuntil = \"push\"",
                "an issue has no commits",
            ),
            (
                "[field.x]\ntype = \"text\"\nuntil = \"soon\"",
                "`soon` is not change",
            ),
            (
                "[field.x]\ntype = \"text\"\non = \"unit\"",
                "a unit keeps no values of its own",
            ),
            (
                "[field.x]\ntype = \"text\"\nrules = []",
                "rules give one of the field's `options`, or people with `type = \"people\"`",
            ),
            (
                "[field.x]\nrules = [{ when = \"is:pr\" }]",
                "missing field `then`",
            ),
            (
                "[field.x]\noptions = [{ id = \"a\", colour = \"red\" }]",
                "unknown field",
            ),
            (
                "[repo.\"a/b\".field.x]\ntype = \"select\"",
                "needs `options`",
            ),
        ];
        for (text, wanted) in cases {
            let error = config(text).unwrap_err();
            assert!(error.contains(wanted), "{text}: {error}");
        }
        assert!(config("[field.x]\non = \"pr\"\ntype = \"text\"\nuntil = \"push\"").is_ok());
    }

    #[test]
    fn set_keeps_the_value_with_who_when_the_basis_and_why() {
        let fields = fields("other/repo");
        let mut setting = setting("addressed=Partly");
        setting.why = Some("The deadline point has no reply".into());
        let (key, value) = assign(&fields, &Computed::default(), 114, setting).unwrap();
        let value = value.unwrap();
        assert_eq!((key.as_str(), &value.v), ("addressed", &"partly".into()));
        assert_eq!(
            (value.by.as_str(), value.basis.as_str()),
            ("me", "a1b2c3d.1765706400")
        );
        assert_eq!(value.until, "change", "the field's own");
        assert_eq!(
            value.why.as_deref(),
            Some("The deadline point has no reply")
        );
        assert_eq!(value.at, "2026-12-14T10:00:00Z".parse().unwrap());

        let mut setting = on_issue("started=yes");
        setting.why = Some(" ".into());
        let (_, value) = assign(&fields, &Computed::default(), 81, setting).unwrap();
        let value = value.unwrap();
        assert_eq!((value.v, value.until.as_str()), (true.into(), "never"));
        assert_eq!(value.why, None, "no reason given");

        let mut setting = on_issue("effort=3");
        setting.until = Some("2027-01-15");
        let (_, value) = assign(&fields, &Computed::default(), 81, setting).unwrap();
        assert_eq!(value.unwrap().until, "2027-01-15", "as given");
    }

    #[test]
    fn set_reads_each_type_of_value() {
        let config = config(
            r#"
            [field.points]
            type = "number"
            [field.summary]
            type = "text"
            [field.topics]
            type = "tags"
            "#,
        )
        .unwrap();
        let mut fields = super::fields(&config, "a/b").unwrap();
        fields.extend(self::fields("a/b"));
        let v = |assignment: &str| {
            let (_, value) =
                assign(&fields, &Computed::default(), 81, on_issue(assignment)).unwrap();
            value.unwrap().v
        };
        assert_eq!(v("points=-3"), json!(-3));
        assert_eq!(v("summary= Two of three = done "), "Two of three = done");
        assert_eq!(v("topics=b, a,,b"), json!(["b", "a"]));
        assert_eq!(v("area=UI,release_notes"), json!(["ui", "release_notes"]));
        assert_eq!(v("effort=5"), json!(5));
        assert_eq!(v("started=No"), false);

        let wrong = |assignment: &str| error(&fields, 81, on_issue(assignment));
        assert_eq!(wrong("points=2.5"), "`points` takes a whole number");
        assert_eq!(
            wrong("effort=6"),
            "`effort` takes a whole number from 1 to 5"
        );
        assert_eq!(wrong("started=maybe"), "`started` takes yes or no");
        assert_eq!(
            wrong("area=ui,web"),
            "`web` is not an option of `area`: ui, cli, release_notes"
        );
        assert_eq!(
            wrong("topics=,"),
            "give `topics` a tag, or nothing to clear it"
        );
    }

    #[test]
    fn set_with_no_value_clears_and_needs_no_basis() {
        let fields = fields("other/repo");
        let setting = Setting {
            basis: None,
            ..setting("addressed=")
        };
        let (key, value) = assign(&fields, &Computed::default(), 114, setting).unwrap();
        assert_eq!((key.as_str(), value), ("addressed", None));
    }

    #[test]
    fn set_says_what_it_cannot_set_and_what_it_can() {
        let fields = fields("other/repo");
        let list = "The fields you can set:\n  \
            addressed (yes, partly, no), on pull requests\n  \
            area (tags: ui, cli, release_notes), on pull requests and issues\n  \
            effort (1 to 5), on issues\n  \
            started (yes or no), on issues\n  \
            status (not_reviewed, review_requested, changes_requested, author_responded, \
            review_addressed, reviewed, new, assigned, answered, needs_reply, fix_open), on pull \
            requests and issues";
        let wrong = |assignment: &str| error(&fields, 114, setting(assignment));
        assert_eq!(
            wrong("adressed=yes"),
            format!("there is no field `adressed`. {list}")
        );
        assert_eq!(
            wrong("stage=done"),
            format!(
                "`stage` is worked out by rules, and has no `manual` setting to set it by hand. \
                 {list}"
            )
        );
        assert!(wrong("Label=bug").starts_with("`labels` comes from GitHub"));
        assert_eq!(
            wrong("addressed=maybe"),
            "`maybe` is not an option of `addressed`: yes, partly, no"
        );
        assert_eq!(
            wrong("addressed"),
            "`addressed` is not KEY=VALUE: give a value, or KEY= to clear one"
        );
        assert!(
            error(&[], 114, setting("effort=3"))
                .starts_with("there is no field `effort`. The fields you can set:\n  status ("),
            "status, set by hand"
        );
    }

    #[test]
    fn set_checks_the_basis_and_until() {
        let fields = fields("other/repo");
        let no_basis = Setting {
            basis: None,
            ..setting("addressed=yes")
        };
        assert!(error(&fields, 114, no_basis).starts_with("--basis is needed"));
        assert_eq!(
            error(&fields, 81, on_issue("addressed=yes")),
            "`addressed` is on pull requests, and `issue.1765706400` is an issue's basis, so \
             #81 is not one"
        );
        assert_eq!(
            error(&fields, 114, setting("effort=3")),
            "`effort` is on issues, and `a1b2c3d.1765706400` is a pull request's basis, so \
             #114 is not one"
        );
        let until = |setting: Setting<'static>, until| {
            error(
                &fields,
                1,
                Setting {
                    until: Some(until),
                    ..setting
                },
            )
        };
        assert_eq!(
            until(on_issue("area=ui"), "push"),
            "--until: an issue has no commits, so `push` cannot end a value on one"
        );
        assert_eq!(
            until(setting("area=ui"), "rules"),
            "--until: `rules` needs a field worked out by rules"
        );
        assert_eq!(
            until(setting("area=ui"), "Never"),
            "--until: `Never` is not change, push, rules, never or a date such as 2027-01-15"
        );
        let (_, value) = assign(
            &fields,
            &Computed::default(),
            114,
            Setting {
                until: Some("push"),
                ..setting("area=ui")
            },
        )
        .unwrap();
        assert_eq!(value.unwrap().until, "push", "a pull request has commits");
    }

    #[test]
    fn a_kept_value_that_no_longer_fits_its_field_reads_as_none() {
        let fields = fields("other/repo");
        let ty = |key| &field(&fields, key).ty;
        assert_eq!(
            value(ty("addressed"), &json!("yes")),
            Some(Value::Select("yes".into()))
        );
        assert_eq!(
            value(ty("addressed"), &json!("maybe")),
            None,
            "an option taken out"
        );
        assert_eq!(value(ty("effort"), &json!(5)), Some(Value::Number(5)));
        assert_eq!(
            value(ty("effort"), &json!(9)),
            None,
            "the scale was made smaller"
        );
        assert_eq!(value(ty("effort"), &json!("5")), None, "the type changed");
        assert_eq!(value(ty("started"), &json!(true)), Some(Value::YesNo(true)));
        let tags = value(ty("area"), &json!(["ui", "web"]));
        assert_eq!(tags, Some(Value::Tags(vec!["ui".into(), "web".into()])));
        assert_eq!(
            value(&Type::Text, &json!("Ok")),
            Some(Value::Text("Ok".into()))
        );
    }

    #[test]
    fn until_reads_back_as_it_was_written() {
        for text in ["change", "push", "rules", "never", "2027-01-15"] {
            assert_eq!(text.parse::<Until>().unwrap().to_string(), text);
        }
        assert!("2027-13-01".parse::<Until>().is_err());
    }
}
