//! Fields worked out by rules. Such a field has options and an ordered list of rules, each a
//! filter and the option it gives, and the first rule that matches gives the value.
//! `defaults.toml` ships the rules of `status`, `stage` and `next`. In the config,
//! `[field.KEY]` adds rules to them with `extra`, replaces them with `rules`, or defines a
//! field of your own, and `[repo."OWNER/NAME".field.KEY]` does the same in one repository. A
//! field with a `manual` setting also takes a value set by hand, which wins over the rules
//! after its `{ manual = true }` step until its `until` passes.
//! `docs/adr/0010-broken-rules-give-way-to-the-shipped-ones.md` says what happens when they
//! are broken, `docs/adr/0012-the-status-is-a-field-read-in-context.md` what rules read,
//! and `docs/adr/0013-values-set-by-hand-are-weighed-each-time-they-are-read.md` how a value
//! set by hand stands.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Range;
use std::sync::{Arc, LazyLock};

use serde::Deserialize;

use crate::config::Config;
use crate::fields::{self, Choice, Context, Item, Kind, Part, Registry, Type, Value};
use crate::filter::{self, Filter, Key, Query, Test};
use crate::records::FieldValue;
use crate::stored::{self, FieldConfig, OptionConfig, TypeName, Until};

const DEFAULTS: &str = include_str!("defaults.toml");

const FROM_INBOX: [&str; 2] = ["was", "changed"];

const INBOX: &str = "comes from the inbox, which follows the values that rules give, so rules \
                     cannot read it";

static SHIPPED_TABLES: LazyLock<BTreeMap<String, FieldConfig>> = LazyLock::new(|| {
    #[derive(Deserialize)]
    struct Defaults {
        field: BTreeMap<String, FieldConfig>,
    }
    toml::from_str::<Defaults>(DEFAULTS)
        .expect("the tests load defaults.toml")
        .field
        .into_iter()
        .filter(|(_, table)| table.rules.is_some())
        .collect()
});

static SHIPPED: LazyLock<Computed> = LazyLock::new(|| Computed::new(&Config::default(), None));

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub when: String,
    pub then: String,
}

/// One entry of a field's `rules`: a rule, or `{ manual = true }`, the place of a value set
/// by hand among them.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "StepTable")]
pub enum Step {
    Rule(Rule),
    Manual,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StepTable {
    when: Option<String>,
    then: Option<String>,
    manual: Option<bool>,
}

impl TryFrom<StepTable> for Step {
    type Error = String;

    fn try_from(table: StepTable) -> Result<Self, String> {
        match table {
            StepTable {
                manual: Some(true),
                when: None,
                then: None,
            } => Ok(Self::Manual),
            StepTable {
                manual: Some(true), ..
            } => Err("{ manual = true } is a step of its own, with no `when` or `then`".into()),
            StepTable {
                manual: Some(false),
                ..
            } => Err("`manual = false` is no step: leave it out".into()),
            StepTable {
                when: Some(when),
                then: Some(then),
                manual: None,
            } => Ok(Self::Rule(Rule { when, then })),
            StepTable { when: None, .. } => Err("missing field `when`".into()),
            StepTable { then: None, .. } => Err("missing field `then`".into()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Extra {
    pub before: String,
    pub when: String,
    pub then: String,
}

#[derive(Debug)]
pub struct Field {
    pub key: String,
    /// This field reads a plugin, directly or through another rule.
    pub live: bool,
    pub name: String,
    pub options: Vec<OptionConfig>,
    pub choices: Vec<Choice>,
    pub only: Option<Kind>,
    pub rules: Vec<Compiled>,
    /// How a value set by hand joins the rules, or `None` when it cannot be set by hand.
    pub manual: Option<Manual>,
    /// Each rule copies people from the field its `then` names, instead of giving an option.
    pub people: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Manual {
    /// How many rules go before the step. They win even over a value set by hand.
    pub after: usize,
    /// How long a value set by hand lasts, unless `gh-tui set --until` says otherwise.
    pub until: Until,
}

#[derive(Clone, Copy, Debug)]
pub struct Hand<'a> {
    pub kept: &'a FieldValue,
    pub state: HandState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandState {
    /// It wins over the rules after the `{ manual = true }` step.
    Live,
    /// Its `until` has passed. It stops winning and stays in the records file.
    Ended,
    /// The rules give it too, so it tells nothing.
    Retired,
}

enum Winner<'f> {
    /// The rule at this place, from 0.
    Rule(usize),
    /// A value set by hand, the id of one of the options.
    Hand(&'f str),
}

#[derive(Debug)]
pub struct Compiled {
    pub when: String,
    pub then: String,
    /// Where the config writes it, such as `extra rule 1 of [field.status]`, or `None` for a
    /// shipped rule.
    pub from: Option<String>,
    query: Query,
    terms: Vec<Term>,
    /// For a rule of a people field: the field it copies, and the kind of part it reads it
    /// on, as in `pr.author`.
    copies: Option<(Option<Part>, fields::Field)>,
}

/// One condition of a `when`, as spaces split them.
#[derive(Debug)]
struct Term {
    text: String,
    query: Query,
    reads: Vec<fields::Field>,
    asks_kind: bool,
}

/// The fields worked out by rules in one repository, each after the fields its rules read.
#[derive(Clone)]
pub struct Computed {
    fields: Vec<Arc<Field>>,
    problems: Vec<Problem>,
}

/// Why a field does not use the rules the config gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub key: String,
    pub text: String,
    pub carets: Option<String>,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)?;
        match &self.carets {
            Some(carets) => write!(f, "\n{carets}"),
            None => Ok(()),
        }
    }
}

impl Default for Computed {
    fn default() -> Self {
        SHIPPED.clone()
    }
}

impl fmt::Debug for Computed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let keys: Vec<&str> = self.fields.iter().map(|field| field.key.as_str()).collect();
        f.debug_struct("Computed")
            .field("fields", &keys)
            .field("problems", &self.problems)
            .finish()
    }
}

pub fn ships(key: &str) -> bool {
    SHIPPED_TABLES.contains_key(key)
}

pub fn check(key: &str, table: &FieldConfig) -> Result<(), String> {
    let set = [
        ("on", table.on.is_some()),
        ("type", table.ty.is_some()),
        ("name", table.name.is_some()),
        ("description", table.description.is_some()),
        ("options", !table.options.is_empty()),
        ("min", table.min.is_some()),
        ("max", table.max.is_some()),
        ("until", table.until.is_some()),
        ("manual", table.manual.is_some()),
    ];
    let ships = ships(key);
    let takes = |name: &str| {
        matches!(name, "on" | "name" | "description" | "options")
            || (!ships && matches!(name, "type" | "manual"))
    };
    if let Some((name, _)) = set.iter().find(|&&(name, set)| set && !takes(name)) {
        return Err(if *name == "manual" {
            format!("`manual`: {key} keeps the `manual` gh-tui ships")
        } else {
            format!("`{name}` is for a field you set, and rules work out this one")
        });
    }
    if let Some(shipped) = SHIPPED_TABLES.get(key) {
        return stored::choices(&over(shipped, table).options).map(drop);
    }
    stored::check_key(key)?;
    let people = match table.ty {
        None => false,
        Some(TypeName::People) => true,
        Some(_) => {
            return Err(
                "rules give one of the field's `options`, or people with `type = \"people\"`"
                    .into(),
            );
        }
    };
    let on = table.on.map(stored::On::kind);
    if let Some(manual) = table.manual {
        if people || on == Some(Kind::Unit) {
            let why = if people {
                "a value set by hand is one of the options, and a people field has none"
            } else {
                "a unit keeps no values of its own"
            };
            return Err(format!("`manual`: {why}"));
        }
        let until = manual.until.unwrap_or(Until::Change);
        until
            .check(on, true)
            .map_err(|e| format!("`manual`: {e}"))?;
    }
    if people && !table.options.is_empty() {
        return Err("a people field has no `options`: each rule's `then` names a field".into());
    }
    if !people && table.options.is_empty() {
        return Err("a field worked out by rules needs `options`, the values they give".into());
    }
    if table.rules.is_none() {
        return Err(format!(
            "`extra` adds to the rules gh-tui ships, and it ships none for `{key}`: give it \
             `rules`"
        ));
    }
    stored::choices(&table.options).map(drop)
}

impl Field {
    /// The id of the option `item` has: a value set by hand that wins, or else the `then` of
    /// the first rule that matches, which for a people field names the field it copies.
    pub fn value(&self, item: Item, cx: &Context) -> Option<&str> {
        match self.winner(item, cx)? {
            Winner::Rule(at) => Some(&self.rules[at].then),
            Winner::Hand(id) => Some(id),
        }
    }

    pub fn read(&self, item: Item, cx: &Context) -> Option<Value> {
        match self.winner(item, cx)? {
            Winner::Hand(id) => Some(Value::Select(id.to_owned())),
            Winner::Rule(at) => match &self.rules[at].copies {
                Some((part, field)) => copy(*part, field, item, cx),
                None => Some(Value::Select(self.rules[at].then.clone())),
            },
        }
    }

    pub fn ty(&self) -> Type {
        if self.people {
            Type::People
        } else {
            Type::Select(self.choices.clone())
        }
    }

    pub fn rules_say(&self, item: Item, cx: &Context) -> Option<&str> {
        self.rule(item, cx).map(|(_, rule)| rule.then.as_str())
    }

