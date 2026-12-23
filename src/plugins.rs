//! Plugins add keys, marks, detail rows and live fields to pull requests and issues.
//!
//! A plugin is a folder in `~/.config/gh-tui/plugins/` with a `plugin.json` manifest that
//! names its command and its keys. gh-tui runs the command with an action as its last
//! argument, writes the pull requests and issues as JSON to its stdin, and reads a
//! [`Reply`] from its stdout. `docs/plugins.md` describes the protocol.

use std::collections::BTreeMap;
use std::io::{ErrorKind, Read, Write as _};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use jiff::Timestamp;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use unicode_width::UnicodeWidthStr;

use crate::config::PluginSettings;
use crate::fields::{Type, Value as FieldValue};
use crate::records::Kind;
use crate::rules::{IssueRow, Row};
use crate::stored::{self, OptionConfig, TypeName};

/// The version of the protocol this build speaks.
pub const PROTOCOL: u32 = 1;
/// The action that fills a plugin's column and detail row.
pub const SHOW: &str = "show";
/// The manifest's name in a plugin's folder.
pub const MANIFEST: &str = "plugin.json";
/// How long a plugin may take to answer before it is stopped.
const TIMEOUT: Duration = Duration::from_secs(5);
/// The most of a plugin's output that is read.
const MAX_OUTPUT: u64 = 1 << 20;
/// The most items a pick may offer.
const MAX_ITEMS: usize = 1000;
/// The most sources a pick may load items from.
const MAX_LOADS: usize = 20;
/// The most rows a plugin may draw under its row in an item's details.
const MAX_ROWS: usize = 12;
/// The most files a reader may open.
const MAX_TABS: usize = 50;

/// A plugin's `plugin.json`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    protocol: u32,
    name: String,
    run: Vec<String>,
    heading: Option<String>,
    show_every: Option<u64>,
    kinds: Option<Vec<Kind>>,
    #[serde(default)]
    whole_units: bool,
    preview: Option<String>,
    #[serde(default)]
    keys: Vec<ManifestKey>,
    #[serde(default)]
    fields: BTreeMap<String, ManifestField>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManifestField {
    name: Option<String>,
    #[serde(rename = "type")]
    ty: TypeName,
    #[serde(default)]
    options: Vec<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct Definition {
    pub name: String,
    pub ty: Type,
}

impl ManifestField {
    fn definition(self, key: &str) -> Result<Definition> {
        ensure!(
            valid_name(key),
            "use lowercase letters, digits, - and _ for field keys"
        );
        let name = self.name.unwrap_or_else(|| stored::words(key, true));
        ensure!(
            !name.trim().is_empty() && !name.contains(char::is_control),
            "invalid column name"
        );
        ensure!(
            self.options.is_empty() || self.ty == TypeName::Select,
            "only select fields take options"
        );
        let ty = match self.ty {
            TypeName::Select => {
                ensure!(!self.options.is_empty(), "a select field needs options");
                let options: Vec<_> = self
                    .options
                    .into_iter()
                    .map(|id| OptionConfig {
                        id,
                        ..Default::default()
                    })
                    .collect();
                Type::Select(stored::choices(&options).map_err(anyhow::Error::msg)?)
            }
            TypeName::Text => Type::Text,
            TypeName::Number => Type::Number,
            TypeName::YesNo => Type::YesNo,
            TypeName::Tags => Type::Tags,
            _ => bail!("a plugin field is text, number, yes/no, select or tags"),
        };
        Ok(Definition { name, ty })
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManifestKey {
    key: String,
    action: String,
    help: String,
}

/// A plugin as it was loaded.
#[derive(Clone, Debug)]
pub struct Plugin {
    pub name: String,
    /// The folder its manifest is in.
    pub dir: PathBuf,
    /// The command, with the parts that start with `./` made into paths in `dir`.
    run: Vec<String>,
    /// The character above its column in the list.
    pub heading: char,
    pub(crate) fields: BTreeMap<String, Definition>,
    /// How often its column is filled again by itself, besides when something changes.
    pub show_every: Option<Duration>,
    /// The kinds of item it acts on: pull requests unless its manifest asks for issues.
    pub kinds: Vec<Kind>,
    /// A key pressed on a unit of work sends every part of the unit, not only the part in
    /// focus.
    pub whole_units: bool,
    /// The action whose reader's tabs join an item's page when it opens.
    pub preview: Option<String>,
    pub keys: Vec<Key>,
    /// Its settings from the config, which each request carries.
    pub settings: Option<Value>,
    /// How long it may take to answer.
    pub timeout: Duration,
}

/// A key a plugin adds, and the action it runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    pub key: char,
    pub action: String,
    /// A line for the list of keys.
    pub help: String,
}

/// Loads every plugin in `dir` that `settings` leave on, in the order of their folders'
/// names. A plugin that cannot be loaded is left out, and why goes into the problems
/// returned, as does a setting for a plugin that is not there.
pub fn load(dir: &Path, settings: &BTreeMap<String, PluginSettings>) -> (Vec<Plugin>, Vec<String>) {
    let mut plugins = Vec::new();
    let mut problems = Vec::new();
    let mut folders: Vec<PathBuf> = match std::fs::read_dir(dir) {
        Ok(entries) => entries
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| {
                let hidden = path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with('.'));
                path.is_dir() && !hidden
            })
            .collect(),
        Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
        Err(e) => {
            problems.push(format!("could not read {}: {e}", dir.display()));
            Vec::new()
        }
    };
    folders.sort();
    let mut names: Vec<String> = Vec::new();
    for folder in folders {
        let plugin = match read(&folder) {
            Ok(plugin) => plugin,
            Err(e) => {
                problems.push(format!("{e:#}"));
                continue;
            }
        };
        if names.contains(&plugin.name) {
            problems.push(format!(
                "{} is a second plugin named {}",
                folder.display(),
                plugin.name
            ));
            continue;
        }
        names.push(plugin.name.clone());
        let settings = settings.get(&plugin.name).cloned().unwrap_or_default();
        if !settings.enabled {
            continue;
        }
        match plugin.with_settings(&settings) {
            Ok(plugin) => plugins.push(plugin),
            Err(e) => problems.push(format!("{e:#}")),
        }
    }
    for name in settings.keys() {
        if !names.contains(name) {
            problems.push(format!(
                "the config sets plugin {name}, which is not in {}",
                dir.display()
            ));
        }
    }
    (plugins, problems)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// Reads the plugin in `folder`.
fn read(folder: &Path) -> Result<Plugin> {
    let folder = std::path::absolute(folder)?;
    let path = folder.join(MANIFEST);
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("could not read {}", path.display()))?;
    let manifest: Manifest = serde_json::from_str(&text)
        .with_context(|| format!("{} is not a plugin manifest", path.display()))?;
    let at = path.display();
    ensure!(
        manifest.protocol == PROTOCOL,
        "{at} is for protocol {}, and this gh-tui speaks protocol {PROTOCOL}",
        manifest.protocol
    );
    let name = manifest.name;
    ensure!(
        valid_name(&name),
        "{at}: the name {name:?} is not lowercase letters, digits, - and _"
    );
    ensure!(!manifest.run.is_empty(), "{at}: `run` is empty");
    let run = manifest
        .run
        .iter()
        .map(|part| {
            if part.starts_with("./") || part.starts_with("../") {
                folder.join(part).to_string_lossy().into_owned()
            } else {
                part.clone()
            }
        })
        .collect();
    let kinds = manifest.kinds.unwrap_or_else(|| vec![Kind::Pr]);
    ensure!(!kinds.is_empty(), "{at}: `kinds` is empty");
    let heading = match &manifest.heading {
        Some(heading) => one_cell(heading)
            .with_context(|| format!("{at}: the heading {heading:?} is not one character"))?,
        None => name.chars().next().expect("the name is not empty"),
    };
    let mut keys: Vec<Key> = Vec::new();
    for ManifestKey { key, action, help } in manifest.keys {
        ensure!(
            !action.is_empty() && action != SHOW,
            "{at}: a key's action cannot be {action:?}"
        );
        ensure!(
            !keys.iter().any(|k| k.action == action),
            "{at}: two keys run {action}"
        );
        let key =
            one_key(&key).with_context(|| format!("{at}: the key {key:?} is not one character"))?;
        ensure!(
            !keys.iter().any(|k| k.key == key),
            "{at}: two actions have the key {key}"
        );
        keys.push(Key { key, action, help });
    }
    if let Some(preview) = &manifest.preview {
        ensure!(
            !preview.is_empty() && preview != SHOW,
            "{at}: `preview` cannot be {preview:?}"
        );
    }
    let mut fields = BTreeMap::new();
    for (key, field) in manifest.fields {
        let definition = field
            .definition(&key)
            .with_context(|| format!("{at}: plugin.{name}.{key}"))?;
        fields.insert(key, definition);
    }
    Ok(Plugin {
        name,
        fields,
        dir: folder,
        run,
        heading,
        show_every: manifest
            .show_every
            .filter(|&seconds| seconds > 0)
            .map(Duration::from_secs),
        kinds,
        whole_units: manifest.whole_units,
        preview: manifest.preview,
        keys,
        settings: None,
        timeout: TIMEOUT,
    })
}