    /// The value set by hand on `item`, and how it stands. `None` when there is none, or
    /// when it is not an option an item of its kind can have.
    pub fn hand<'c>(&self, item: Item, cx: &Context<'c>) -> Option<Hand<'c>> {
        self.hand_against(item, cx, self.first(item, cx))
    }

    /// The value set by hand that gives `item` its value now, when one does.
    pub fn by_hand<'c>(&self, item: Item, cx: &Context<'c>) -> Option<&'c FieldValue> {
        self.winning(item, cx, self.first(item, cx))
    }

    /// The values the rules that can match `item` read on it, by field, as `gh-tui set` keeps
    /// them with a value set by hand: `null` for no value. Fields of the other kind of item
    /// are left out.
    pub fn seen(&self, item: Item, cx: &Context) -> BTreeMap<String, serde_json::Value> {
        let rules = self.rules.iter();
        let rules = rules.filter(|rule| rule.query.can_match(item.kind()));
        let reads = rules.flat_map(|rule| &rule.terms);
        let reads = reads.flat_map(|term| &term.reads);
        let on = reads.filter(|read| read.only.is_none_or(|only| only == item.kind()));
        let values = on.map(|read| {
            let value = read.value(item, cx);
            (
                read.key.clone(),
                value.as_ref().map_or(serde_json::Value::Null, json),
            )
        });
        values.collect()
    }

    /// `value`, set by hand on `item`, with what the rules give the item now and the values
    /// they read. An error when its option is not one an item of that kind can have: one
    /// that a rule able to match such an item gives, or that no rule gives.
    pub fn set_by_hand(
        &self,
        item: Item,
        cx: &Context,
        mut value: FieldValue,
    ) -> Result<FieldValue, String> {
        let id = value.v.as_str().unwrap_or_default();
        if !self.fits(id, item.kind()) {
            let ids = self.choices.iter().map(|choice| choice.id.as_str());
            let fit: Vec<&str> = ids.filter(|id| self.fits(id, item.kind())).collect();
            return Err(format!(
                "`{id}` is not an option of `{}` on {}: {}",
                self.key,
                article(noun(item.kind())),
                fit.join(", ")
            ));
        }
        value.rules_said = self.rules_say(item, cx).map(str::to_owned);
        value.seen = self.seen(item, cx);
        Ok(value)
    }

    /// The rule that gives `item` its value, and its place, from 1.
    pub fn rule(&self, item: Item, cx: &Context) -> Option<(usize, &Compiled)> {
        if self.only.is_some_and(|only| only != item.kind())
            || matches!(item, Item::Merged(_) | Item::Todo(..))
        {
            return None;
        }
        let at = self
            .rules
            .iter()
            .position(|rule| rule.query.matches(item, cx))?;
        Some((at + 1, &self.rules[at]))
    }

    pub fn option(&self, id: &str) -> Option<&OptionConfig> {
        self.options.iter().find(|option| option.id == id)
    }

    pub fn extra_at(&self, before: &str) -> Option<usize> {
        let mut rules = self.rules.iter();
        rules.position(|rule| !rule.is_extra() && rule.then == before)
    }

    /// The name of the option `id`, or `id` when it is none.
    pub fn name_of<'f>(&'f self, id: &'f str) -> &'f str {
        let choice = self.choices.iter().find(|choice| choice.id == id);
        choice.map_or(id, |choice| choice.name.as_str())
    }

    pub fn gives(&self, id: &str, kind: Kind) -> bool {
        self.only.is_none_or(|only| only == kind)
            && self
                .rules
                .iter()
                .any(|rule| rule.then == id && rule.query.can_match(kind))
    }

    /// The place, from 0, of the rule that gives `item` its value.
    fn first(&self, item: Item, cx: &Context) -> Option<usize> {
        self.rule(item, cx).map(|(at, _)| at - 1)
    }

    fn winner(&self, item: Item, cx: &Context) -> Option<Winner<'_>> {
        let first = self.first(item, cx);
        if let Some(kept) = self.winning(item, cx, first) {
            let id = kept.v.as_str()?;
            let choice = self.choices.iter().find(|choice| choice.id == id)?;
            return Some(Winner::Hand(&choice.id));
        }
        first.map(Winner::Rule)
    }

    fn winning<'c>(
        &self,
        item: Item,
        cx: &Context<'c>,
        first: Option<usize>,
    ) -> Option<&'c FieldValue> {
        let manual = self.manual.as_ref()?;
        if first.is_some_and(|at| at < manual.after) {
            return None;
        }
        let hand = self.hand_against(item, cx, first)?;
        (hand.state == HandState::Live).then_some(hand.kept)
    }

    fn hand_against<'c>(
        &self,
        item: Item,
        cx: &Context<'c>,
        first: Option<usize>,
    ) -> Option<Hand<'c>> {
        self.manual.as_ref()?;
        if self.only.is_some_and(|only| only != item.kind()) {
            return None;
        }
        let number = match item {
            Item::Pr(row) => row.pr.number,
            Item::Issue(row) => row.issue.number,
            Item::Unit(_) | Item::Merged(_) | Item::Todo(..) => return None,
        };
        let kept = cx.records.field(number, &self.key)?;
        let id = kept.v.as_str().filter(|id| self.fits(id, item.kind()))?;
        let rules = first.map(|at| self.rules[at].then.as_str());
        let state = if rules == Some(id) {
            HandState::Retired
        } else if stored::ended(kept, item, cx.now, rules) {
            HandState::Ended
        } else {
            HandState::Live
        };
        Some(Hand { kept, state })
    }

    /// Whether a value set by hand can be the option `id` on an item of `kind`: a rule able
    /// to match such an item gives it, or no rule gives it.
    pub fn fits(&self, id: &str, kind: Kind) -> bool {
        self.choices.iter().any(|choice| choice.id == id)
            && (self.gives(id, kind) || !self.rules.iter().any(|rule| rule.then == id))
    }
}

impl Compiled {
    pub fn copies(&self) -> Option<(Option<Part>, &fields::Field)> {
        self.copies.as_ref().map(|(part, field)| (*part, field))
    }

    pub fn is_extra(&self) -> bool {
        self.extra_place().is_some()
    }

    pub fn extra_place(&self) -> Option<usize> {
        let rest = self.from.as_deref()?.strip_prefix("extra rule ")?;
        let number: usize = rest.split(' ').next()?.parse().ok()?;
        number.checked_sub(1)
    }

    pub fn picks(&self, item: Item, cx: &Context, part: Part) -> Vec<u64> {
        self.query.picks(item, cx, part)
    }

    /// What each field this rule reads holds on `item`, such as `decision is
    /// changes_requested`.
    pub fn values(&self, item: Item, cx: &Context) -> Vec<String> {
        let mut reads: Vec<&fields::Field> = Vec::new();
        for field in self.terms.iter().flat_map(|term| &term.reads) {
            if !reads.iter().any(|read| read.key == field.key) {
                reads.push(field);
            }
        }
        reads.iter().map(|field| said(field, item, cx)).collect()
    }
}

impl Computed {
    pub fn new(config: &Config, repo: Option<&str>) -> Self {
        Self::compile(config, repo, None)
    }

    pub(crate) fn compile(config: &Config, repo: Option<&str>, plugins: Option<Registry>) -> Self {
        let mut tables: BTreeMap<&str, (&FieldConfig, String)> = config
            .field
            .iter()
            .map(|(key, table)| (key.as_str(), (table, format!("[field.{key}]"))))
            .collect();
        if let Some((name, rules)) = repo.and_then(|repo| config.written(repo)) {
            for (key, table) in &rules.field {
                let at = format!("[repo.\"{name}\".field.{key}]");
                tables.insert(key, (table, at));
            }
        }
        let computed = |key: &&str, table: &FieldConfig| table.is_computed(key);
        let own = tables
            .iter()
            .map(|(key, (table, _))| ((*key).to_owned(), (*table).clone()));
        let stored = stored::defined(own.collect()).unwrap_or_default();
        let keys: BTreeSet<&str> = SHIPPED_TABLES
            .keys()
            .map(String::as_str)
            .chain(
                tables
                    .iter()
                    .filter(|(key, (table, _))| computed(key, table))
                    .map(|(key, _)| *key),
            )
            .collect();

        let mut problems = Vec::new();
        let mut candidates: BTreeMap<String, Vec<Plan>> = BTreeMap::new();
        for &key in &keys {
            let shipped = SHIPPED_TABLES.get(key);
            let mut plans = Vec::new();
            if let Some((table, at)) = tables.get(key) {
                match written(key, table, at, shipped).and_then(|plan| checked(key, plan, &keys)) {
                    Ok(plan) => plans.push(plan),
                    Err(why) => problems.push(problem(key, why)),
                }
            }
            let last = match (shipped, tables.get(key)) {
                (Some(table), _) => checked(key, shipped_plan(key, table), &keys),
                (None, Some((table, _))) => Ok(shell(key, table)),
                (None, None) => continue,
            };
            match last {
                Ok(plan) => plans.push(plan),
                Err(why) => problems.push(problem(key, why)),
            }
            candidates.insert(key.to_owned(), plans);
        }

        let order = loop {
            let edges: BTreeMap<&str, BTreeSet<&str>> = candidates
                .iter()
                .map(|(key, plans)| {
                    let reads = plans.iter().flat_map(|plan| &plan.reads);
                    (key.as_str(), reads.map(String::as_str).collect())
                })
                .collect();
            let cycle = match order(&edges) {
                Ok(order) => break order.into_iter().map(str::to_owned).collect::<Vec<_>>(),
                Err(cycle) => cycle.into_iter().map(str::to_owned).collect::<Vec<_>>(),
            };
            let mut dropped = false;
            for key in &cycle[1..] {
                let plans = candidates.get_mut(key).expect("a key of the graph");
                if plans.len() > 1 && plans[0].written {
                    plans.remove(0);
                    problems.push(problem(key, looped(&cycle)));
                    dropped = true;
                }
            }
            assert!(dropped, "the shipped rules read each other in no loop");
        };

        let offline = plugins.is_none();
        let mut registry = plugins
            .unwrap_or_else(|| Registry::builtin([]))
            .with_stored(&stored);
        let mut shipped = Registry::builtin([])
            .with_stored(&stored::defined(BTreeMap::new()).unwrap_or_default());
        let mut fields = Vec::new();
        for key in order {
            let mut compiled = None;
            let plans = candidates.remove(&key).unwrap_or_default();
            let live = plans.iter().flat_map(|plan| &plan.reads).any(|read| {
                fields::plugin_value(read)
                    || registry
                        .get(read)
                        .and_then(fields::Field::computed)
                        .is_some_and(|field| field.live)
            });
            for mut plan in plans {
                if offline && live {
                    plan.rules.clear();
                }
                match compile(&key, plan, &registry) {
                    Ok(field) => {
                        compiled = Some(field);
                        break;
                    }
                    Err(why) => problems.push(problem(&key, why)),
                }
            }
            if compiled.is_none()
                && let Some(table) = SHIPPED_TABLES.get(&key)
                && let Ok(plan) = checked(&key, shipped_plan(&key, table), &keys)
            {
                compiled = compile(&key, plan, &shipped).ok();
            }
            if let Some(mut field) = compiled {
                field.live = live;
                let field = Arc::new(field);
                registry = registry.with_computed([&field]);
                shipped = shipped.with_computed([&field]);
                fields.push(field);
            }
        }
        Self { fields, problems }
    }

    pub fn fields(&self) -> &[Arc<Field>] {
        &self.fields
    }

    pub fn get(&self, key: &str) -> Option<&Field> {
        let field = self.fields.iter().find(|f| f.key.eq_ignore_ascii_case(key));
        field.map(Arc::as_ref)
    }

    pub fn value(&self, key: &str, item: Item, cx: &Context) -> Option<&str> {
        self.get(key)?.value(item, cx)
    }

    pub fn problems(&self) -> &[Problem] {
        &self.problems
    }

    pub fn names_me(&self) -> bool {
        let mut rules = self.fields.iter().flat_map(|field| &field.rules);
        rules.any(|rule| rule.query.names_me())
    }

    pub fn explain(&self, key: &str, item: Item, cx: &Context) -> Option<String> {
        let field = self.get(key)?;
        let mut lines: Vec<String> = Vec::new();
        for problem in self.problems.iter().filter(|p| p.key == field.key) {
            lines.push(format!("{problem}\n"));
        }
        let title = Registry::builtin([])
            .get("title")
            .and_then(|title| title.value(item, cx));
        lines.push(format!(
            "{} {}: {}",
            sentence(noun(item.kind())),
            item.key(),
            title.map(|title| shown(&title)).unwrap_or_default()
        ));
        if let Some(only) = field.only.filter(|&only| only != item.kind()) {
            lines.push(format!("{} is on {}s only.", field.key, noun(only)));
            return Some(lines.join("\n") + "\n");
        }
        let first = field.first(item, cx);
        let key = &field.key;
        lines.push(
            match (field.winner(item, cx), field.read(item, cx), first) {
                (Some(Winner::Hand(id)), _, Some(at)) => format!(
                    "{key} is {}, set by hand. The rules give {}, from rule {}.\n",
                    field.name_of(id),
                    field.name_of(&field.rules[at].then),
                    at + 1
                ),
                (Some(Winner::Hand(id)), _, None) => format!(
                    "{key} is {}, set by hand. No rule matches.\n",
                    field.name_of(id)
                ),
                (_, Some(value), Some(at)) => {
                    let value = match &value {
                        Value::Select(id) => field.name_of(id).to_owned(),
                        value => shown(value),
                    };
                    format!("{key} is {value}, from rule {}.\n", at + 1)
                }
                (_, None, Some(at)) => format!(
                    "{key} has no value: rule {} matches, and {} has none.\n",
                    at + 1,
                    field.rules[at].then
                ),
                (_, _, None) => format!("{key} has no value: no rule matches.\n"),
            },
        );
        let width = field.rules.len().to_string().len();
        let hand = |lines: &mut Vec<String>| {
            let Some(hand) = field.hand_against(item, cx, first) else {
                lines.push(format!("{:width$}  no   {{ manual = true }}", ""));
                lines.push(format!("{:width$}       nothing is set by hand", ""));
                return;
            };
            let kept = hand.kept;
            let live = hand.state == HandState::Live;
            lines.push(format!(
                "{:width$}  {:<3}  {{ manual = true }} → {}",
                "",
                if live { "yes" } else { "no" },
                kept.v.as_str().unwrap_or_default()
            ));
            let state = match hand.state {
                HandState::Live => "",
                HandState::Ended => ", which has passed",
                HandState::Retired => ". The rules give it too, so it is retired",
            };
            lines.push(format!(
                "{:width$}       set by {} at {}, until {}{state}",
                "", kept.by, kept.at, kept.until
            ));
            if let Some(why) = &kept.why {
                lines.push(format!("{:width$}       why: {why}", ""));
            }
        };
        for (at, rule) in field.rules.iter().enumerate() {
            if field.manual.is_some_and(|manual| manual.after == at) {
                hand(&mut lines);
            }
            let failed = rule.terms.iter().find(|term| !term.query.matches(item, cx));
            let matched = if failed.is_some() { "no" } else { "yes" };
            let from = rule.from.as_ref().map(|from| format!("   ({from})"));
            lines.push(format!(
                "{:>width$}  {matched:<3}  {} → {}{}",
                at + 1,
                rule.when,
                rule.then,
                from.unwrap_or_default()
            ));
            if let Some(term) = failed {
                let why = term.why(item, cx);
                lines.push(format!("{:width$}       {} fails: {why}", "", term.text));
            }
        }
        if field
            .manual
            .is_some_and(|manual| manual.after == field.rules.len())
        {
            hand(&mut lines);
        }
        Some(lines.join("\n") + "\n")
    }
}

impl Term {
    fn new(term: &Filter, when: &str, registry: &Registry) -> Result<Self, filter::Error> {
        let mut reads: Vec<fields::Field> = Vec::new();
        for key in term.keys() {
            if let Some(field) = registry.get(&key.name)
                && !reads.iter().any(|read| read.key == field.key)
            {
                reads.push(field.clone());
            }
        }
        Ok(Self {
            text: text(term, when),
            query: Query::compile(term, registry)?,
            reads,
            asks_kind: asks_kind(term),
        })
    }

    fn why(&self, item: Item, cx: &Context) -> String {
        if self.reads.is_empty() {
            return if self.asks_kind {
                format!("it is {}", article(noun(item.kind())))
            } else {
                "nothing matches it".to_owned()
            };
        }
        let said: Vec<String> = self
            .reads
            .iter()
            .map(|field| said(field, item, cx))
            .collect();
        said.join(", ")
    }
}

fn said(field: &fields::Field, item: Item, cx: &Context) -> String {
    match field.value(item, cx) {
        Some(value) => format!("{} is {}", field.key, shown(&value)),
        None => format!("{} has no value", field.key),
    }
}

struct Plan {
    name: String,
    options: Vec<OptionConfig>,
    choices: Vec<Choice>,
    only: Option<Kind>,
    rules: Vec<Planned>,
    /// From the config, rather than the shipped rules alone.
    written: bool,
    reads: BTreeSet<String>,
    manual: Option<Until>,
    people: bool,
}

struct Planned {
    step: Step,
    from: Option<String>,
    place: String,
}

struct Why {
    text: String,
    carets: Option<String>,
}

impl From<String> for Why {
    fn from(text: String) -> Self {
        Self { text, carets: None }
    }
}

impl Why {
    fn at(place: &str, when: &str, error: filter::Error) -> Self {
        let shown = error.show(when);
        Self {
            text: format!("{}: {}", sentence(place), error.message),
            carets: shown.split_once('\n').map(|(_, carets)| carets.to_owned()),
        }
    }
}

/// The name, options and kind of the field `key` that `table` defines, with no rules.
fn shell(key: &str, table: &FieldConfig) -> Plan {
    Plan {
        name: table
            .name
            .clone()
            .unwrap_or_else(|| stored::words(key, true)),
        options: table.options.clone(),
        choices: stored::choices(&table.options).unwrap_or_default(),
        only: table.on.map(stored::On::kind),
        rules: Vec::new(),
        written: false,
        reads: BTreeSet::new(),
        manual: table
            .manual
            .map(|manual| manual.until.unwrap_or(Until::Change)),
        people: table.ty == Some(TypeName::People),
    }
}

fn shipped_plan(key: &str, table: &FieldConfig) -> Plan {
    let mut plan = shell(key, table);
    plan.rules = shipped_rules(table);
    plan
}

fn shipped_rules(table: &FieldConfig) -> Vec<Planned> {
    let rules = table.rules.iter().flatten().enumerate();
    rules
        .map(|(at, step)| Planned {
            step: step.clone(),
            from: None,
            place: format!("rule {} of the shipped rules", at + 1),
        })
        .collect()
}

/// The shipped table of a field with what `table` changes in it: its `on`, `name` and
/// `description`, and its options. An option of `table` adds to the shipped ones, or changes
/// what it gives of the shipped one with its id.
fn over(shipped: &FieldConfig, table: &FieldConfig) -> FieldConfig {
    let mut options = shipped.options.clone();
    for own in &table.options {
        match options.iter_mut().find(|option| option.id == own.id) {
            Some(option) => {
                let given = |own: &Option<String>, shipped: &mut Option<String>| {
                    if own.is_some() {
                        shipped.clone_from(own);
                    }
                };
                given(&own.name, &mut option.name);
                given(&own.color, &mut option.color);
                given(&own.same_as, &mut option.same_as);
                given(&own.short, &mut option.short);
                given(&own.meaning, &mut option.meaning);
                option.key = own.key.or(option.key);
            }
            None => options.push(own.clone()),
        }
    }
    FieldConfig {
        on: table.on.or(shipped.on),
        name: table.name.clone().or_else(|| shipped.name.clone()),
        description: table
            .description
            .clone()
            .or_else(|| shipped.description.clone()),
        options,
        ..shipped.clone()
    }
}

fn written(
    key: &str,
    table: &FieldConfig,
    at: &str,
    shipped: Option<&FieldConfig>,
) -> Result<Plan, Why> {
    let mut plan = match shipped {
        Some(shipped) => shell(key, &over(shipped, table)),
        None => shell(key, table),
    };
    plan.written = true;
    let base = match (&table.rules, shipped) {
        (Some(rules), _) => rules
            .iter()
            .enumerate()
            .map(|(n, step)| {
                let from = format!("rule {} of {at}", n + 1);
                Planned {
                    step: step.clone(),
                    from: Some(from.clone()),
                    place: from,
                }
            })
            .collect(),
        (None, Some(shipped)) => shipped_rules(shipped),
        (None, None) => Vec::new(),
    };
    let mut placed = vec![false; table.extra.len()];
    for planned in base {
        for (n, extra) in table.extra.iter().enumerate() {
            let gives = matches!(&planned.step, Step::Rule(rule) if rule.then == extra.before);
            if !placed[n] && gives {
                placed[n] = true;
                let from = format!("extra rule {} of {at}", n + 1);
                plan.rules.push(Planned {
                    step: Step::Rule(Rule {
                        when: extra.when.clone(),
                        then: extra.then.clone(),
                    }),
                    from: Some(from.clone()),
                    place: from,
                });
            }
        }
        plan.rules.push(planned);
    }
    if let Some(n) = placed.iter().position(|&placed| !placed) {
        return Err(format!(
            "Extra rule {} of {at}: no rule gives {}, so it has nothing to go before.",
            n + 1,
            table.extra[n].before
        )
        .into());
    }
    Ok(plan)
}