impl Plugin {
    pub fn acts_on(&self, kind: Kind) -> bool {
        self.kinds.contains(&kind)
    }

    /// The plugin with the keys `settings` give in place of its own, and the settings of
    /// its own they hold.
    fn with_settings(mut self, settings: &PluginSettings) -> Result<Self> {
        for (action, key) in &settings.keys {
            let new = one_key(key).with_context(|| {
                format!(
                    "the config gives plugin {} the key {key:?}, which is not one character",
                    self.name
                )
            })?;
            let Some(found) = self.keys.iter_mut().find(|k| k.action == *action) else {
                bail!(
                    "the config sets a key for {action}, which plugin {} does not have",
                    self.name
                );
            };
            found.key = new;
        }
        self.settings = settings.settings.as_ref().map(|table| {
            serde_json::to_value(table).expect("a TOML table has string keys, as JSON needs")
        });
        Ok(self)
    }
}

/// The character `text` is, when it is one character one cell wide.
fn one_cell(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let c = chars.next()?;
    (chars.next().is_none() && !c.is_control() && text.width() == 1).then_some(c)
}

/// The key `text` names: one character, not a space.
fn one_key(text: &str) -> Option<char> {
    one_cell(text).filter(|c| !c.is_whitespace())
}

/// One pull request as a plugin is sent it, with what the plugin keeps about it.
#[derive(Serialize)]
struct Entry<'a> {
    pr: PrInfo<'a>,
    data: Option<&'a Value>,
}

#[derive(Serialize)]
struct PrInfo<'a> {
    number: u64,
    title: &'a str,
    url: &'a str,
    author: &'a str,
    base: &'a str,
    head: &'a str,
    head_oid: &'a str,
    draft: bool,
    #[serde(flatten)]
    status: Status<'a>,
    updated_at: Timestamp,
    /// The issues of this repository its closing references name.
    closes: Vec<u64>,
}

/// One issue as a plugin is sent it, with what the plugin keeps about it.
#[derive(Serialize)]
struct IssueEntry<'a> {
    issue: IssueInfo<'a>,
    data: Option<&'a Value>,
}

#[derive(Serialize)]
struct IssueInfo<'a> {
    number: u64,
    title: &'a str,
    url: &'a str,
    author: &'a str,
    labels: &'a [String],
    assignees: &'a [String],
    #[serde(flatten)]
    status: Status<'a>,
    updated_at: Timestamp,
    /// The open pull requests of this repository that will close it.
    closed_by: &'a [u64],
}

#[derive(Serialize)]
struct Request<'a> {
    protocol: u32,
    repo: &'a str,
    action: &'a str,
    prs_fetched_at: Option<Timestamp>,
    prs: Vec<Entry<'a>>,
    /// Only for a plugin that acts on issues.
    #[serde(skip_serializing_if = "Option::is_none")]
    issues: Option<Vec<IssueEntry<'a>>>,
    /// The value of the item picked, for the action a pick named.
    #[serde(skip_serializing_if = "Option::is_none")]
    picked: Option<&'a Value>,
    /// The value of the source to load, for a load's action.
    #[serde(skip_serializing_if = "Option::is_none")]
    load: Option<&'a Value>,
    /// The part of a unit in focus, when a key sends every part of the unit.
    #[serde(skip_serializing_if = "Option::is_none")]
    focus: Option<u64>,
    /// The plugin's settings from the config.
    #[serde(skip_serializing_if = "Option::is_none")]
    settings: Option<&'a Value>,
}