fn checked(key: &str, mut plan: Plan, keys: &BTreeSet<&str>) -> Result<Plan, Why> {
    let mut steps = 0;
    for planned in &plan.rules {
        let place = sentence(&planned.place);
        let Step::Rule(Rule { when, then }) = &planned.step else {
            steps += 1;
            if plan.manual.is_none() {
                return Err(format!(
                    "{place}: {{ manual = true }} is where a value set by hand goes, and {key} \
                     has no `manual` setting to take one."
                )
                .into());
            }
            if steps > 1 {
                return Err(format!(
                    "{place}: a second {{ manual = true }}. A value set by hand has one place."
                )
                .into());
            }
            continue;
        };
        if plan.people {
            let copied = key_of(then).field().to_ascii_lowercase();
            if keys.contains(copied.as_str()) || fields::plugin_value(&copied) {
                plan.reads.insert(copied);
            }
        } else if !plan.choices.iter().any(|choice| choice.id == *then) {
            let ids: Vec<&str> = plan.choices.iter().map(|c| c.id.as_str()).collect();
            return Err(format!(
                "{}: then = \"{then}\" is not an option of {key}. Its options are {}.",
                sentence(&planned.place),
                ids.join(", ")
            )
            .into());
        }
        let filter = filter::parse(when).map_err(|e| Why::at(&planned.place, when, e))?;
        for read in filter.keys() {
            let name = read.field().to_ascii_lowercase();
            if name == "manual" {
                return Err(format!(
                    "{place}: rules cannot read manual, which says whether a value set by hand \
                     goes over them."
                )
                .into());
            }
            if keys.contains(name.as_str()) || fields::plugin_value(&name) {
                plan.reads.insert(name);
            }
        }
    }
    Ok(plan)
}

fn compile(key: &str, plan: Plan, registry: &Registry) -> Result<Field, Why> {
    let mut rules = Vec::new();
    let mut after = 0;
    for Planned { step, from, place } in plan.rules {
        let Step::Rule(rule) = step else {
            after = rules.len();
            continue;
        };
        let when = rule.when.as_str();
        let fail = |e: filter::Error| Why::at(&place, when, e);
        let terms = match filter::parse(when).map_err(fail)? {
            Filter::And(terms) => terms,
            other => vec![other],
        };
        if let Some((span, message)) = terms.iter().find_map(|t| unreadable(t, registry)) {
            return Err(fail(filter::Error { span, message }));
        }
        let query = Query::compile(&Filter::And(terms.clone()), registry).map_err(fail)?;
        let terms = terms
            .iter()
            .map(|term| Term::new(term, when, registry))
            .collect::<Result<_, _>>()
            .map_err(fail)?;
        let copies = if plan.people {
            Some(people(&rule.then, &place, registry)?)
        } else {
            None
        };
        rules.push(Compiled {
            when: rule.when.clone(),
            then: rule.then,
            from,
            query,
            terms,
            copies,
        });
    }
    Ok(Field {
        key: key.to_owned(),
        live: false,
        name: plan.name,
        options: plan.options,
        choices: plan.choices,
        only: plan.only,
        rules,
        manual: plan.manual.map(|until| Manual { after, until }),
        people: plan.people,
    })
}

/// The people field `then` names, as in `pr.author`, and the kind of part it is on.
fn people(
    then: &str,
    place: &str,
    registry: &Registry,
) -> Result<(Option<Part>, fields::Field), Why> {
    let (part, name) = match key_of(then).part() {
        Some((part, Some(field))) => (Some(part), field.name),
        _ => (None, then.to_owned()),
    };
    match registry.get(&name) {
        Some(field) if field.ty == Type::People => Ok((part, field.clone())),
        _ => {
            let people = registry.fields().iter().filter(|f| f.ty == Type::People);
            let keys: Vec<&str> = people.map(|field| field.key.as_str()).collect();
            Err(format!(
                "{}: then = \"{then}\" is not a people field, which it would copy. The people \
                 fields are {}.",
                sentence(place),
                keys.join(", ")
            )
            .into())
        }
    }
}

/// The people the parts of kind `part` of `item` have in `field`, once each, or those
/// `item` has when `part` is `None`.
fn copy(part: Option<Part>, field: &fields::Field, item: Item, cx: &Context) -> Option<Value> {
    let Some(part) = part else {
        return field.value(item, cx);
    };
    let mut people: Vec<String> = Vec::new();
    for part in item.parts(part) {
        if let Some(Value::People(logins)) = field.value(part, cx) {
            for login in logins {
                if !people.contains(&login) {
                    people.push(login);
                }
            }
        }
    }
    (!people.is_empty()).then_some(Value::People(people))
}

fn key_of(name: &str) -> Key {
    Key {
        name: name.to_owned(),
        span: 0..name.len(),
    }
}

fn json(value: &Value) -> serde_json::Value {
    match value {
        Value::Text(text) | Value::Select(text) => text.as_str().into(),
        Value::People(list) | Value::Tags(list) => list.clone().into(),
        Value::Number(number) => (*number).into(),
        Value::Time(at) => at.to_string().into(),
        Value::YesNo(yes) => (*yes).into(),
        Value::Refs(numbers) => numbers.clone().into(),
    }
}

fn unreadable(filter: &Filter, registry: &Registry) -> Option<(Range<usize>, String)> {
    match filter {
        Filter::And(filters) | Filter::Or(filters) => filters
            .iter()
            .find_map(|filter| unreadable(filter, registry)),
        Filter::Not(inner) | Filter::Every(inner) => unreadable(inner, registry),
        Filter::Cond(cond) => {
            let key = match &cond.test {
                Test::Unread(_) => {
                    return Some((cond.span.clone(), format!("is:unread {INBOX}.")));
                }
                Test::Field(key, _) | Test::Has(key) | Test::Yes(key) => key,
                _ => return None,
            };
            let mut name = key.field();
            name.make_ascii_lowercase();
            if name.starts_with("plugin.") && !fields::plugin_value(&name) {
                let message = format!(
                    "Rules cannot read {}, because gh-tui list runs no plugins.",
                    key.name
                );
                return Some((key.span.clone(), message));
            }
            let field = registry.get(&name)?;
            let read = field.key.as_str();
            FROM_INBOX
                .contains(&read)
                .then(|| (key.span.clone(), format!("{read} {INBOX}.")))
        }
    }
}

/// The keys of `edges` with each after the keys it reads, or a loop, as the keys along it
/// with the first again at the end.
fn order<'k>(edges: &BTreeMap<&'k str, BTreeSet<&'k str>>) -> Result<Vec<&'k str>, Vec<&'k str>> {
    fn visit<'k>(
        key: &'k str,
        edges: &BTreeMap<&'k str, BTreeSet<&'k str>>,
        done: &mut BTreeSet<&'k str>,
        path: &mut Vec<&'k str>,
        order: &mut Vec<&'k str>,
    ) -> Result<(), Vec<&'k str>> {
        if done.contains(key) {
            return Ok(());
        }
        if let Some(start) = path.iter().position(|&on| on == key) {
            let mut cycle = path[start..].to_vec();
            cycle.push(key);
            return Err(cycle);
        }
        path.push(key);
        for &read in edges.get(key).into_iter().flatten() {
            if edges.contains_key(read) {
                visit(read, edges, done, path, order)?;
            }
        }
        path.pop();
        done.insert(key);
        order.push(key);
        Ok(())
    }
    let mut done = BTreeSet::new();
    let mut order = Vec::new();
    for &key in edges.keys() {
        visit(key, edges, &mut done, &mut Vec::new(), &mut order)?;
    }
    Ok(order)
}

fn looped(cycle: &[String]) -> Why {
    if let [only, _] = cycle {
        return format!("Its rules read {only} itself.").into();
    }
    let names = &cycle[..cycle.len() - 1];
    let list = match names {
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        [] => String::new(),
    };
    format!(
        "The rules of {list} read each other: {}.",
        cycle.join(" → ")
    )
    .into()
}

fn problem(key: &str, why: Why) -> Problem {
    let falls_to = if ships(key) {
        "uses the shipped rules"
    } else {
        "has no value"
    };
    Problem {
        key: key.to_owned(),
        text: format!("{key} {falls_to}. {}", why.text),
        carets: why.carets,
    }
}

pub fn conditions(when: &str) -> Vec<String> {
    match filter::parse(when) {
        Ok(Filter::And(terms)) => terms.iter().map(|term| text(term, when)).collect(),
        Ok(other) => vec![text(&other, when)],
        Err(_) => Vec::new(),
    }
}

fn text(term: &Filter, when: &str) -> String {
    fn first(filter: &Filter) -> Range<usize> {
        match filter {
            Filter::And(filters) | Filter::Or(filters) => filters.first().map_or(0..0, first),
            Filter::Not(inner) | Filter::Every(inner) => first(inner),
            Filter::Cond(cond) => cond.span.clone(),
        }
    }
    let span = first(term);
    let start = if when[..span.start].ends_with('-') {
        span.start - 1
    } else {
        span.start
    };
    when[start..span.end].to_owned()
}

fn asks_kind(filter: &Filter) -> bool {
    match filter {
        Filter::And(filters) | Filter::Or(filters) => filters.iter().any(asks_kind),
        Filter::Not(inner) | Filter::Every(inner) => asks_kind(inner),
        Filter::Cond(cond) => matches!(cond.test, Test::Kind(_)),
    }
}

fn shown(value: &Value) -> String {
    match value {
        Value::Text(text) | Value::Select(text) => text.clone(),
        Value::People(list) | Value::Tags(list) => list.join(", "),
        Value::Number(number) => number.to_string(),
        Value::Time(at) => at.to_string(),
        Value::YesNo(yes) => if *yes { "yes" } else { "no" }.to_owned(),
        Value::Refs(numbers) => {
            let refs: Vec<String> = numbers.iter().map(|n| format!("#{n}")).collect();
            refs.join(", ")
        }
    }
}