/// Plugins display the name but match the id even if the user renames the option.
#[derive(Clone, Copy, Serialize)]
pub struct Status<'a> {
    #[serde(rename = "status")]
    pub name: Option<&'a str>,
    #[serde(rename = "status_id")]
    pub id: Option<&'a str>,
}

/// An item a plugin is sent, with its status and what the plugin keeps about it.
pub type Sent<'a, T> = (&'a T, Status<'a>, Option<&'a Value>);

/// The items a call is about, and the settings the plugin is sent with them.
#[derive(Default)]
pub struct Items<'a> {
    /// When GitHub supplied the open PRs. A timer can repeat the same snapshot.
    pub prs_fetched_at: Option<Timestamp>,
    pub prs: Vec<Sent<'a, Row>>,
    /// `None` for a plugin that acts on pull requests only, whose request has no issues.
    pub issues: Option<Vec<Sent<'a, IssueRow>>>,
    /// The item of these the key acted on, for a plugin sent every part of a unit.
    pub focus: Option<u64>,
    /// The plugin's settings from the config.
    pub settings: Option<&'a Value>,
}

/// What a plugin reads on stdin: the action, the items it is about with the name of each
/// one's status and what the plugin keeps about it, and, after a pick, the value of the
/// item picked, or for a load, the value of the source to load.
pub fn request(
    repo: &str,
    action: &str,
    items: &Items,
    picked: Option<&Value>,
    load: Option<&Value>,
) -> Vec<u8> {
    let prs = items
        .prs
        .iter()
        .map(|&(row, status, data)| Entry {
            pr: PrInfo {
                number: row.pr.number,
                title: &row.pr.title,
                url: &row.pr.url,
                author: &row.pr.author,
                base: &row.pr.base,
                head: &row.pr.head,
                head_oid: &row.pr.head_oid,
                draft: row.pr.is_draft,
                status,
                updated_at: row.pr.updated_at,
                closes: row.pr.closes.iter().map(|issue| issue.number).collect(),
            },
            data,
        })
        .collect();
    let issues = items.issues.as_ref().map(|issues| {
        issues
            .iter()
            .map(|&(row, status, data)| IssueEntry {
                issue: IssueInfo {
                    number: row.issue.number,
                    title: &row.issue.title,
                    url: &row.issue.url,
                    author: &row.issue.author,
                    labels: &row.issue.labels,
                    assignees: &row.issue.assignees,
                    status,
                    updated_at: row.issue.updated_at,
                    closed_by: &row.issue.fixes,
                },
                data,
            })
            .collect()
    });
    let request = Request {
        protocol: PROTOCOL,
        repo,
        action,
        prs_fetched_at: items.prs_fetched_at,
        prs,
        issues,
        picked,
        load,
        focus: items.focus,
        settings: items.settings,
    };
    serde_json::to_vec(&request).expect("the request is plain data")
}

/// What a plugin answers on stdout. Every field may be left out, and so may the answer.
#[derive(Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Reply {
    /// A message for the key bar. A `show` reply's message is not shown.
    pub message: Option<String>,
    pub tone: Tone,
    /// What to keep about each pull request, in place of what was kept. `null` removes it.
    pub data: BTreeMap<u64, Value>,
    /// What to draw for each pull request. A `show` reply replaces all of it; another
    /// reply changes the pull requests it names.
    pub show: BTreeMap<u64, Shown>,
    /// A list to pick one item from. A `show` reply cannot have one.
    pub pick: Option<Pick>,
    /// The items a load's action found, for the pick that named the load. Only a reply
    /// to a load has them, and nothing else.
    pub items: Vec<Item>,
    /// Files to read in tabs on the item's page. A `show` reply cannot have one.
    pub reader: Option<Reader>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reader {
    pub title: String,
    pub tabs: Vec<ReaderTab>,
    /// The place of the tab the reader opens on, from 0.
    #[serde(default)]
    pub open: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReaderTab {
    pub label: String,
    /// An absolute path. One ending in `.md` is rendered as Markdown; other text shows as
    /// code, coloured by its extension.
    pub path: PathBuf,
    /// The pull request or issue the file is kept for, when the reader is about several.
    #[serde(default)]
    pub number: Option<u64>,
}

/// A list the person picks one item from. gh-tui then runs `action` about the same pull
/// requests, and sends the item's value as `picked`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pick {
    pub title: String,
    pub action: String,
    /// The items there are at once.
    #[serde(default)]
    pub items: Vec<Item>,
    /// Sources of more items, slower to read. The picker opens with `items`, and gh-tui
    /// runs each load's action at the same time, adding the items each one finds.
    #[serde(default)]
    pub load: Vec<Load>,
}

/// A source of more items for a pick.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Load {
    /// Shown with a spinner while it loads.
    pub label: String,
    /// The action that reads the items, sent the value as `load`.
    pub action: String,
    #[serde(default)]
    pub value: Value,
}

/// One item of a pick.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub label: String,
    /// Drawn after the label, fainter.
    #[serde(default)]
    pub detail: String,
    /// What the plugin is sent back when this item is picked.
    #[serde(default)]
    pub value: Value,
}

impl Reply {
    /// Refuses what the format allows and the protocol does not.
    fn check(&self, action: &str, fields: &BTreeMap<String, Definition>) -> Result<()> {
        for (number, shown) in &self.show {
            ensure!(
                shown.rows.len() <= MAX_ROWS,
                "#{number} has more than {MAX_ROWS} rows"
            );
            for (key, value) in &shown.fields {
                ensure!(action == SHOW, "only show can supply fields");
                let Some(field) = fields.get(key) else {
                    bail!("#{number}: no field {key} in the manifest");
                };
                let valid = match stored::value(&field.ty, value) {
                    Some(FieldValue::Text(text)) => !text.contains(char::is_control),
                    Some(FieldValue::Tags(tags)) => {
                        !tags.iter().any(|tag| tag.contains(char::is_control))
                    }
                    other => other.is_some(),
                };
                ensure!(valid, "#{number}: {key} needs a {} value", field.ty.name());
            }
        }
        if let Some(reader) = &self.reader {
            ensure!(action != SHOW, "a show reply cannot open a reader");
            ensure!(
                self.pick.is_none(),
                "a reply cannot both pick and open a reader"
            );
            ensure!(!reader.tabs.is_empty(), "a reader has no tabs");
            ensure!(
                reader.tabs.len() <= MAX_TABS,
                "a reader has more than {MAX_TABS} tabs"
            );
            ensure!(
                reader.open < reader.tabs.len(),
                "a reader opens on tab {}, which it does not have",
                reader.open
            );
            for tab in &reader.tabs {
                ensure!(
                    tab.path.is_absolute(),
                    "the path {} is not absolute",
                    tab.path.display()
                );
            }
        }
        let Some(pick) = &self.pick else {
            return Ok(());
        };
        ensure!(action != SHOW, "a show reply cannot ask to pick");
        ensure!(
            !pick.action.is_empty() && pick.action != SHOW,
            "a pick cannot run the action {:?}",
            pick.action
        );
        ensure!(
            !pick.items.is_empty() || !pick.load.is_empty(),
            "a pick has no items and nothing to load"
        );
        ensure!(
            pick.items.len() <= MAX_ITEMS,
            "a pick has more than {MAX_ITEMS} items"
        );
        ensure!(
            pick.load.len() <= MAX_LOADS,
            "a pick loads from more than {MAX_LOADS} sources"
        );
        for load in &pick.load {
            ensure!(
                !load.action.is_empty() && load.action != SHOW,
                "a load cannot run the action {:?}",
                load.action
            );
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tone {
    Good,
    #[default]
    Info,
    Bad,
}

/// What a plugin draws for one pull request.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Shown {
    pub fields: BTreeMap<String, Value>,
    /// One character one cell wide, in the plugin's column of the list and in Stacks.
    #[serde(deserialize_with = "mark")]
    pub mark: Option<char>,
    /// The mark's color.
    pub color: Option<Hue>,
    /// One row of the details, cut to fit.
    pub line: String,
    /// Rows under that one, each cut to fit.
    pub rows: Vec<DetailRow>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DetailRow {
    pub text: String,
    /// Drawn fainter, at the right.
    #[serde(default)]
    pub detail: String,
    /// The text's color. The default is `text`.
    #[serde(default)]
    pub color: Option<Hue>,
}

/// The colors a mark may have: Catppuccin's names, so that it suits both themes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Hue {
    Rosewater,
    Pink,
    Mauve,
    Red,
    Peach,
    Yellow,
    Green,
    Teal,
    Sky,
    Blue,
    Lavender,
    Text,
    Subtext,
    Overlay,
}

fn mark<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<char>, D::Error> {
    let Some(text) = Option::<String>::deserialize(deserializer)? else {
        return Ok(None);
    };
    one_cell(&text).map(Some).ok_or_else(|| {
        D::Error::custom(format!(
            "the mark {text:?} is not one character one cell wide"
        ))
    })
}

/// Runs `action` with `input` on stdin, and reads the reply. A plugin that takes longer
/// than its timeout is stopped, with what it started.
pub fn run(plugin: &Plugin, action: &str, input: &[u8]) -> Result<Reply> {
    let output = execute(plugin, action, input)?;
    if output.iter().all(u8::is_ascii_whitespace) {
        return Ok(Reply::default());
    }
    let reply: Reply = serde_json::from_slice(&output).context("its answer is not a reply")?;
    reply.check(action, &plugin.fields)?;
    Ok(reply)
}

fn execute(plugin: &Plugin, action: &str, input: &[u8]) -> Result<Vec<u8>> {
    let (program, args) = plugin.run.split_first().expect("`run` is not empty");
    let mut child = Command::new(program)
        .args(args)
        .arg(action)
        .env("GH_TUI_PLUGIN_DIR", &plugin.dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // A process group of its own, so that stopping it stops what it started.
        .process_group(0)
        .spawn()
        .with_context(|| format!("could not run {program}"))?;
    let deadline = Instant::now() + plugin.timeout;
    // Its input and output go through threads of their own, so that a plugin that writes
    // before it reads, or leaves a process holding its output, cannot hold this one up.
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let input = input.to_vec();
    std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let stdout = read_all(child.stdout.take().expect("stdout is piped"));
    let stderr = read_all(child.stderr.take().expect("stderr is piped"));
    let status = loop {
        if let Some(status) = child.try_wait().context("could not wait for it")? {
            break status;
        }
        if Instant::now() >= deadline {
            stop(&mut child);
            bail!("gave no answer within {} s", plugin.timeout.as_secs_f32());
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let left = deadline
        .saturating_duration_since(Instant::now())
        .max(Duration::from_millis(100));
    let Ok(output) = stdout.recv_timeout(left) else {
        stop(&mut child);
        bail!("exited but left a process holding its output open");
    };
    if !status.success() {
        let said = stderr
            .recv_timeout(Duration::from_millis(100))
            .unwrap_or_default();
        let said = String::from_utf8_lossy(&said);
        return Err(match said.trim().lines().last() {
            Some(line) => anyhow!("{status}: {line}"),
            None => anyhow!("{status}"),
        });
    }
    Ok(output)
}

/// Kills the plugin and every process in its group.
fn stop(child: &mut Child) {
    let group = rustix::process::Pid::from_child(child);
    let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
    let _ = child.kill();
    let _ = child.wait();
}

/// Reads `pipe` to its end on a thread, and sends what it read.
fn read_all(pipe: impl Read + Send + 'static) -> Receiver<Vec<u8>> {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = pipe.take(MAX_OUTPUT).read_to_end(&mut bytes);
        let _ = send.send(bytes);
    });
    receive
}

/// The pull requests and issues a call is about, and the one a key acted on when it sends
/// every part of a unit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct About {
    pub numbers: Vec<u64>,
    pub focus: Option<u64>,
    /// The heads sent to a show that supplies live fields, before the call was queued.
    pub heads: BTreeMap<u64, String>,
}

impl From<Vec<u64>> for About {
    fn from(numbers: Vec<u64>) -> Self {
        Self {
            numbers,
            ..Self::default()
        }
    }
}

/// A plugin's answer to one call.
pub struct Answer {
    /// The plugin's place in the list [`Host::spawn`] was given.
    pub plugin: usize,
    pub action: String,
    pub about: About,
    /// What the caller gave [`Host::call_now`] to know the answer by; 0 for [`Host::call`].
    pub tag: u64,
    pub reply: Result<Reply, String>,
}

struct Call {
    action: String,
    about: About,
    input: Vec<u8>,
}

/// Runs plugin calls on a thread per plugin, so that a slow plugin holds up neither the
/// interface nor another plugin.
pub struct Host {
    plugins: Vec<Plugin>,
    calls: Vec<Sender<Call>>,
    answer: Sender<Answer>,
    answers: Receiver<Answer>,
    /// Calls sent and not yet answered or dropped.
    waiting: Arc<AtomicUsize>,
}

impl Host {
    pub fn spawn(plugins: &[Plugin]) -> Self {
        let (answer, answers) = mpsc::channel();
        let waiting = Arc::new(AtomicUsize::new(0));
        let calls = plugins
            .iter()
            .enumerate()
            .map(|(index, plugin)| {
                let (call, calls) = mpsc::channel::<Call>();
                let (plugin, answer, waiting) = (plugin.clone(), answer.clone(), waiting.clone());
                std::thread::spawn(move || {
                    while let Ok(first) = calls.recv() {
                        let mut queue: Vec<Call> =
                            std::iter::once(first).chain(calls.try_iter()).collect();
                        // Of the show calls waiting, only the last is worth making.
                        let last = queue.iter().rposition(|call| call.action == SHOW);
                        let before = queue.len();
                        let mut i = 0;
                        queue.retain(|call| {
                            i += 1;
                            call.action != SHOW || Some(i - 1) == last
                        });
                        waiting.fetch_sub(before - queue.len(), Ordering::Relaxed);
                        for call in queue {
                            let reply = run(&plugin, &call.action, &call.input)
                                .map_err(|e| format!("{e:#}"));
                            let sent = answer.send(Answer {
                                plugin: index,
                                action: call.action,
                                about: call.about,
                                tag: 0,
                                reply,
                            });
                            waiting.fetch_sub(1, Ordering::Relaxed);
                            if sent.is_err() {
                                return;
                            }
                        }
                    }
                });
                call
            })
            .collect();
        Self {
            plugins: plugins.to_vec(),
            calls,
            answer,
            answers,
            waiting,
        }
    }

    /// Runs a call at once, on a thread of its own, beside the plugin's other calls: for
    /// loading a pick's items from several sources at the same time. Its answer comes
    /// through [`Host::answers`] with `tag`.
    pub fn call_now(
        &self,
        plugin: usize,
        action: &str,
        about: impl Into<About>,
        input: Vec<u8>,
        tag: u64,
    ) {
        let about = about.into();
        self.waiting.fetch_add(1, Ordering::Relaxed);
        let (definition, answer, waiting) = (
            self.plugins[plugin].clone(),
            self.answer.clone(),
            self.waiting.clone(),
        );
        let action = action.to_owned();
        std::thread::spawn(move || {
            let reply = run(&definition, &action, &input).map_err(|e| format!("{e:#}"));
            let _ = answer.send(Answer {
                plugin,
                action,
                about,
                tag,
                reply,
            });
            waiting.fetch_sub(1, Ordering::Relaxed);
        });
    }

    /// Sends `plugin` the call about `about`. Its answer comes through [`Host::answers`].
    pub fn call(&self, plugin: usize, action: &str, about: impl Into<About>, input: Vec<u8>) {
        self.waiting.fetch_add(1, Ordering::Relaxed);
        let call = Call {
            action: action.to_owned(),
            about: about.into(),
            input,
        };
        if self.calls[plugin].send(call).is_err() {
            self.waiting.fetch_sub(1, Ordering::Relaxed);
        }
    }

    /// The answers that have arrived since the last call.
    pub fn answers(&self) -> impl Iterator<Item = Answer> + '_ {
        self.answers.try_iter()
    }

    /// True while a call is waiting for its answer.
    pub fn busy(&self) -> bool {
        self.waiting.load(Ordering::Relaxed) > 0
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    /// An empty folder for one test.
    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("gh-tui-plugins-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A plugin folder in `dir` with `manifest`, and `script` as `run.sh`.
    fn plugin(dir: &Path, folder: &str, manifest: &str, script: &str) -> PathBuf {
        let folder = dir.join(folder);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(MANIFEST), manifest).unwrap();
        let script_path = folder.join("run.sh");
        std::fs::write(&script_path, script).unwrap();
        std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755)).unwrap();
        folder
    }