fn noun(kind: Kind) -> &'static str {
    match kind {
        Kind::Pr => "pull request",
        Kind::Issue => "issue",
        Kind::Unit => "unit",
    }
}

fn article(noun: &str) -> String {
    let an = noun.starts_with(['a', 'e', 'i', 'o', 'u']);
    format!("{} {noun}", if an { "an" } else { "a" })
}

fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;

    use super::*;
    use crate::fields::Type;
    use crate::records::Records;
    use crate::rules::{self, RepoRules};

    fn now() -> Timestamp {
        "2026-12-08T09:00:00Z".parse().unwrap()
    }

    fn context(records: &Records) -> Context<'_> {
        Context {
            viewer: "me",
            now: now(),
            records,
            marks: Vec::new(),
        }
    }

    fn config(text: &str) -> Config {
        toml::from_str(text).unwrap_or_else(|e| panic!("{e}"))
    }

    fn rows(rules: &RepoRules) -> (Vec<rules::Row>, Vec<rules::IssueRow>) {
        let pages = include_str!("../tests/fixtures/rocket.json");
        let snapshot = crate::github::parse("acme/rocket", pages, now()).unwrap();
        let every = RepoRules {
            include_drafts: true,
            ..rules.clone()
        };
        let pages = include_str!("../tests/fixtures/issues.json");
        let issues = crate::github::parse_issues("acme/rocket", pages, now()).unwrap();
        (
            rules::rows(&snapshot, &every),
            rules::issue_rows(&issues, now(), 30),
        )
    }

    /// Each fixture item's status in `repo`, by kind and number: the two fixtures share a
    /// number.
    fn statuses(config: &Config, repo: &str) -> BTreeMap<(&'static str, u64), String> {
        let rules = config.rules(repo);
        let (prs, issues) = rows(&rules);
        let records = Records::default();
        let cx = context(&records);
        let status = |item| {
            let status = rules.computed.value("status", item, &cx);
            status.unwrap_or_default().to_owned()
        };
        let prs = prs
            .iter()
            .map(|row| (("pr", row.pr.number), status(Item::Pr(row))));
        let issues = issues
            .iter()
            .map(|row| (("issue", row.issue.number), status(Item::Issue(row))));
        prs.chain(issues).collect()
    }

    fn changed(config: &Config, repo: &str) -> Vec<String> {
        let before = statuses(&Config::default(), repo);
        let after = statuses(config, repo);
        before
            .iter()
            .filter(|(item, status)| after[*item] != **status)
            .map(|((kind, number), status)| {
                format!("{kind} {number}: {status} → {}", after[&(*kind, *number)])
            })
            .collect()
    }

    fn texts(computed: &Computed) -> Vec<&str> {
        let mut texts: Vec<&str> = computed
            .problems()
            .iter()
            .map(|p| p.text.as_str())
            .collect();
        texts.sort();
        texts
    }

    fn shipped(computed: &Computed) -> bool {
        let status = computed.get("status").unwrap();
        status.rules.len() == 12 && status.rules.iter().all(|rule| rule.from.is_none())
    }

    #[test]
    fn the_shipped_status_has_eleven_options_and_no_problem() {
        let shipped = Computed::default();
        assert_eq!(shipped.problems(), []);
        let status = shipped.get("status").unwrap();
        let options: Vec<(&str, &str)> = status
            .choices
            .iter()
            .map(|choice| (choice.id.as_str(), choice.name.as_str()))
            .collect();
        assert_eq!(
            options,
            [
                ("not_reviewed", "Not Reviewed"),
                ("review_requested", "Review Requested"),
                ("changes_requested", "Changes Requested"),
                ("author_responded", "Author Responded"),
                ("review_addressed", "Review Addressed"),
                ("reviewed", "Reviewed"),
                ("new", "New"),
                ("assigned", "Assigned"),
                ("answered", "Answered"),
                ("needs_reply", "Needs Reply"),
                ("fix_open", "Fix Open"),
            ]
        );
        assert_eq!(
            Registry::new([]).get("status").unwrap().ty,
            Type::Select(status.choices.clone()),
            "the status field has the same options"
        );
        for option in &status.options {
            assert!(option.meaning.is_some(), "{} means something", option.id);
            let on_pr = status.gives(&option.id, Kind::Pr);
            assert_ne!(
                on_pr,
                status.gives(&option.id, Kind::Issue),
                "{}",
                option.id
            );
            let Some(same) = &option.same_as else {
                assert!(on_pr, "{} is a pull request status", option.id);
                continue;
            };
            let pr = status.option(same).unwrap();
            assert!(status.gives(same, Kind::Pr) && !on_pr, "{}", option.id);
            assert_eq!(
                (option.key, &option.color),
                (pr.key, &pr.color),
                "{} borrows the key and color of {}",
                option.id,
                pr.id
            );
        }
    }

    #[test]
    fn the_documented_status_tables_match_the_shipped_rules() {
        let fields = include_str!("../docs/fields.md");
        let rows: Vec<(&str, &str, &str)> = fields
            .lines()
            .skip_while(|line| *line != "### Statuses")
            .take_while(|line| !line.starts_with("## "))
            .filter_map(|line| {
                let cells = line.strip_prefix("| ")?.strip_suffix(" |")?;
                let [name, rule, meaning] = cells.split(" | ").collect::<Vec<_>>()[..] else {
                    return None;
                };
                let rule = rule.strip_prefix('`')?.strip_suffix('`')?;
                Some((name, rule, meaning))
            })
            .collect();
        let shipped = Computed::default();
        let status = shipped.get("status").unwrap();
        let wanted: Vec<(&str, &str, &str)> = status
            .rules
            .iter()
            .map(|rule| {
                let option = status.option(&rule.then).unwrap();
                let meaning = option.meaning.as_deref().unwrap();
                (status.name_of(&rule.then), rule.when.as_str(), meaning)
            })
            .collect();
        assert_eq!(rows, wanted);
    }

    #[test]
    fn options_of_your_own_add_to_the_shipped_ones_or_change_them() {
        let config = config(
            r#"
            [field.status]
            options = [
              { id = "blocked", name = "Blocked", color = "red", key = 7,
                meaning = "A label says it waits on something else." },
              { id = "reviewed", color = "teal" },
            ]

            [[field.status.extra]]
            before = "review_requested"
            when = "is:pr label:telemetry"
            then = "blocked"
            "#,
        );
        let computed = config.rules("acme/rocket").computed;
        assert_eq!(computed.problems(), []);
        let status = computed.get("status").unwrap();
        assert_eq!(status.options.len(), 12, "the shipped eleven and one more");
        assert_eq!(status.name_of("blocked"), "Blocked");
        assert!(status.gives("blocked", Kind::Pr) && !status.gives("blocked", Kind::Issue));
        let reviewed = status.option("reviewed").unwrap();
        assert_eq!(
            (
                reviewed.name.as_deref(),
                reviewed.color.as_deref(),
                reviewed.key
            ),
            (Some("Reviewed"), Some("teal"), Some(6)),
            "only the color changes"
        );
        assert_eq!(
            changed(&config, "acme/rocket"),
            ["pr 102: review_requested → blocked"]
        );
        let registry = Registry::new([]).with_computed(computed.fields());
        let Type::Select(options) = &registry.get("status").unwrap().ty else {
            panic!("status is a select field");
        };
        assert!(options.iter().any(|option| option.id == "blocked"));
        let Type::Select(was) = &registry.get("was").unwrap().ty else {
            panic!("was is a select field");
        };
        assert_eq!(was, options, "was holds a status");
        assert!(Query::new("is:pr status:blocked,reviewed -was:blocked", &registry).is_ok());

        let wrong = |text: &str| match toml::from_str::<Config>(text) {
            Ok(_) => panic!("{text} loaded"),
            Err(e) => e.message().to_owned(),
        };
        let error = wrong("[field.status]\noptions = [{ id = \"held\", same_as = \"done\" }]");
        assert!(error.contains("`held` is the same as `done`"), "{error}");
        let error = wrong("[field.status]\noptions = [{ id = \"held\", color = \"grene\" }]");
        assert!(
            error.contains("the color `grene`, which is not one of"),
            "{error}"
        );
        let same = "[field.status]\noptions = [{ id = \"held\", same_as = \"reviewed\" }]";
        assert!(
            toml::from_str::<Config>(same).is_ok(),
            "the same as a shipped one"
        );
    }

    #[test]
    fn extra_rules_go_before_the_first_rule_that_gives_their_before() {
        let config = config(
            r#"
            [[field.status.extra]]
            before = "review_requested"
            when = "is:pr label:telemetry"
            then = "changes_requested"

            [[field.status.extra]]
            before = "needs_reply"
            when = "is:issue label:schedule"
            then = "answered"

            [[field.status.extra]]
            before = "review_requested"
            when = "is:pr label:blocked"
            then = "changes_requested"
            "#,
        );
        let computed = config.rules("acme/rocket").computed;
        assert_eq!(computed.problems(), []);
        let status = computed.get("status").unwrap();
        let extra: Vec<(usize, &str)> = status
            .rules
            .iter()
            .enumerate()
            .filter_map(|(at, rule)| Some((at + 1, rule.from.as_deref()?)))
            .collect();
        assert_eq!(
            extra,
            [
                (5, "extra rule 1 of [field.status]"),
                (6, "extra rule 3 of [field.status]"),
                (11, "extra rule 2 of [field.status]"),
            ]
        );
        assert_eq!(status.rules.len(), 15, "the shipped rules stay");
        assert_eq!(
            changed(&config, "acme/rocket"),
            [
                "issue 72: needs_reply → answered",
                "issue 100: new → answered",
                "pr 102: review_requested → changes_requested",
            ]
        );
    }

    #[test]
    fn a_repositorys_table_replaces_the_rules_there_and_only_there() {
        let config = config(
            r#"
            [[field.status.extra]]
            before = "review_requested"
            when = "is:pr label:telemetry"
            then = "changes_requested"

            [repo."Acme/Rocket".field.status]
            rules = [
              { when = "is:pr has:requested",    then = "review_requested" },
              { when = "is:pr",                  then = "not_reviewed" },
              { when = "is:issue has:assignees", then = "assigned" },
              { when = "is:issue",               then = "new" },
            ]

            [[repo."Acme/Rocket".field.status.extra]]
            before = "new"
            when = "is:issue label:bug"
            then = "needs_reply"
            "#,
        );
        let rocket = config.rules("acme/rocket").computed;
        assert_eq!(rocket.problems(), []);
        let table = "[repo.\"Acme/Rocket\".field.status]";
        let rules: Vec<(&str, String)> = rocket
            .get("status")
            .unwrap()
            .rules
            .iter()
            .map(|rule| (rule.when.as_str(), rule.from.clone().unwrap()))
            .collect();
        assert_eq!(
            rules,
            [
                ("is:pr has:requested", format!("rule 1 of {table}")),
                ("is:pr", format!("rule 2 of {table}")),
                ("is:issue has:assignees", format!("rule 3 of {table}")),
                ("is:issue label:bug", format!("extra rule 1 of {table}")),
                ("is:issue", format!("rule 4 of {table}")),
            ],
            "and not the extra rule of [field.status]"
        );
        let rocket = statuses(&config, "acme/rocket");
        let at = |kind, number| rocket[&(kind, number)].as_str();
        assert_eq!(at("pr", 105), "not_reviewed", "no rule reads the decision");
        assert_eq!(at("pr", 102), "review_requested");
        assert_eq!(at("issue", 72), "needs_reply");
        assert_eq!(at("issue", 88), "assigned", "no rule reads fixes");
        assert_eq!(at("issue", 63), "new");

        let other = config.rules("acme/other").computed;
        let status = other.get("status").unwrap();
        assert_eq!(status.rules.len(), 13);
        assert_eq!(
            status.rules[4].from.as_deref(),
            Some("extra rule 1 of [field.status]")
        );
    }

    #[test]
    fn a_field_is_worked_out_after_the_fields_its_rules_read() {
        let config = config(
            r#"
            [field.alert]
            options = ["yes"]
            rules = [{ when = "move:author label:telemetry,bug", then = "yes" }]

            [field.move]
            options = ["author", "reviewers"]
            rules = [
              { when = "status:changes_requested,answered", then = "author" },
              { when = "status:review_requested,author_responded,needs_reply", then = "reviewers" },
            ]

            [field.held]
            on = "pr"
            options = ["yes"]
            rules = [{ when = "label:telemetry", then = "yes" }]

            [[field.status.extra]]
            before = "review_requested"
            when = "is:pr held:yes"
            then = "changes_requested"

            [view.alerts]
            filter = "alert:yes"
            columns = ["number", "title", "move"]
            tiles = "move"
            "#,
        );
        crate::views::check(&config).unwrap_or_else(|e| panic!("{e:?}"));
        let rules = config.rules("acme/rocket");
        assert_eq!(rules.computed.problems(), []);
        let keys: Vec<&str> = rules
            .computed
            .fields()
            .iter()
            .map(|field| field.key.as_str())
            .collect();
        assert_eq!(keys, ["held", "status", "move", "alert", "stage", "next"]);

        let (prs, issues) = rows(&rules);
        let registry = Registry::new([]).with_computed(rules.computed.fields());
        let records = Records::default();
        let cx = context(&records);
        let passing = |query: &str| -> Vec<u64> {
            let query = Query::new(query, &registry).unwrap();
            let items = prs
                .iter()
                .map(Item::Pr)
                .chain(issues.iter().map(Item::Issue));
            items
                .filter(|&item| query.matches(item, &cx))
                .map(|item| item.number().unwrap())
                .collect()
        };
        assert_eq!(passing("held:yes"), [102]);
        assert_eq!(
            passing("alert:yes"),
            [102, 85],
            "#102 is held, so the author moves"
        );
        assert_eq!(passing("is:issue move:reviewers"), [72, 97]);
        assert_eq!(
            passing("held:yes is:issue"),
            [0; 0],
            "held is on pull requests"
        );
    }

    #[test]
    fn rules_that_read_each_other_are_a_loop_and_give_way() {
        let config = config(
            r#"
            [field.held]
            options = ["yes"]
            rules = [{ when = "status:reviewed", then = "yes" }]

            [[field.status.extra]]
            before = "review_requested"
            when = "is:pr held:yes"
            then = "changes_requested"

            [field.again]
            options = ["yes"]
            rules = [{ when = "-again:yes", then = "yes" }]
            "#,
        );
        let computed = config.rules("acme/rocket").computed;
        let loop_of_two = "The rules of held and status read each other: held → status → held.";
        assert_eq!(
            texts(&computed),
            [
                "again has no value. Its rules read again itself.".to_owned(),
                format!("held has no value. {loop_of_two}"),
                format!("status uses the shipped rules. {loop_of_two}"),
            ]
        );
        assert!(shipped(&computed));
        assert!(computed.get("held").unwrap().rules.is_empty());
        assert!(changed(&config, "acme/rocket").is_empty());
    }

    #[test]
    fn broken_rules_give_way_to_the_shipped_ones_and_say_why() {
        let extra = |when: &str, then: &str| {
            format!(
                "[[field.status.extra]]\nbefore = \"review_requested\"\nwhen = '{when}'\n\
                 then = \"{then}\""
            )
        };
        let shipped_rules = "status uses the shipped rules. Extra rule 1 of [field.status]: ";
        let inbox = "comes from the inbox, which follows the values that rules give, so rules \
                     cannot read it.";
        let cases = [
            (
                extra("is:pr efort:>3", "changes_requested"),
                format!("{shipped_rules}efort is not a field. The fields are number, kind,"),
            ),
            (
                extra("is:pr title:\"x", "changes_requested"),
                format!("{shipped_rules}The quote is never closed."),
            ),
            (
                extra("is:pr", "blocked"),
                format!(
                    "{shipped_rules}then = \"blocked\" is not an option of status. Its options \
                     are not_reviewed, review_requested,"
                ),
            ),
            (
                extra("is:pr -was:reviewed", "changes_requested"),
                format!("{shipped_rules}was {inbox}"),
            ),
            (
                extra("is:pr has:changed", "changes_requested"),
                format!("{shipped_rules}changed {inbox}"),
            ),
            (
                extra("is:pr is:unread", "changes_requested"),
                format!("{shipped_rules}is:unread {inbox}"),
            ),
            (
                extra("is:pr has:plugin.ci", "changes_requested"),
                format!(
                    "{shipped_rules}Rules cannot read plugin.ci, because gh-tui list runs no \
                     plugins."
                ),
            ),
            (
                extra("is:pr manual:yes", "changes_requested"),
                format!(
                    "{shipped_rules}rules cannot read manual, which says whether a value set by \
                     hand goes over them."
                ),
            ),
            (
                "[field.status]\nrules = [{ manual = true }, { manual = true }, \
                 { when = \"is:pr\", then = \"not_reviewed\" }, \
                 { when = \"is:issue\", then = \"new\" }]"
                    .to_owned(),
                "status uses the shipped rules. Rule 2 of [field.status]: a second \
                 { manual = true }. A value set by hand has one place."
                    .to_owned(),
            ),
            (
                "[[field.status.extra]]\nbefore = \"need_reply\"\nwhen = \"is:issue\"\n\
                 then = \"answered\""
                    .to_owned(),
                format!("{shipped_rules}no rule gives need_reply, so it has nothing to go before."),
            ),
        ];
        for (text, wanted) in cases {
            let config = config(&text);
            let computed = config.rules("acme/rocket").computed;
            let problems = texts(&computed);
            assert!(
                problems.len() == 1 && problems[0].starts_with(&wanted),
                "{text}\n{problems:#?}"
            );
            assert!(shipped(&computed), "{text}");
            assert!(changed(&config, "acme/rocket").is_empty(), "{text}");
        }

        let config = config(&extra("is:pr efort:>3", "changes_requested"));
        let computed = config.rules("acme/rocket").computed;
        let problem = &computed.problems()[0];
        assert_eq!(
            problem.carets.as_deref(),
            Some("  is:pr efort:>3\n        ^^^^^"),
            "carets under the part that is wrong"
        );
    }

    #[test]
    fn an_addressed_of_yours_the_shipped_rules_cannot_read_leaves_them_reading_gh_tuis() {
        let config = config(
            r#"
            [field.addressed]
            on = "pr"
            options = ["done", "not_yet"]
            "#,
        );
        let computed = config.rules("acme/rocket").computed;
        let problems = texts(&computed);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].starts_with("status uses the shipped rules. Rule 2 of the shipped rules:"),
            "{problems:?}"
        );
        assert!(shipped(&computed));
        assert!(changed(&config, "acme/rocket").is_empty());
    }

    #[test]
    fn a_broken_field_of_your_own_has_no_value_but_stays_a_field() {
        let config = config(
            r#"
            [field.ball]
            options = ["author"]
            rules = [{ when = "is:pr efort:3", then = "author" }]

            [view.balls]
            filter = "ball:author"
            "#,
        );
        crate::views::check(&config).unwrap_or_else(|e| panic!("{e:?}"));
        let computed = config.rules("acme/rocket").computed;
        let problems = texts(&computed);
        assert!(
            problems[0].starts_with("ball has no value. Rule 1 of [field.ball]: efort is not"),
            "{problems:?}"
        );
        assert!(computed.get("ball").unwrap().rules.is_empty());
    }

    #[test]
    fn a_table_with_rules_that_can_never_work_stops_the_config() {
        let error = |text: &str| -> String {
            match toml::from_str::<Config>(text) {
                Ok(_) => panic!("{text} loaded"),
                Err(e) => e.message().to_owned(),
            }
        };
        let cases = [
            (
                "[field.status]\ntype = \"select\"",
                "field `status`: `type` is for a field you set, and rules work out this one",
            ),
            (
                "[field.x]\noptions = [\"a\"]\nextra = [{ before = \"a\", when = \"\", then = \"a\" }]",
                "field `x`: `extra` adds to the rules gh-tui ships, and it ships none for `x`",
            ),
            (
                "[field.x]\nrules = []",
                "field `x`: a field worked out by rules needs `options`",
            ),
            (
                "[field.x]\noptions = [\"a\"]\nrules = []\nuntil = \"never\"",
                "field `x`: `until` is for a field you set",
            ),
            (
                "[field.draft]\noptions = [\"a\"]\nrules = []",
                "field `draft`: gh-tui has a field `draft` already",
            ),
            (
                "[[field.status.extra]]\nwhen = \"is:pr\"\nthen = \"reviewed\"",
                "missing field `before`",
            ),
            (
                "[repo.\"a/b\".field.status]\nuntil = \"never\"",
                "field `status`: `until` is for a field you set",
            ),
            (
                "[field.status]\nmanual = { until = \"never\" }",
                "field `status`: `manual`: status keeps the `manual` gh-tui ships",
            ),
            (
                "[field.x]\noptions = [\"a\"]\nrules = [{ manual = true, when = \"is:pr\" }]",
                "{ manual = true } is a step of its own, with no `when` or `then`",
            ),
            (
                "[field.x]\noptions = [\"a\"]\nrules = [{ manual = false }]",
                "`manual = false` is no step: leave it out",
            ),
            (
                "[field.x]\noptions = [\"a\"]\nmanual = { until = \"push\" }\nrules = []",
                "field `x`: `manual`: an issue has no commits",
            ),
            (
                "[field.x]\non = \"unit\"\noptions = [\"a\"]\nmanual = {}\nrules = []",
                "field `x`: `manual`: a unit keeps no values of its own",
            ),
            (
                "[field.x]\ntype = \"people\"\nmanual = {}\nrules = []",
                "field `x`: `manual`: a value set by hand is one of the options",
            ),
            (
                "[field.x]\ntype = \"people\"\noptions = [\"a\"]\nrules = []",
                "field `x`: a people field has no `options`",
            ),
            (
                "[field.x]\ntype = \"number\"\nrules = []",
                "field `x`: rules give one of the field's `options`, or people",
            ),
        ];
        for (text, wanted) in cases {
            let error = error(text);
            assert!(error.contains(wanted), "{text}: {error}");
        }
        let fine = "[field.x]\non = \"pr\"\noptions = [\"a\"]\nmanual = { until = \"rules\" }\n\
                    rules = [{ when = \"is:pr\", then = \"a\" }, { manual = true }]";
        assert!(toml::from_str::<Config>(fine).is_ok());
    }

    #[test]
    fn explain_says_which_rule_gave_the_value_and_where_each_other_failed() {
        let config = config(
            r#"
            [[field.status.extra]]
            before = "review_requested"
            when = "is:pr label:telemetry -is:draft"
            then = "changes_requested"
            "#,
        );
        let rules = config.rules("acme/rocket");
        let (prs, issues) = rows(&rules);
        let pr = prs.iter().find(|row| row.pr.number == 102).unwrap();
        let records = Records::default();
        let cx = context(&records);
        let explained = rules.computed.explain("status", Item::Pr(pr), &cx);
        assert_eq!(
            explained.unwrap(),
            format!(
                "Pull request #102: {}
status is Changes Requested, from rule 5.

    no   {{ manual = true }}
         nothing is set by hand
 1  no   is:pr decision:changes_requested addressed:yes → review_addressed
         decision:changes_requested fails: decision has no value
 2  no   is:pr decision:changes_requested addressed:partly,no → changes_requested
         decision:changes_requested fails: decision has no value
 3  no   is:pr decision:changes_requested responded:yes → author_responded
         decision:changes_requested fails: decision has no value
 4  no   is:pr decision:changes_requested → changes_requested
         decision:changes_requested fails: decision has no value
 5  yes  is:pr label:telemetry -is:draft → changes_requested   (extra rule 1 of [field.status])
 6  yes  is:pr has:requested → review_requested
 7  no   is:pr has:reviewed_by → reviewed
         has:reviewed_by fails: reviewed_by has no value
 8  yes  is:pr → not_reviewed
 9  no   is:issue has:fixes → fix_open
         is:issue fails: it is a pull request
10  no   is:issue last_word:outside team_commented:yes → needs_reply
         is:issue fails: it is a pull request
11  no   is:issue has:assignees → assigned
         is:issue fails: it is a pull request
12  no   is:issue team_commented:yes → answered
         is:issue fails: it is a pull request
13  no   is:issue → new
         is:issue fails: it is a pull request
",
                pr.pr.title
            )
        );
        let issue = issues.iter().find(|row| row.issue.number == 81).unwrap();
        let explained = rules
            .computed
            .explain("STATUS", Item::Issue(issue), &cx)
            .unwrap();
        let lines: Vec<&str> = explained.lines().collect();
        assert_eq!(lines[1], "status is Assigned, from rule 11.");
        assert_eq!(
            lines[5],
            " 1  no   is:pr decision:changes_requested addressed:yes → review_addressed"
        );
        assert_eq!(lines[6], "         is:pr fails: it is an issue");
        assert!(explained.contains("10  no   is:issue last_word:outside team_commented:yes → needs_reply\n         last_word:outside fails: last_word is team\n"), "{explained}");
        assert_eq!(
            rules.computed.explain("effort", Item::Issue(issue), &cx),
            None
        );

        let broken = self::config(
            "[[field.status.extra]]\nbefore = \"new\"\nwhen = \"x:1\"\nthen = \"new\"",
        );
        let rules = broken.rules("acme/rocket");
        let explained = rules
            .computed
            .explain("status", Item::Issue(issue), &cx)
            .unwrap();
        assert!(
            explained.starts_with(
                "status uses the shipped rules. Extra rule 1 of [field.status]: x is not a field."
            ),
            "{explained}"
        );
        assert!(
            explained.contains("\n  x:1\n  ^\n\nIssue #81: "),
            "{explained}"
        );
    }

    #[test]
    fn the_examples_extra_rule_joins_the_shipped_ones() {
        let examples = include_str!("../docs/examples/config.toml");
        let config = config(examples);
        let computed = config.rules("acme/rocket").computed;
        assert_eq!(computed.problems(), []);
        let status = computed.get("status").unwrap();
        assert!(
            status.rules.iter().any(|rule| rule.from.is_some()),
            "it has an extra rule"
        );
    }

    fn by_hand(v: &str, basis: String, until: &str) -> FieldValue {
        FieldValue {
            v: v.into(),
            by: "me".into(),
            at: "2026-12-07T10:00:00Z".parse().unwrap(),
            basis,
            until: until.into(),
            why: None,
            rules_said: None,
            seen: BTreeMap::new(),
        }
    }

    fn with(records: &Records, now: Timestamp) -> Context<'_> {
        Context {
            viewer: "ann",
            now,
            records,
            marks: Vec::new(),
        }
    }

    fn pr(prs: &[rules::Row], number: u64) -> rules::Row {
        prs.iter()
            .find(|row| row.pr.number == number)
            .unwrap()
            .clone()
    }

    #[test]
    fn a_value_set_by_hand_wins_over_the_rules_after_its_step() {
        let rules = Config::default().rules("acme/rocket");
        let status = rules.computed.get("status").unwrap();
        assert_eq!(
            status.manual,
            Some(Manual {
                after: 0,
                until: Until::Change
            }),
            "the shipped status takes one, over every rule"
        );
        let (prs, _) = rows(&rules);
        let row = pr(&prs, 105);
        let mut records = Records::default();
        let mut kept = by_hand("reviewed", crate::records::basis(&row.pr), "change");
        kept.why = Some("dee's point was answered in the thread".into());
        records.set_field(105, "status", Some(kept));
        let cx = with(&records, now());
        let item = Item::Pr(&row);
        assert_eq!(rules.computed.value("status", item, &cx), Some("reviewed"));
        assert_eq!(status.rules_say(item, &cx), Some("changes_requested"));
        assert_eq!(status.hand(item, &cx).unwrap().state, HandState::Live);
        assert_eq!(status.by_hand(item, &cx).unwrap().by, "me");

        let explained = rules.computed.explain("status", item, &cx).unwrap();
        let lines: Vec<&str> = explained.lines().collect();
        assert_eq!(
            lines[1..7],
            [
                "status is Reviewed, set by hand. The rules give Changes Requested, from rule 4.",
                "",
                "    yes  { manual = true } → reviewed",
                "         set by me at 2026-12-07T10:00:00Z, until change",
                "         why: dee's point was answered in the thread",
                " 1  no   is:pr decision:changes_requested addressed:yes → review_addressed",
            ]
        );

        let registry = Registry::new([]).with_computed(rules.computed.fields());
        let read = |key: &str| registry.get(key).unwrap().value(item, &cx);
        assert_eq!(read("status"), Some(Value::Select("reviewed".into())));
        assert_eq!(read("manual"), Some(Value::Select("yes".into())));
        let passes = |query: &str| Query::new(query, &registry).unwrap().matches(item, &cx);
        assert!(passes("status:reviewed") && !passes("status:changes_requested"));
        assert!(passes("manual:yes") && !passes("manual:stale"));
        let other = pr(&prs, 102);
        let manual = registry.get("manual").unwrap();
        assert_eq!(manual.value(Item::Pr(&other), &cx), None, "nothing set");
    }

    #[test]
    fn each_until_ends_a_value_set_by_hand_in_its_own_way() {
        let rules = Config::default().rules("acme/rocket");
        let status = rules.computed.get("status").unwrap();
        let (prs, _) = rows(&rules);
        let row = pr(&prs, 105);
        let mut commented = row.clone();
        commented.pr.comments.push(crate::model::Comment {
            author: "eli".into(),
            is_bot: false,
            at: "2026-12-07T12:00:00Z".parse().unwrap(),
        });
        let mut pushed = row.clone();
        pushed.pr.head_oid = "bbbbbbbbbbbbbbbb".into();
        let mut decided = row.clone();
        decided.pr.decision = None;
        let later: Timestamp = "2026-12-12T09:00:00Z".parse().unwrap();
        let cases = [
            ("change", "author_responded", &row, now(), HandState::Live),
            (
                "change",
                "author_responded",
                &commented,
                now(),
                HandState::Ended,
            ),
            (
                "push",
                "author_responded",
                &commented,
                now(),
                HandState::Live,
            ),
            ("push", "author_responded", &pushed, now(), HandState::Ended),
            (
                "rules",
                "author_responded",
                &commented,
                now(),
                HandState::Live,
            ),
            (
                "rules",
                "author_responded",
                &decided,
                now(),
                HandState::Ended,
            ),
            (
                "2026-12-10",
                "author_responded",
                &pushed,
                now(),
                HandState::Live,
            ),
            (
                "2026-12-10",
                "author_responded",
                &row,
                later,
                HandState::Ended,
            ),
            ("never", "author_responded", &pushed, later, HandState::Live),
            (
                "never",
                "changes_requested",
                &pushed,
                later,
                HandState::Retired,
            ),
        ];
        let registry = Registry::new([]).with_computed(rules.computed.fields());
        let manual = registry.get("manual").unwrap();
        for (until, v, now_row, at, state) in cases {
            let mut kept = by_hand(v, crate::records::basis(&row.pr), until);
            kept.rules_said = Some("changes_requested".into());
            let mut records = Records::default();
            records.set_field(105, "status", Some(kept));
            let cx = with(&records, at);
            let item = Item::Pr(now_row);
            let basis = crate::records::basis(&now_row.pr);
            let case = format!("until {until}, {v}, {basis} at {at}");
            assert_eq!(status.hand(item, &cx).unwrap().state, state, "{case}");
            let value = rules.computed.value("status", item, &cx).unwrap();
            let mark = manual.value(item, &cx);
            match state {
                HandState::Live => {
                    assert_eq!(value, v, "{case}");
                    assert_eq!(mark, Some(Value::Select("yes".into())), "{case}");
                }
                HandState::Ended => {
                    assert_eq!(Some(value), status.rules_say(item, &cx), "{case}");
                    assert_eq!(mark, Some(Value::Select("stale".into())), "{case}");
                    assert!(records.field(105, "status").is_some(), "kept: {case}");
                }
                HandState::Retired => assert_eq!(mark, None, "{case}"),
            }
        }
    }

    #[test]
    fn a_value_the_rules_agree_with_is_retired() {
        let rules = Config::default().rules("acme/rocket");
        let (prs, _) = rows(&rules);
        let row = pr(&prs, 105);
        let mut records = Records::default();
        let basis = crate::records::basis(&row.pr);
        let kept = by_hand("changes_requested", basis, "change");
        records.set_field(105, "status", Some(kept));
        let cx = with(&records, now());
        let explained = rules
            .computed
            .explain("status", Item::Pr(&row), &cx)
            .unwrap();
        let lines: Vec<&str> = explained.lines().collect();
        assert_eq!(
            lines[1..5],
            [
                "status is Changes Requested, from rule 4.",
                "",
                "    no   { manual = true } → changes_requested",
                "         set by me at 2026-12-07T10:00:00Z, until change. The rules give it \
                 too, so it is retired",
            ]
        );
        let registry = Registry::new([]).with_computed(rules.computed.fields());
        let query = Query::new("has:manual", &registry).unwrap();
        assert!(!query.matches(Item::Pr(&row), &cx));
    }

    #[test]
    fn rules_before_the_step_win_even_over_a_value_set_by_hand() {
        let config = config(
            r#"
            [field.move]
            on = "pr"
            options = ["author", "reviewers", "nobody", "on_hold"]
            manual = { until = "never" }
            rules = [
              { when = "is:pr is:draft", then = "nobody" },
              { manual = true },
              { when = "is:pr decision:changes_requested", then = "author" },
              { when = "is:pr", then = "reviewers" },
            ]

            [field.held]
            on = "pr"
            options = ["yes", "no"]
            manual = {}
            rules = [{ when = "is:pr is:draft", then = "no" }]
            "#,
        );
        let rules = config.rules("acme/rocket");
        assert_eq!(rules.computed.problems(), []);
        let field = rules.computed.get("move").unwrap();
        assert_eq!(field.manual.unwrap().after, 1);
        let held = rules.computed.get("held").unwrap();
        assert_eq!(held.manual.unwrap().after, 0, "no step: over every rule");
        let (prs, _) = rows(&rules);
        let (open, draft) = (pr(&prs, 102), pr(&prs, 117));
        let mut records = Records::default();
        for (number, row) in [(102, &open), (117, &draft)] {
            let basis = crate::records::basis(&row.pr);
            let on_hold = by_hand("on_hold", basis.clone(), "never");
            records.set_field(number, "move", Some(on_hold));
            records.set_field(number, "held", Some(by_hand("yes", basis, "never")));
        }
        let cx = with(&records, now());
        let value = |key, row| rules.computed.value(key, Item::Pr(row), &cx);
        assert_eq!(
            value("move", &open),
            Some("on_hold"),
            "over the rules after it"
        );
        assert_eq!(
            value("move", &draft),
            Some("nobody"),
            "the rule before it wins"
        );
        assert_eq!(
            field.hand(Item::Pr(&draft), &cx).unwrap().state,
            HandState::Live,
            "still in force, and waits"
        );
        assert_eq!(value("held", &draft), Some("yes"));
        assert_eq!(value("held", &open), Some("yes"), "no rule matches");
    }

    #[test]
    fn a_value_set_by_hand_is_an_option_its_kind_of_item_can_have() {
        let rules = Config::default().rules("acme/rocket");
        let status = rules.computed.get("status").unwrap();
        let (prs, issues) = rows(&rules);
        let row = pr(&prs, 105);
        let issue = issues.iter().find(|row| row.issue.number == 81).unwrap();
        let mut records = Records::default();
        let basis = crate::records::basis(&row.pr);
        let new = by_hand("new", basis.clone(), "change");
        records.set_field(105, "status", Some(new.clone()));
        let cx = with(&records, now());
        assert!(
            status.hand(Item::Pr(&row), &cx).is_none(),
            "new is an issue's"
        );
        assert_eq!(status.value(Item::Pr(&row), &cx), Some("changes_requested"));

        let error = status.set_by_hand(Item::Pr(&row), &cx, new).unwrap_err();
        assert_eq!(
            error,
            "`new` is not an option of `status` on a pull request: not_reviewed, \
             review_requested, changes_requested, author_responded, review_addressed, reviewed"
        );
        let reviewed = by_hand("reviewed", basis, "change");
        let error = status
            .set_by_hand(Item::Issue(issue), &cx, reviewed)
            .unwrap_err();
        assert!(
            error.ends_with("on an issue: new, assigned, answered, needs_reply, fix_open"),
            "{error}"
        );
    }

    #[test]
    fn a_value_set_by_hand_keeps_what_the_rules_gave_and_read() {
        let rules = Config::default().rules("acme/rocket");
        let status = rules.computed.get("status").unwrap();
        let (prs, issues) = rows(&rules);
        let row = pr(&prs, 105);
        let records = Records::default();
        let cx = with(&records, now());
        let basis = crate::records::basis(&row.pr);
        let kept = status
            .set_by_hand(Item::Pr(&row), &cx, by_hand("reviewed", basis, "rules"))
            .unwrap();
        assert_eq!(kept.rules_said.as_deref(), Some("changes_requested"));
        assert_eq!(
            kept.seen,
            BTreeMap::from([
                ("addressed".to_owned(), serde_json::Value::Null),
                ("decision".to_owned(), "changes_requested".into()),
                ("requested".to_owned(), serde_json::Value::Null),
                ("responded".to_owned(), false.into()),
                ("reviewed_by".to_owned(), serde_json::json!(["dee"])),
            ]),
            "the fields the rules read on a pull request"
        );
        let issue = issues.iter().find(|row| row.issue.number == 72).unwrap();
        let answered = by_hand("answered", String::new(), "change");
        let kept = status
            .set_by_hand(Item::Issue(issue), &cx, answered)
            .unwrap();
        assert_eq!(kept.rules_said.as_deref(), Some("needs_reply"));
        assert_eq!(kept.seen["last_word"], "outside");
    }

    #[test]
    fn a_rule_on_units_reaches_neither_the_inbox_nor_a_plugin_through_a_part() {
        for (when, wanted) in [
            ("pr.was:reviewed", "was comes from the inbox"),
            ("has:issue.changed", "changed comes from the inbox"),
            ("pr.plugin.ci:x", "Rules cannot read pr.plugin.ci"),
        ] {
            let text = format!(
                "[field.u]\non = \"unit\"\noptions = [\"a\"]\n\
                 rules = [{{ when = \"{when}\", then = \"a\" }}]"
            );
            let computed = config(&text).rules("acme/rocket").computed;
            let problems = texts(&computed);
            let wanted = format!("u has no value. Rule 1 of [field.u]: {wanted}");
            assert!(problems[0].starts_with(&wanted), "{problems:?}");
        }
    }

    #[test]
    fn a_people_field_copies_the_people_its_rule_names() {
        let config = config(
            r#"
            [field.owner]
            type = "people"
            rules = [
              { when = "is:pr has:requested", then = "requested" },
              { when = "is:pr", then = "author" },
              { when = "is:issue", then = "assignees" },
            ]

            [field.broken]
            type = "people"
            rules = [{ when = "is:pr", then = "title" }]
            "#,
        );
        let rules = config.rules("acme/rocket");
        let problems = texts(&rules.computed);
        assert_eq!(problems.len(), 1);
        assert!(
            problems[0].starts_with(
                "broken has no value. Rule 1 of [field.broken]: then = \"title\" is not a \
                 people field, which it would copy. The people fields are author,"
            ),
            "{problems:?}"
        );
        let (prs, issues) = rows(&rules);
        let registry = Registry::new([]).with_computed(rules.computed.fields());
        let owner = registry.get("owner").unwrap();
        assert_eq!(owner.ty, Type::People);
        let records = Records::default();
        let cx = with(&records, now());
        let people = |logins: &[&str]| {
            Some(Value::People(
                logins.iter().map(|&s| s.to_owned()).collect(),
            ))
        };
        let (asked, plain) = (pr(&prs, 102), pr(&prs, 103));
        let value = |item| owner.value(item, &cx);
        assert_eq!(value(Item::Pr(&asked)), people(&["ann", "flight-software"]));
        assert_eq!(value(Item::Pr(&plain)), people(&["cy"]));
        let issue = |number| {
            issues
                .iter()
                .find(|row| row.issue.number == number)
                .unwrap()
        };
        assert_eq!(value(Item::Issue(issue(81))), people(&["ann"]));
        assert_eq!(value(Item::Issue(issue(63))), None, "no one is assigned");
        let query = Query::new("owner:@me", &registry).unwrap();
        assert!(query.matches(Item::Issue(issue(81)), &cx));
        let explained = rules
            .computed
            .explain("owner", Item::Issue(issue(63)), &cx)
            .unwrap();
        assert!(
            explained.contains("\nowner has no value: rule 3 matches, and assignees has none.\n"),
            "{explained}"
        );
    }
}