    /// A manifest that runs `run.sh` through `sh`, so that no test executes a file
    /// another test thread may still hold open for writing.
    fn manifest(name: &str, extra: &str) -> String {
        format!(r#"{{"protocol": 1, "name": "{name}", "run": ["sh", "./run.sh"]{extra}}}"#)
    }

    #[test]
    fn show_accepts_only_declared_values_of_the_right_type() {
        let dir = scratch("live");
        plugin(
            &dir,
            "tests",
            &manifest(
                "tests",
                r#", "fields": {
            "result": {"type": "select", "options": ["failed", "passed"]},
            "running": {"type": "yes/no"}, "summary": {"type": "text"},
            "failures": {"type": "number"}, "suites": {"type": "tags"}
        }"#,
            ),
            "cat",
        );
        let (plugins, problems) = load(&dir, &BTreeMap::new());
        assert!(problems.is_empty(), "{problems:?}");
        let answer = |action, fields| {
            let reply = serde_json::json!({"show": {"42": {"fields": fields}}});
            run(&plugins[0], action, reply.to_string().as_bytes())
        };
        let valid = serde_json::json!({"result":"failed", "running":false, "summary":"x",
                                      "failures":0, "suites":["smoke"]});
        assert!(answer(SHOW, valid.clone()).is_ok());
        assert!(answer("go", valid).is_err());
        for (key, wrong) in [
            ("result", serde_json::json!("green")),
            ("running", serde_json::json!("yes")),
            ("failures", serde_json::json!(1.5)),
            ("failures", serde_json::Value::Null),
            ("suites", serde_json::json!(["smoke", 1])),
            ("suites", serde_json::json!(["smoke\n"])),
            ("missing", serde_json::json!(true)),
            ("summary", serde_json::json!("untrusted\u{1b}[2J")),
        ] {
            let error = answer(SHOW, serde_json::json!({key: wrong})).unwrap_err();
            let text = error.to_string();
            assert!(text.contains("#42") && text.contains(key), "{text}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_manifest_gives_a_plugin_whose_keys_the_config_can_change() {
        let dir = scratch("load");
        plugin(
            &dir,
            "herdr",
            &manifest(
                "herdr",
                r#", "show_every": 5, "kinds": ["pr", "issue"],
                "keys": [{"key": "h", "action": "go", "help": "Go to the tab"}]"#,
            ),
            "",
        );
        plugin(&dir, "quiet", &manifest("quiet", r#", "heading": "⌂""#), "");
        let (plugins, problems) = load(&dir, &BTreeMap::new());
        assert_eq!(problems, Vec::<String>::new());
        assert_eq!(plugins.len(), 2);
        let herdr = &plugins[0];
        assert_eq!((herdr.name.as_str(), herdr.heading), ("herdr", 'h'));
        assert_eq!(herdr.show_every, Some(Duration::from_secs(5)));
        assert_eq!(herdr.keys[0].key, 'h');
        assert_eq!(herdr.run[1], dir.join("herdr/./run.sh").to_string_lossy());
        assert!(herdr.acts_on(Kind::Pr) && herdr.acts_on(Kind::Issue));
        assert_eq!(plugins[1].heading, '⌂');
        assert_eq!(plugins[1].kinds, [Kind::Pr], "pull requests unless it asks");

        let settings: BTreeMap<String, PluginSettings> = toml::from_str(
            r#"
            herdr = { keys = { go = "H" } }
            quiet = { enabled = false }
            "#,
        )
        .unwrap();
        let (plugins, problems) = load(&dir, &settings);
        assert_eq!(problems, Vec::<String>::new());
        assert_eq!(plugins.len(), 1);
        assert_eq!(plugins[0].keys[0].key, 'H');
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_config_gives_a_plugin_settings_that_each_request_carries() {
        let dir = scratch("settings");
        plugin(&dir, "herdr", &manifest("herdr", ""), "");
        plugin(&dir, "quiet", &manifest("quiet", ""), "");
        let settings: BTreeMap<String, PluginSettings> = toml::from_str(
            r#"
            [herdr.settings]
            review = { agent = "claude", skill = "rust-review" }
            "#,
        )
        .unwrap();
        let (plugins, problems) = load(&dir, &settings);
        assert_eq!(problems, Vec::<String>::new());
        let request = |plugin: &Plugin| -> Value {
            let items = Items {
                settings: plugin.settings.as_ref(),
                ..Items::default()
            };
            serde_json::from_slice(&super::request("acme/rocket", "review", &items, None, None))
                .unwrap()
        };
        assert_eq!(
            request(&plugins[0])["settings"],
            serde_json::json!({"review": {"agent": "claude", "skill": "rust-review"}})
        );
        assert_eq!(
            request(&plugins[1]).get("settings"),
            None,
            "only when the config gives some"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_plugin_that_cannot_be_loaded_is_a_problem_and_leaves_the_others() {
        let dir = scratch("problems");
        plugin(&dir, "a-good", &manifest("good", ""), "");
        let bad = [
            (
                "b-protocol",
                r#"{"protocol": 2, "name": "b", "run": ["x"]}"#,
                "protocol 2",
            ),
            ("c-name", &manifest("Herdr", ""), "is not lowercase"),
            (
                "d-heading",
                &manifest("d", r#", "heading": "ab""#),
                "not one character",
            ),
            (
                "e-wide",
                &manifest("e", r#", "heading": "界""#),
                "not one character",
            ),
            (
                "f-key",
                &manifest(
                    "f",
                    r#", "keys": [{"key": "hh", "action": "go", "help": ""}]"#,
                ),
                "the key \"hh\"",
            ),
            (
                "g-show",
                &manifest(
                    "g",
                    r#", "keys": [{"key": "h", "action": "show", "help": ""}]"#,
                ),
                "cannot be \"show\"",
            ),
            (
                "h-unknown",
                &manifest("h", r#", "colour": "red""#),
                "unknown field",
            ),
            (
                "h1-preview",
                &manifest("h1", r#", "preview": "show""#),
                "`preview` cannot be \"show\"",
            ),
            (
                "h2-kind",
                &manifest("h2", r#", "kinds": ["unit"]"#),
                "unknown variant `unit`",
            ),
            (
                "h3-kinds",
                &manifest("h3", r#", "kinds": []"#),
                "`kinds` is empty",
            ),
            (
                "h4-field",
                &manifest("h4", r#", "fields":{"a.b":{"type":"number"}}"#),
                "field keys",
            ),
            (
                "h5-select",
                &manifest("h5", r#", "fields":{"s":{"type":"select"}}"#),
                "needs options",
            ),
            (
                "h6-options",
                &manifest("h6", r#", "fields":{"t":{"type":"text","options":["no"]}}"#),
                "only select",
            ),
            (
                "h7-type",
                &manifest("h7", r#", "fields":{"t":{"type":"time"}}"#),
                "a plugin field",
            ),
            (
                "h8-name",
                &manifest("h8", r#", "fields":{"t":{"type":"text","name":" "}}"#),
                "invalid column name",
            ),
            (
                "i-twice",
                &manifest("good", ""),
                "a second plugin named good",
            ),
        ];
        for (folder, manifest, _) in &bad {
            plugin(&dir, folder, manifest, "");
        }
        std::fs::create_dir_all(dir.join("j-empty")).unwrap();
        std::fs::create_dir_all(dir.join(".hidden")).unwrap();
        let settings: BTreeMap<String, PluginSettings> =
            toml::from_str("nothing = { enabled = false }").unwrap();
        let (plugins, problems) = load(&dir, &settings);
        assert_eq!(plugins.len(), 1);
        assert_eq!(problems.len(), bad.len() + 2, "{problems:#?}");
        for (i, (_, _, says)) in bad.iter().enumerate() {
            assert!(
                problems[i].contains(says),
                "{} does not say {says}",
                problems[i]
            );
        }
        assert!(problems[bad.len()].contains("could not read"));
        assert!(problems[bad.len() + 1].contains("plugin nothing, which is not in"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_reply_takes_marks_one_cell_wide_and_catppuccin_colors() {
        let reply: Reply = serde_json::from_str(
            r#"{"message": "Done", "tone": "good",
                "data": {"7": {"tab": "w1:t2"}, "8": null},
                "show": {"7": {"mark": "»", "color": "yellow", "line": "Working"}}}"#,
        )
        .unwrap();
        assert_eq!(reply.tone, Tone::Good);
        assert_eq!(reply.data[&8], Value::Null);
        assert_eq!(
            reply.show[&7],
            Shown {
                mark: Some('»'),
                color: Some(Hue::Yellow),
                line: "Working".into(),
                rows: Vec::new(),
                fields: BTreeMap::new(),
            }
        );
        for bad in [
            r#"{"show": {"7": {"mark": "ab"}}}"#,
            r#"{"show": {"7": {"mark": "👍"}}}"#,
            r#"{"show": {"7": {"color": "orange"}}}"#,
            r#"{"show": {"seven": {}}}"#,
            r#"{"mesage": "typo"}"#,
            r#"{"pick": {"title": "T", "action": "a", "items": [{"label": "x", "colour": 1}]}}"#,
        ] {
            assert!(serde_json::from_str::<Reply>(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_pick_needs_items_and_an_action_and_no_show() {
        let fields = BTreeMap::new();
        let pick = |action: &str, items: &str| -> Reply {
            serde_json::from_str(&format!(
                r#"{{"pick": {{"title": "Where?", "action": "{action}", "items": {items}}}}}"#
            ))
            .unwrap()
        };
        let good = pick(
            "create",
            r#"[{"label": "ground", "detail": "local", "value": 1}],
               "load": [{"label": "lab", "action": "workspaces", "value": "m1"}]"#,
        );
        assert!(good.check("go", &fields).is_ok());
        assert_eq!(good.pick.as_ref().unwrap().items[0].detail, "local");
        assert!(good.check(SHOW, &fields).is_err(), "show cannot ask");
        assert!(
            pick("show", r#"[{"label": "x"}]"#)
                .check("go", &fields)
                .is_err()
        );
        assert!(
            pick("", r#"[{"label": "x"}]"#)
                .check("go", &fields)
                .is_err()
        );
        assert!(pick("create", "[]").check("go", &fields).is_err());
        let only_loads = pick(
            "create",
            r#"[], "load": [{"label": "lab", "action": "workspaces"}]"#,
        );
        assert!(
            only_loads.check("go", &fields).is_ok(),
            "the items can all come later"
        );
        let bad_load = pick(
            "create",
            r#"[], "load": [{"label": "lab", "action": "show"}]"#,
        );
        assert!(bad_load.check("go", &fields).is_err());
        let item = pick("create", r#"[{"label": "x"}]"#)
            .pick
            .unwrap()
            .items
            .remove(0);
        assert_eq!((item.detail.as_str(), item.value), ("", Value::Null));
    }

    #[test]
    fn a_reply_can_open_a_reader_on_absolute_paths() {
        let fields = BTreeMap::new();
        let reply = |reader: &str| -> Reply {
            serde_json::from_str(&format!(r#"{{"reader": {reader}}}"#)).unwrap()
        };
        let tab = |path: &str| format!(r#"{{"label": "review", "path": "{path}"}}"#);
        let good = reply(&format!(
            r#"{{"title": "Notes on #7", "tabs": [{}, {}], "open": 1}}"#,
            tab("/notes/PR-7/review.md"),
            tab("/notes/PR-7/fixes.patch")
        ));
        assert!(good.check("open", &fields).is_ok());
        let reader = good.reader.as_ref().unwrap();
        assert_eq!((reader.tabs.len(), reader.open), (2, 1));
        assert_eq!(reader.tabs[1].path, Path::new("/notes/PR-7/fixes.patch"));

        let error =
            |reply: Reply, action: &str| reply.check(action, &fields).unwrap_err().to_string();
        let one = format!(r#"{{"title": "T", "tabs": [{}]}}"#, tab("/n/a.md"));
        assert!(error(reply(&one), SHOW).contains("cannot open a reader"));
        let relative = format!(r#"{{"title": "T", "tabs": [{}]}}"#, tab("notes/a.md"));
        assert!(error(reply(&relative), "open").contains("not absolute"));
        let fifty_one = vec![tab("/n/a.md"); 51].join(", ");
        let many = format!(r#"{{"title": "T", "tabs": [{fifty_one}]}}"#);
        assert!(error(reply(&many), "open").contains("more than 50 tabs"));
        let past = format!(
            r#"{{"title": "T", "tabs": [{}], "open": 1}}"#,
            tab("/n/a.md")
        );
        assert!(error(reply(&past), "open").contains("does not have"));
        assert!(error(reply(r#"{"title": "T", "tabs": []}"#), "open").contains("no tabs"));
        let both: Reply = serde_json::from_str(&format!(
            r#"{{"reader": {one}, "pick": {{"title": "T", "action": "a", "items": [{{"label": "x"}}]}}}}"#
        ))
        .unwrap();
        assert!(error(both, "open").contains("both pick and open a reader"));
    }

    #[test]
    fn an_item_shown_can_have_up_to_twelve_rows() {
        let fields = BTreeMap::new();
        let rows = |n: usize| -> Reply {
            let row = r#"{"text": "review.md", "detail": "2 d", "color": "overlay"}"#;
            let rows = vec![row; n].join(", ");
            serde_json::from_str(&format!(r#"{{"show": {{"7": {{"rows": [{rows}]}}}}}}"#)).unwrap()
        };
        let twelve = rows(12);
        assert!(twelve.check(SHOW, &fields).is_ok());
        let row = &twelve.show[&7].rows[0];
        assert_eq!(
            (row.text.as_str(), row.detail.as_str(), row.color),
            ("review.md", "2 d", Some(Hue::Overlay))
        );
        let error = rows(13).check(SHOW, &fields).unwrap_err().to_string();
        assert!(error.contains("#7 has more than 12 rows"), "{error}");
        let bare: Reply =
            serde_json::from_str(r#"{"show": {"7": {"rows": [{"text": "a"}]}}}"#).unwrap();
        assert_eq!(bare.show[&7].rows[0].detail, "");
        assert!(
            serde_json::from_str::<Reply>(r#"{"show": {"7": {"rows": [{"detail": "a"}]}}}"#)
                .is_err()
        );
    }

    #[test]
    fn a_plugin_that_asks_for_whole_units_is_sent_the_part_in_focus() {
        let dir = scratch("whole");
        plugin(
            &dir,
            "notes",
            &manifest("notes", r#", "whole_units": true, "preview": "open""#),
            "",
        );
        plugin(&dir, "parts", &manifest("parts", ""), "");
        let (plugins, problems) = load(&dir, &BTreeMap::new());
        assert_eq!(problems, Vec::<String>::new());
        assert!(plugins[0].whole_units);
        assert!(!plugins[1].whole_units, "not unless it asks");
        assert_eq!(plugins[0].preview.as_deref(), Some("open"));
        assert_eq!(plugins[1].preview, None);

        let request = |focus: Option<u64>| -> Value {
            let items = Items {
                focus,
                ..Items::default()
            };
            serde_json::from_slice(&super::request("acme/rocket", "open", &items, None, None))
                .unwrap()
        };
        assert_eq!(request(Some(114))["focus"], 114);
        assert_eq!(request(None).get("focus"), None, "only when it is given");
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn one(dir: &Path, script: &str) -> Plugin {
        plugin(dir, "p", &manifest("p", ""), script);
        let (mut plugins, problems) = load(dir, &BTreeMap::new());
        assert_eq!(problems, Vec::<String>::new());
        plugins.remove(0)
    }

    #[test]
    fn a_plugin_reads_its_action_and_input_and_may_answer_nothing() {
        let dir = scratch("run");
        let plugin = one(
            &dir,
            r#"read -r input
            case "$1" in
            echo) printf '{"message": %s}' "$input" ;;
            fail) echo "it broke" >&2; exit 3 ;;
            esac"#,
        );
        let reply = run(&plugin, "echo", b"\"hello\"\n").unwrap();
        assert_eq!(reply.message.as_deref(), Some("hello"));
        assert_eq!(run(&plugin, "quiet", b"{}\n").unwrap(), Reply::default());
        let error = run(&plugin, "fail", b"{}\n").unwrap_err().to_string();
        assert!(error.contains("3") && error.contains("it broke"), "{error}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_plugin_that_hangs_is_stopped_with_what_it_started() {
        let dir = scratch("hang");
        let pid_file = dir.join("pid");
        let mut plugin = one(
            &dir,
            &format!("sleep 30 &\necho $! > '{}'\nwait\n", pid_file.display()),
        );
        plugin.timeout = Duration::from_millis(300);
        let started = Instant::now();
        let error = run(&plugin, "go", b"{}").unwrap_err().to_string();
        assert!(error.contains("no answer"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(3));
        let pid = std::fs::read_to_string(&pid_file).unwrap();
        let stat = format!("/proc/{}/stat", pid.trim());
        let gone = (0..100).any(|_| {
            std::thread::sleep(Duration::from_millis(10));
            // Gone, or killed and not yet reaped.
            std::fs::read_to_string(&stat).map_or(true, |s| s.contains(") Z "))
        });
        assert!(gone, "the sleep it started still runs");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn calls_made_now_run_beside_each_other_and_come_back_with_their_tags() {
        let dir = scratch("now");
        let plugin = one(
            &dir,
            "sleep 0.5; cat >/dev/null; printf '{\"items\": [{\"label\": \"%s\"}]}' \"$1\"",
        );
        let host = Host::spawn(&[plugin]);
        let started = Instant::now();
        host.call(0, "queued", vec![1], b"{}".to_vec());
        host.call_now(0, "a", vec![1], b"{}".to_vec(), 7);
        host.call_now(0, "b", vec![1], b"{}".to_vec(), 8);
        while host.busy() && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            started.elapsed() < Duration::from_millis(1200),
            "one after another would take 1.5 s"
        );
        let mut answers: Vec<(u64, String)> = host
            .answers()
            .map(|answer| (answer.tag, answer.reply.unwrap().items[0].label.clone()))
            .collect();
        answers.sort();
        assert_eq!(
            answers,
            [
                (0, "queued".to_owned()),
                (7, "a".to_owned()),
                (8, "b".to_owned())
            ]
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_host_answers_each_call_and_runs_only_the_last_waiting_show() {
        let dir = scratch("host");
        let plugin = one(
            &dir,
            "sleep 0.2; cat >/dev/null; printf '{\"message\": \"%s\"}' \"$1\"",
        );
        let host = Host::spawn(&[plugin]);
        host.call(0, "go", vec![1], b"{}".to_vec());
        host.call(0, SHOW, vec![1], b"{}".to_vec());
        host.call(0, SHOW, vec![1], b"{}".to_vec());
        host.call(0, "again", vec![1], b"{}".to_vec());
        assert!(host.busy());
        let mut actions = Vec::new();
        let started = Instant::now();
        while host.busy() && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
        for answer in host.answers() {
            assert_eq!(answer.plugin, 0);
            assert_eq!(answer.reply.unwrap().message.unwrap(), answer.action);
            actions.push(answer.action);
        }
        // The first show was dropped for the second, which ran in its place.
        assert_eq!(actions, ["go", "show", "again"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
