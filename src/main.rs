use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{Result, anyhow, bail};
use clap::{Parser, Subcommand};
use jiff::Timestamp;
use serde::Serialize;

use gh_tui::computed;
use gh_tui::config::{self, Config};
use gh_tui::fields::{self, Context, Item, Registry, Value};
use gh_tui::filter::{self, Query};
use gh_tui::github;
use gh_tui::records::{
    self, FieldValue, Kind, Record, Records, Seen, Standing, basis, issue_basis,
};
use gh_tui::rules::{self, IssueRow, RepoRules, Row};
use gh_tui::stored::{self, Setting, Watched};
use gh_tui::suggest;
use gh_tui::units::{self, Parts};
use gh_tui::views;

mod todo_cmd;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// The repository. The default is the one the current folder's `origin` points at.
    #[arg(short = 'R', long, global = true, value_name = "OWNER/NAME")]
    repo: Option<String>,
    /// A config file to use in place of ~/.config/gh-tui/config.toml.
    #[arg(long, global = true, value_name = "FILE")]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Keep local todos. Only `todo issue` contacts GitHub.
    #[command(subcommand)]
    Todo(todo_cmd::TodoCmd),
    /// Print the open pull requests with their review status, or the open issues with
    /// theirs. Marks what changed since gh-tui last looked unread, as the TUI does.
    List {
        /// Print JSON, with the basis token that `note` takes.
        #[arg(long)]
        json: bool,
        /// The open issues instead of the pull requests.
        #[arg(long)]
        issues: bool,
        /// Only the unread ones: those whose status changed since you last read them, and
        /// new ones.
        #[arg(long)]
        unread: bool,
        /// Only those that pass QUERY, such as "is:pr label:bug". Without --issues, lists
        /// the pull requests and the issues it can pass.
        #[arg(long, value_name = "QUERY")]
        filter: Option<String>,
        /// Units of work instead: each issue with the pull requests that close it, drafts
        /// too, and each pull request that closes none. Reads the issues and the pull
        /// requests merged lately as well. Leaves what is read or unread as it was.
        #[arg(long, conflicts_with_all = ["json", "issues", "unread", "view"])]
        units: bool,
        /// Only those the view NAME shows, in its order. With --filter, those that pass
        /// both. A view of units, such as work, lists units as --units does.
        #[arg(long, value_name = "NAME")]
        view: Option<String>,
    },
    /// Write a note on a pull request or an issue. Replaces the note it had. Does not use
    /// the network.
    Note {
        /// The pull request's or the issue's number.
        pr: u64,
        /// The basis `list --json` or `list --issues --json` gave when you read it.
        #[arg(long, value_name = "TOKEN", required_unless_present = "clear")]
        basis: Option<String>,
        /// A note of a sentence or two.
        #[arg(long, required_unless_present = "clear")]
        text: Option<String>,
        /// Who wrote it. The default is $USER.
        #[arg(long, value_name = "NAME")]
        by: Option<String>,
        /// Remove the note.
        #[arg(long, conflicts_with_all = ["basis", "text", "by"])]
        clear: bool,
    },
    /// Set a value on a pull request or an issue, or clear it: a field of your own, or by
    /// hand a field worked out by rules, such as `status`. `[field.KEY]` in the config
    /// defines the fields. Replaces the value it had. Reads from GitHub only to set a field
    /// worked out by rules, and with --filter.
    #[command(allow_missing_positional = true)]
    Set {
        /// The pull request's or the issue's number. Leave it out with --filter.
        #[arg(required_unless_present = "filter")]
        number: Option<u64>,
        /// The field and its value, such as `effort=3`. `effort=` clears it.
        #[arg(value_name = "KEY=VALUE")]
        value: String,
        /// The basis `list --json` or `list --issues --json` gave when you read it. Needed
        /// to set a field of your own, not to clear one. On a field worked out by rules,
        /// gh-tui reads the item, and stops if it has changed since this basis.
        #[arg(long, value_name = "TOKEN", conflicts_with = "filter")]
        basis: Option<String>,
        /// Who set it. The default is $USER.
        #[arg(long, value_name = "NAME")]
        by: Option<String>,
        /// How long it lasts: change, push, never, a date such as 2027-01-15, or rules on a
        /// field worked out by rules. The default is the field's own `until`, or change.
        #[arg(long, value_name = "MODE")]
        until: Option<String>,
        /// Why, in a sentence.
        #[arg(long, value_name = "TEXT")]
        why: Option<String>,
        /// Set or clear it on each pull request and issue that `list --filter QUERY` lists,
        /// such as "is:pr label:bug", at the basis each has now.
        #[arg(long, value_name = "QUERY", conflicts_with = "number")]
        filter: Option<String>,
    },
    /// Print, set or clear what a plugin keeps about a pull request or an issue. Does not
    /// use the network.
    Data {
        /// The pull request's or the issue's number.
        number: u64,
        /// The plugin's name.
        #[arg(long, value_name = "NAME")]
        plugin: String,
        /// JSON to keep in place of what the plugin had.
        #[arg(long, value_name = "JSON")]
        set: Option<String>,
        /// Remove what the plugin kept.
        #[arg(long, conflicts_with = "set")]
        clear: bool,
    },
    /// Mark a pull request or an issue read, or unread again. Does not use the network.
    #[command(group = clap::ArgGroup::new("state").required(true))]
    Mark {
        /// The pull request's or the issue's number.
        number: u64,
        /// Mark it read.
        #[arg(long, group = "state")]
        read: bool,
        /// Mark it unread again.
        #[arg(long, group = "state")]
        unread: bool,
    },
    /// Say why a pull request or an issue has its status: each rule in order, whether it
    /// matches, and the first condition of each that fails.
    Explain {
        /// The pull request's or the issue's number.
        number: u64,
        /// Explain another field worked out by rules.
        #[arg(long, value_name = "KEY", default_value = "status")]
        field: String,
    },
    /// Show a pull request or an issue on its page, alone, whether it is open, closed or
    /// merged. `q` or Esc ends it. Writes nothing. Made for a herdr popup: see
    /// plugins/herdr/README.md.
    Preview {
        /// The pull request's or the issue's number.
        number: u64,
    },
    /// Suggest rules from the values set by hand on a field worked out by rules.
    Rules {
        #[command(subcommand)]
        command: RulesCmd,
    },
    /// Link a pull request by hand to an issue it works on but does not close, so that
    /// they are one unit of work. Does not use the network.
    Link {
        /// The pull request's number.
        pr: u64,
        /// The issue's number. Without it, prints the issues the pull request is linked to.
        issue: Option<u64>,
        /// Remove the link, or every link of the pull request when no issue is given.
        #[arg(long)]
        remove: bool,
    },
}

#[derive(Subcommand)]
enum RulesCmd {
    /// Print rules to try, from the values set by hand on FIELD: the conditions that held on
    /// the items you set by hand, and that hold on few of the open items the rules give the
    /// same now, with their counts. Applies none of them. Reads the open items from GitHub.
    Suggest {
        /// The field worked out by rules.
        #[arg(default_value = "status")]
        field: String,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let repo = config::repo(cli.repo.as_deref())?;
    match cli.command {
        Some(Cmd::Todo(command)) => command.run(&repo),
        None => {
            let config = Config::load(cli.config.as_deref())?;
            gh_tui::ui::run(repo, &config, config::path(cli.config.as_deref()))
        }
        Some(Cmd::List {
            json,
            issues,
            unread,
            filter,
            units,
            view,
        }) => {
            let config = Config::load(cli.config.as_deref())?;
            let listed = Listed {
                json,
                issues,
                unread,
                filter: filter.as_deref(),
                units,
                view: view.as_deref(),
            };
            list(&repo, &config, &listed)
        }
        Some(Cmd::Note {
            pr,
            basis,
            text,
            by,
            clear,
        }) => {
            let path = records::path(&repo)?;
            if clear {
                Records::update(&path, |records| {
                    records.records.remove(&pr);
                })?;
                return Ok(());
            }
            let basis = basis.expect("clap requires it without --clear");
            let note = text.expect("clap requires it without --clear");
            if note.trim().is_empty() {
                bail!("--text is empty: give a note, or --clear to remove one");
            }
            let record = Record {
                note,
                by: who(by),
                at: Timestamp::now(),
                basis,
            };
            Records::update(&path, |records| {
                records.records.insert(pr, record);
            })?;
            Ok(())
        }
        Some(Cmd::Set {
            number,
            value,
            basis,
            by,
            until,
            why,
            filter,
        }) => {
            let config = Config::load(cli.config.as_deref())?;
            let setting = Setting {
                assignment: &value,
                basis,
                by: who(by),
                until: until.as_deref(),
                why,
                at: Timestamp::now(),
            };
            match (number, filter) {
                (_, Some(filter)) => set_all(&repo, &config, &filter, setting),
                (Some(number), None) => set(&repo, &config, number, setting),
                (None, None) => unreachable!("clap asks for a number without --filter"),
            }
        }
        Some(Cmd::Data {
            number,
            plugin,
            set,
            clear,
        }) => {
            let path = records::path(&repo)?;
            let data = match (set, clear) {
                (Some(json), _) => serde_json::from_str(&json)
                    .map_err(|e| anyhow::anyhow!("--set takes JSON: {e}"))?,
                (None, true) => serde_json::Value::Null,
                (None, false) => {
                    let records = Records::load(&path)?;
                    if let Some(data) = records.plugin_data(&plugin, number) {
                        println!("{data}");
                    }
                    return Ok(());
                }
            };
            Records::update(&path, |records| {
                records.set_plugin_data(&plugin, number, data);
            })?;
            Ok(())
        }
        Some(Cmd::Mark { number, read, .. }) => {
            let path = records::path(&repo)?;
            let mut found = false;
            Records::update(&path, |records| {
                found = records.mark(number, read, Timestamp::now());
            })?;
            if !found {
                bail!(
                    "gh-tui has not seen #{number} open: `gh-tui list` reads the pull requests, \
                     and `gh-tui list --issues` the issues"
                );
            }
            Ok(())
        }
        Some(Cmd::Explain { number, field }) => {
            let config = Config::load(cli.config.as_deref())?;
            explain(&repo, &config, number, &field)
        }
        Some(Cmd::Preview { number }) => {
            let config = Config::load(cli.config.as_deref())?;
            preview(repo, &config, number)
        }
        Some(Cmd::Rules {
            command: RulesCmd::Suggest { field },
        }) => {
            let config = Config::load(cli.config.as_deref())?;
            suggest(&repo, &config, &field)
        }
        Some(Cmd::Link { pr, issue, remove }) => {
            let path = records::path(&repo)?;
            if remove {
                Records::update(&path, |records| records.unlink(pr, issue))?;
                return Ok(());
            }
            let Some(issue) = issue else {
                let records = Records::load(&path)?;
                for issue in records.links.get(&pr).into_iter().flatten() {
                    println!("{issue}");
                }
                return Ok(());
            };
            if issue == pr {
                bail!("#{pr} cannot be linked to itself");
            }
            Records::update(&path, |records| records.link(pr, issue))?;
            Ok(())
        }
    }
}

struct Listed<'a> {
    json: bool,
    issues: bool,
    unread: bool,
    filter: Option<&'a str>,
    units: bool,
    view: Option<&'a str>,
}

struct Reads {
    prs: bool,
    issues: bool,
    viewer: bool,
}

fn reads(issues: bool, query: Option<&Query>) -> Reads {
    let Some(query) = query else {
        return Reads {
            prs: !issues,
            issues,
            viewer: false,
        };
    };
    let (pr, issue) = (fields::Kind::Pr, fields::Kind::Issue);
    Reads {
        prs: !issues && (query.can_match(pr) || !query.can_match(issue)),
        issues: issues || query.can_match(issue),
        viewer: query.names_me(),
    }
}

/// The fields a filter of `list` can read: the built-in ones and the repository's own.
/// `list` runs no plugins.
fn registry(config: &Config, rules: &RepoRules, repo: &str) -> Result<Registry> {
    let registry = Registry::new([]).with_stored(&stored::fields(config, repo)?);
    Ok(registry.with_computed(rules.computed.fields()))
}

fn find_view(config: &Config, repo: &str, name: &str) -> Result<views::View> {
    let views = views::views(config, repo);
    let names: Vec<&str> = views.iter().map(|view| view.name.as_str()).collect();
    let message = format!("{name} is not a view. The views are {}.", names.join(", "));
    let found = views
        .iter()
        .find(|view| view.name.eq_ignore_ascii_case(name));
    found.cloned().ok_or_else(|| anyhow!(message))
}

fn query(
    view: Option<&views::View>,
    filter: Option<&str>,
    registry: &Registry,
) -> Result<Option<Query>> {
    let available = |key: &str| -> Result<()> {
        if key.to_ascii_lowercase().starts_with("plugin.")
            || registry
                .get(key)
                .and_then(fields::Field::computed)
                .is_some_and(|field| field.live)
        {
            bail!("{key} needs a live plugin. Open this view or filter in the TUI.");
        }
        Ok(())
    };
    if let Some(sort) = view.and_then(|view| view.sort.as_ref()) {
        available(&sort.field)?;
    }
    let mut parts = Vec::new();
    for text in view
        .map(|view| view.filter.as_str())
        .into_iter()
        .chain(filter)
    {
        let show = |e: filter::Error| anyhow!("{}", e.show(text));
        let part = filter::parse(text).map_err(show)?;
        for key in part.keys() {
            available(&key.field())?;
        }
        Query::compile(&part, registry).map_err(show)?;
        parts.push(part);
    }
    if parts.is_empty() {
        return Ok(None);
    }
    Ok(Some(Query::compile(&filter::Filter::And(parts), registry)?))
}

fn list(repo: &str, config: &Config, listed: &Listed) -> Result<()> {
    let rules = config.rules(repo);
    for problem in rules.computed.problems() {
        eprintln!("{problem}");
    }
    let registry = registry(config, &rules, repo)?;
    let view = listed
        .view
        .map(|name| find_view(config, repo, name))
        .transpose()?;
    let query = query(view.as_ref(), listed.filter, &registry)?;
    let only_units = query.as_ref().is_some_and(Query::only_units);
    if listed.units || only_units {
        if listed.json || listed.issues || listed.unread {
            bail!("units have no --json, --issues or --unread yet: list them without");
        }
        return list_units(repo, config, query.as_ref());
    }
    let Reads {
        prs: show_prs,
        issues: show_issues,
        viewer: needs_viewer,
    } = reads(listed.issues, query.as_ref());
    let read_prs = show_prs || needs_viewer || rules.computed.names_me();

    let path = records::path(repo)?;
    let mut records = Records::load(&path)?;
    let mut viewer = String::new();
    let mut fetched_at = None;
    let mut prs = None;
    let watching = &config.unread.fields;
    if read_prs {
        let snapshot = github::fetch(repo)?;
        let rows = rules::rows(&snapshot, &rules);
        let open: Vec<u64> = snapshot.prs.iter().map(|pr| pr.number).collect();
        viewer = snapshot.viewer;
        records = Records::update(&path, |records| {
            let items = rows.iter().map(Item::Pr);
            let seen = watched(&registry, watching, items, &viewer, records);
            records.observe(Kind::Pr, &open, &seen, snapshot.fetched_at);
        })?;
        fetched_at = Some(snapshot.fetched_at);
        prs = show_prs.then_some(rows);
    }
    let mut issues = None;
    if show_issues {
        let read = github::fetch_issues(repo)?;
        if !read.enabled && !show_prs {
            bail!("{repo} has issues turned off on GitHub");
        }
        if read.enabled {
            let rows = rules::issue_rows(&read, Timestamp::now(), config.quiet_days);
            let open: Vec<u64> = rows.iter().map(|row| row.issue.number).collect();
            records = Records::update(&path, |records| {
                let items = rows.iter().map(Item::Issue);
                let seen = watched(&registry, watching, items, &viewer, records);
                records.observe(Kind::Issue, &open, &seen, read.fetched_at);
            })?;
            fetched_at.get_or_insert(read.fetched_at);
            issues = Some(rows);
        }
    }
    let cx = Context {
        viewer: &viewer,
        now: Timestamp::now(),
        records: &records,
        marks: Vec::new(),
    };
    let passes = |item: Item| {
        (!listed.unread || item.number().is_some_and(|n| records.is_unread(n)))
            && query.as_ref().is_none_or(|query| query.matches(item, &cx))
    };
    if let Some(rows) = &mut prs {
        rows.retain(|row| passes(Item::Pr(row)));
    }
    if let Some(rows) = &mut issues {
        rows.retain(|row| passes(Item::Issue(row)));
    }
    if let Some(sort) = view.as_ref().and_then(|view| view.sort.as_ref()) {
        let compare = |a: Item, b: Item| sort.compare(a, b, &registry, &cx);
        if let Some(rows) = &mut prs {
            rows.sort_by(|a, b| compare(Item::Pr(a), Item::Pr(b)));
        }
        if let Some(rows) = &mut issues {
            rows.sort_by(|a, b| compare(Item::Issue(a), Item::Issue(b)));
        }
    }

    let status = status_field(&rules);
    if listed.json {
        let listing = Listing {
            repo,
            fetched_at: fetched_at.unwrap_or_else(Timestamp::now),
            prs: prs
                .as_ref()
                .map(|rows| rows.iter().map(|row| entry(row, status, &cx)).collect()),
            issues: issues.as_ref().map(|rows| {
                let entries = rows.iter().map(|row| issue_entry(row, status, &cx));
                entries.collect()
            }),
        };
        println!("{}", serde_json::to_string_pretty(&listing)?);
        return Ok(());
    }
    let name = |item: Item| status.value(item, &cx).map_or("", |id| status.name_of(id));
    if let Some(rows) = &prs {
        for row in rows {
            println!(
                "{} #{:<5} {:<18} {:<6} {:<24} {}",
                dot(&records, row.pr.number),
                row.pr.number,
                name(Item::Pr(row)),
                notes(records.standing(&row.pr)),
                printable(&row.pr.base),
                printable(&row.pr.title)
            );
        }
        eprintln!("{} pull requests in {repo}", rows.len());
    }
    if let Some(rows) = &issues {
        for row in rows {
            println!(
                "{} #{:<5} {:<12} {:<6} {:<6} {}",
                dot(&records, row.issue.number),
                row.issue.number,
                name(Item::Issue(row)),
                if row.quiet { "quiet" } else { "" },
                notes(records.issue_standing(&row.issue)),
                printable(&row.issue.title)
            );
        }
        eprintln!("{} issues in {repo}", rows.len());
    }
    Ok(())
}

/// `gh-tui preview NUMBER`: reads the item, saying so on a terminal, since the screen is not
/// set up yet and only Ctrl+C stops a read that hangs, then shows it.
fn preview(repo: String, config: &Config, number: u64) -> Result<()> {
    use std::io::IsTerminal as _;
    let terminal = std::io::stderr().is_terminal();
    if terminal {
        eprint!("Reading #{number} from GitHub… Ctrl+C to stop.");
    }
    let found = github::fetch_found(&repo, number);
    if terminal {
        // Clears the line, which would otherwise stay after the screen is put back.
        eprint!("\r\x1b[2K");
    }
    let Some(found) = found? else {
        bail!("{repo} has no issue or pull request #{number}");
    };
    gh_tui::ui::run_preview(repo, config, found)
}

fn explain(repo: &str, config: &Config, number: u64, key: &str) -> Result<()> {
    let rules = config.rules(repo);
    if rules.computed.get(key).is_some_and(|field| field.live) {
        bail!("{key} needs a live plugin. Open the item in the TUI.");
    }
    if rules.computed.get(key).is_none() {
        let keys: Vec<&str> = rules
            .computed
            .fields()
            .iter()
            .map(|field| field.key.as_str())
            .collect();
        bail!(
            "`{key}` is not worked out by rules. The fields that are: {}",
            keys.join(", ")
        );
    }
    let snapshot = github::fetch(repo)?;
    let records = Records::load(&records::path(repo)?)?;
    let every = RepoRules {
        include_drafts: true,
        skip_bases: Vec::new(),
        ..rules.clone()
    };
    let rows = rules::rows(&snapshot, &every);
    let cx = Context {
        viewer: &snapshot.viewer,
        now: snapshot.fetched_at,
        records: &records,
        marks: Vec::new(),
    };
    let explained = match rows.iter().find(|row| row.pr.number == number) {
        Some(row) => rules.computed.explain(key, Item::Pr(row), &cx),
        None => {
            let issues = github::fetch_issues(repo)?;
            let now = Timestamp::now();
            let rows = rules::issue_rows(&issues, now, config.quiet_days);
            let Some(row) = rows.iter().find(|row| row.issue.number == number) else {
                bail!("#{number} is not an open pull request or issue in {repo}");
            };
            rules
                .computed
                .explain(key, Item::Issue(row), &Context { now, ..cx })
        }
    };
    print!("{}", explained.unwrap_or_default());
    Ok(())
}

/// `gh-tui set NUMBER`. A field of your own, or clearing a value, needs no network. A value
/// set by hand on a field worked out by rules does: it keeps the item's basis now, what the
/// rules give it and the values they read.
fn set(repo: &str, config: &Config, number: u64, setting: Setting) -> Result<()> {
    let rules = config.rules(repo);
    let fields = stored::fields(config, repo)?;
    let (key, text) = stored::split(setting.assignment)?;
    let field = stored::settable(&fields, &rules.computed, key)?;
    let path = records::path(repo)?;
    if !field.by_hand || text.is_empty() {
        let (key, value) = stored::assign(&fields, &rules.computed, number, setting)?;
        Records::update(&path, |records| records.set_field(number, &key, value))?;
        return Ok(());
    }
    field.parse(text).map_err(|e| anyhow!(e))?;
    let snapshot = github::fetch(repo)?;
    let every = RepoRules {
        include_drafts: true,
        skip_bases: Vec::new(),
        ..rules.clone()
    };
    let prs = rules::rows(&snapshot, &every);
    let issues;
    let item = match prs.iter().find(|row| row.pr.number == number) {
        Some(row) => Item::Pr(row),
        None => {
            let read = github::fetch_issues(repo)?;
            issues = rules::issue_rows(&read, Timestamp::now(), config.quiet_days);
            match issues.iter().find(|row| row.issue.number == number) {
                Some(row) => Item::Issue(row),
                None => bail!("#{number} is not an open pull request or issue in {repo}"),
            }
        }
    };
    let records = Records::load(&path)?;
    let cx = Context {
        viewer: &snapshot.viewer,
        now: Timestamp::now(),
        records: &records,
        marks: Vec::new(),
    };
    let (key, value) = stored::kept(&fields, &rules.computed, item, &cx, setting)?;
    let registry = registry(config, &rules, repo)?;
    let watched = Watched {
        registry: &registry,
        watching: &config.unread.fields,
        viewer: &snapshot.viewer,
    };
    stored::keep(&path, vec![(item, key, value)], &watched, Timestamp::now())?;
    Ok(())
}

/// `gh-tui set --filter QUERY`: the value on each item that `list --filter QUERY` lists, at
/// the basis it has now. Nothing is set when one of them cannot take it.
fn set_all(repo: &str, config: &Config, filter: &str, setting: Setting) -> Result<()> {
    let rules = config.rules(repo);
    let fields = stored::fields(config, repo)?;
    let (key, text) = stored::split(setting.assignment)?;
    let field = stored::settable(&fields, &rules.computed, key)?;
    if !text.is_empty() {
        field.parse(text).map_err(|e| anyhow!(e))?;
    }
    let registry = registry(config, &rules, repo)?;
    let query = query(None, Some(filter), &registry)?.expect("a filter gives a query");
    let Reads {
        prs: on_prs,
        issues: on_issues,
        viewer: needs_viewer,
    } = reads(false, Some(&query));
    let on_prs = on_prs && field.only.is_none_or(|only| only == fields::Kind::Pr);
    let on_issues = on_issues && field.only.is_none_or(|only| only == fields::Kind::Issue);
    let mut viewer = String::new();
    let mut prs = Vec::new();
    if on_prs || needs_viewer {
        let snapshot = github::fetch(repo)?;
        if on_prs {
            prs = rules::rows(&snapshot, &rules);
        }
        viewer = snapshot.viewer;
    }
    let mut issues = Vec::new();
    if on_issues {
        let read = github::fetch_issues(repo)?;
        issues = rules::issue_rows(&read, Timestamp::now(), config.quiet_days);
    }
    let path = records::path(repo)?;
    let records = Records::load(&path)?;
    let cx = Context {
        viewer: &viewer,
        now: Timestamp::now(),
        records: &records,
        marks: Vec::new(),
    };
    let items = prs
        .iter()
        .map(Item::Pr)
        .chain(issues.iter().map(Item::Issue));
    let mut values = Vec::new();
    for item in items.filter(|&item| query.matches(item, &cx)) {
        let key = item.key();
        let (key, value) = stored::kept(&fields, &rules.computed, item, &cx, setting.clone())
            .map_err(|e| anyhow!("{key}: {e}"))?;
        values.push((item, key, value));
    }
    if values.is_empty() {
        eprintln!("No open pull request or issue in {repo} passes the filter.");
        return Ok(());
    }
    let numbers: Vec<String> = values
        .iter()
        .map(|(item, _, _)| item.key().to_string())
        .collect();
    let did = if text.is_empty() { "Cleared" } else { "Set" };
    let watched = Watched {
        registry: &registry,
        watching: &config.unread.fields,
        viewer: &viewer,
    };
    stored::keep(&path, values, &watched, Timestamp::now())?;
    eprintln!("{did} {} on {}.", field.key, numbers.join(", "));
    Ok(())
}

fn suggest(repo: &str, config: &Config, key: &str) -> Result<()> {
    let rules = config.rules(repo);
    for problem in rules.computed.problems() {
        eprintln!("{problem}");
    }
    let by_hand = |field: &&computed::Field| field.manual.is_some();
    let Some(field) = rules.computed.get(key).filter(by_hand) else {
        let fields = rules.computed.fields().iter().map(AsRef::as_ref);
        let keys: Vec<&str> = fields.filter(by_hand).map(|f| f.key.as_str()).collect();
        bail!(
            "`{key}` takes no value set by hand. The fields that do: {}",
            keys.join(", ")
        );
    };
    let records = Records::load(&records::path(repo)?)?;
    let hands = suggest::hands(&records.fields, &field.key);
    let now = Timestamp::now();
    let mut viewer = String::new();
    let mut prs = Vec::new();
    let mut issues = Vec::new();
    let on = |kind| hands.iter().any(|hand| hand.kind == kind);
    if on(fields::Kind::Pr) || rules.computed.names_me() {
        let snapshot = github::fetch(repo)?;
        prs = rules::rows(&snapshot, &rules);
        viewer = snapshot.viewer;
    }
    if on(fields::Kind::Issue) {
        let read = github::fetch_issues(repo)?;
        issues = rules::issue_rows(&read, now, config.quiet_days);
    }
    let registry = registry(config, &rules, repo)?;
    let cx = Context {
        viewer: &viewer,
        now,
        records: &records,
        marks: Vec::new(),
    };
    let items: Vec<Item> = prs
        .iter()
        .map(Item::Pr)
        .chain(issues.iter().map(Item::Issue))
        .collect();
    let suggestions = suggest::suggest(field, &registry, &hands, &items, &cx);
    print!("{}", suggest::report(field, &suggestions));
    Ok(())
}

fn list_units(repo: &str, config: &Config, query: Option<&Query>) -> Result<()> {
    let snapshot = github::fetch(repo)?;
    let issues = github::fetch_issues(repo)?;
    let merged = match config.units.done_since(Timestamp::now()) {
        Some(since) => github::fetch_merged(repo, since)?.prs,
        None => Vec::new(),
    };
    let records = Records::load(&records::path(repo)?)?;
    let open = &issues.issues;
    let wanted = units::links_to_read(&snapshot.prs, open, &merged, &records.links);
    let linked = github::fetch_issue_refs(repo, &wanted)?;
    let join_stacks = config.units.join_stacks;
    let mut grouped = units::units(
        &snapshot.prs,
        open,
        &merged,
        &records.links,
        &linked,
        join_stacks,
    );
    units::add_todos(
        &mut grouped,
        &records.todos,
        config.units.done_since(Timestamp::now()),
    );
    let rules = config.rules(repo);
    let prs = units::rows(&snapshot, &rules);
    let issue_rows = rules::issue_rows(&issues, Timestamp::now(), config.quiet_days);
    let cx = Context {
        viewer: &snapshot.viewer,
        now: Timestamp::now(),
        records: &records,
        marks: Vec::new(),
    };
    let mut shown = 0;
    for unit in units::parts(&grouped, &prs, &issue_rows, &merged, &records.todos) {
        if query.is_some_and(|query| !query.matches(Item::Unit(&unit), &cx)) {
            continue;
        }
        shown += 1;
        let unread = unit.unit.numbers().any(|number| records.is_unread(number));
        let read = |key: &str| {
            let field = rules.computed.get(key)?;
            match field.read(Item::Unit(&unit), &cx)? {
                Value::Select(id) => {
                    let choice = field.choices.iter().find(|choice| choice.id == id);
                    Some(choice.map_or(id, |choice| choice.name.clone()))
                }
                Value::People(logins) => Some(logins.join(", ")),
                _ => None,
            }
        };
        println!(
            "{} {:<6} {:<9} {:<16} {:<32} {}",
            if unread { "●" } else { " " },
            unit.unit.key().to_string(),
            read("stage").unwrap_or_default(),
            printable(&read("next").unwrap_or_default()),
            parts(&unit),
            printable(unit.title())
        );
    }
    eprintln!("{shown} units in {repo}");
    Ok(())
}

fn parts(unit: &Parts) -> String {
    let issues = unit
        .issues
        .iter()
        .map(|row| format!("issue #{}", row.issue.number));
    let closed = unit.unit.closed_issues.iter();
    let closed = closed.map(|issue| format!("closed #{}", issue.number));
    let prs = unit.prs.iter().map(|row| {
        let kind = if row.pr.is_draft { "draft" } else { "pr" };
        format!("{kind} #{}", row.pr.number)
    });
    let merged = unit
        .merged
        .iter()
        .map(|pr| format!("merged #{}", pr.number));
    let todos = unit.todos.iter().map(|(id, todo)| {
        if todo.issue.is_some() {
            format!("from T{id}")
        } else {
            "todo".to_owned()
        }
    });
    let all: Vec<String> = issues
        .chain(closed)
        .chain(prs)
        .chain(merged)
        .chain(todos)
        .collect();
    all.join(", ")
}

fn status_field(rules: &RepoRules) -> &computed::Field {
    let status = rules.computed.get("status");
    status.expect("gh-tui ships the rules of status")
}

fn watched<'a>(
    registry: &Registry,
    keys: &[String],
    items: impl Iterator<Item = Item<'a>>,
    viewer: &str,
    records: &Records,
) -> Vec<(u64, Seen)> {
    let cx = Context {
        viewer,
        now: Timestamp::now(),
        records,
        marks: Vec::new(),
    };
    let seen = items.filter_map(|item| Some((item.number()?, registry.seen(keys, item, &cx))));
    seen.collect()
}

fn who(by: Option<String>) -> String {
    by.or_else(|| std::env::var("USER").ok())
        .unwrap_or_else(|| "unknown".to_owned())
}

static NO_FIELDS: BTreeMap<String, FieldValue> = BTreeMap::new();

fn dot(records: &Records, number: u64) -> &'static str {
    if records.is_unread(number) {
        "●"
    } else {
        " "
    }
}

fn notes(standing: Option<Standing>) -> &'static str {
    match standing {
        Some(Standing::Current(_)) => "noted",
        Some(Standing::Stale(_)) => "stale",
        None => "",
    }
}

/// Drops control characters, so that a title from GitHub cannot send escape sequences to
/// the terminal. ratatui drops them in the TUI the same way. JSON escapes them already.
fn printable(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

#[derive(Serialize)]
struct Listing<'a> {
    repo: &'a str,
    fetched_at: Timestamp,
    #[serde(skip_serializing_if = "Option::is_none")]
    prs: Option<Vec<Entry<'a>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    issues: Option<Vec<IssueEntry<'a>>>,
}

#[derive(Serialize)]
struct Entry<'a> {
    number: u64,
    title: &'a str,
    url: &'a str,
    author: &'a str,
    base: &'a str,
    head: &'a str,
    depends_on: Option<u64>,
    updated_at: Timestamp,
    status: Option<&'a str>,
    unread: bool,
    /// For an unread one, the status it had when you last read it.
    was: Option<&'a str>,
    reviewed_by: Vec<ReviewedBy<'a>>,
    review_requested: &'a [String],
    assignees: &'a [String],
    labels: &'a [String],
    checks: Option<&'static str>,
    threads: ThreadCounts,
    changes_asked: Option<ChangesAsked<'a>>,
    /// Pass this to `note --basis` after reading the pull request in this state.
    basis: String,
    record: Option<RecordOut<'a>>,
    fields: &'a BTreeMap<String, FieldValue>,
}

#[derive(Serialize)]
struct ReviewedBy<'a> {
    login: &'a str,
    state: &'static str,
}

#[derive(Serialize)]
struct ThreadCounts {
    total: u32,
    resolved: u32,
    answered_by_author: u32,
}

#[derive(Serialize)]
struct ChangesAsked<'a> {
    by: &'a str,
    at: Timestamp,
    pushed_since: bool,
    replied_since: bool,
}

#[derive(Serialize)]
struct RecordOut<'a> {
    #[serde(flatten)]
    record: &'a Record,
    stale: bool,
}

#[derive(Serialize)]
struct IssueEntry<'a> {
    number: u64,
    title: &'a str,
    url: &'a str,
    author: &'a str,
    author_on_team: bool,
    created_at: Timestamp,
    updated_at: Timestamp,
    status: Option<&'a str>,
    unread: bool,
    /// For an unread one, the status it had when you last read it.
    was: Option<&'a str>,
    quiet: bool,
    labels: &'a [String],
    assignees: &'a [String],
    milestone: Option<&'a str>,
    thumbs_up: u32,
    comments: u32,
    /// The open pull requests that will close it.
    fixed_by: &'a [u64],
    /// Pass this to `note --basis` after reading the issue in this state.
    basis: String,
    record: Option<RecordOut<'a>>,
    fields: &'a BTreeMap<String, FieldValue>,
}

fn issue_entry<'a>(
    row: &'a IssueRow,
    status: &'a computed::Field,
    cx: &Context<'a>,
) -> IssueEntry<'a> {
    let (issue, records) = (&row.issue, cx.records);
    IssueEntry {
        number: issue.number,
        title: &issue.title,
        url: &issue.url,
        author: &issue.author,
        author_on_team: issue.author_on_team,
        created_at: issue.created_at,
        updated_at: issue.updated_at,
        status: status
            .value(Item::Issue(row), cx)
            .map(|id| status.name_of(id)),
        unread: records.is_unread(issue.number),
        was: records.was(issue.number).map(|id| status.name_of(id)),
        quiet: row.quiet,
        labels: &issue.labels,
        assignees: &issue.assignees,
        milestone: issue.milestone.as_deref(),
        thumbs_up: issue.thumbs_up,
        comments: issue.comment_count,
        fixed_by: &issue.fixes,
        basis: issue_basis(issue),
        record: records.issue_standing(issue).map(|standing| RecordOut {
            record: standing.record(),
            stale: standing.is_stale(),
        }),
        fields: records.fields.get(&issue.number).unwrap_or(&NO_FIELDS),
    }
}

fn entry<'a>(row: &'a Row, status: &'a computed::Field, cx: &Context<'a>) -> Entry<'a> {
    let (pr, records) = (&row.pr, cx.records);
    Entry {
        number: pr.number,
        title: &pr.title,
        url: &pr.url,
        author: &pr.author,
        base: &pr.base,
        head: &pr.head,
        depends_on: row.depends_on,
        updated_at: pr.updated_at,
        status: status.value(Item::Pr(row), cx).map(|id| status.name_of(id)),
        unread: records.is_unread(pr.number),
        was: records.was(pr.number).map(|id| status.name_of(id)),
        reviewed_by: row
            .standing
            .iter()
            .map(|(login, state)| ReviewedBy {
                login,
                state: state.words(),
            })
            .collect(),
        review_requested: &pr.requested,
        assignees: &pr.assignees,
        labels: &pr.labels,
        checks: pr.checks.map(|checks| checks.words()),
        threads: ThreadCounts {
            total: pr.threads.total,
            resolved: pr.threads.resolved,
            answered_by_author: pr.threads.answered,
        },
        changes_asked: row.changes_asked.as_ref().map(|asked| ChangesAsked {
            by: &asked.by,
            at: asked.at,
            pushed_since: asked.pushed,
            replied_since: asked.replied,
        }),
        basis: basis(pr),
        record: records.standing(pr).map(|standing| RecordOut {
            record: standing.record(),
            stale: standing.is_stale(),
        }),
        fields: records.fields.get(&pr.number).unwrap_or(&NO_FIELDS),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printable_drops_escape_sequences() {
        assert_eq!(
            printable("Fix \x1b[2Jthe\u{9b}31m build\x07"),
            "Fix [2Jthe31m build"
        );
    }

    #[test]
    fn list_reads_the_kinds_a_filter_can_pass_and_the_viewer_it_asks_for() {
        let registry = Registry::new([]);
        let reads = |issues, query: Option<&str>| {
            let query = query.map(|query| Query::new(query, &registry).unwrap());
            let Reads {
                prs,
                issues,
                viewer,
            } = reads(issues, query.as_ref());
            (prs, issues, viewer)
        };
        assert_eq!(reads(false, None), (true, false, false));
        assert_eq!(reads(true, None), (false, true, false));
        assert_eq!(reads(false, Some("label:bug")), (true, true, false));
        assert_eq!(reads(false, Some("is:pr label:bug")), (true, false, false));
        assert_eq!(reads(false, Some("is:issue")), (false, true, false));
        assert_eq!(
            reads(false, Some("is:issue involves:@me")),
            (false, true, true)
        );
        assert_eq!(reads(true, Some("label:bug")), (false, true, false));
        assert_eq!(reads(false, Some("is:pr is:issue")), (true, false, false));
    }

    #[test]
    fn list_refuses_live_filters_and_sorts_even_through_unit_rules() {
        let config: Config = toml::from_str(
            r#"
            [field.report]
            options = ["bad"]
            rules = [{ when = "plugin.tests.result:failed", then = "bad" }]
            [field.attention]
            on = "unit"
            options = ["now"]
            rules = [{ when = "pr.report:bad", then = "now" }]
            [view.broken]
            filter = "is:unit attention:now"
            [view.failures]
            filter = "is:pr"
            sort = "-plugin.tests.failures"
        "#,
        )
        .unwrap();
        let repo = "acme/rocket";
        let registry = registry(&config, &config.rules(repo), repo).unwrap();
        assert!(query(None, Some("is:pr"), &registry).is_ok());
        for filter in [
            "plugin.tests.result:failed",
            "pr.REPORT:bad",
            "-has:attention",
        ] {
            let reason = query(None, Some(filter), &registry).unwrap_err();
            assert!(reason.to_string().contains("plugin"), "{reason}");
        }
        for name in ["broken", "failures"] {
            let view = find_view(&config, repo, name).unwrap();
            let reason = query(Some(&view), None, &registry).unwrap_err();
            assert!(reason.to_string().contains("TUI"), "{reason}");
        }
    }

    #[test]
    fn list_view_takes_a_views_filter_and_any_filter_on_top() {
        let config = Config::default();
        let registry = Registry::new([]);
        let mine = find_view(&config, "acme/rocket", "Mine").unwrap();
        assert_eq!(mine.filter, "involves:@me -is:draft");
        let error = find_view(&config, "acme/rocket", "mien").unwrap_err();
        assert_eq!(
            error.to_string(),
            "mien is not a view. The views are work, inbox, my_move, reviewing, mine, stacks, \
             issues."
        );
        let work = find_view(&config, "acme/rocket", "work").unwrap();
        let units = query(Some(&work), Some("role:reviewer"), &registry)
            .unwrap()
            .unwrap();
        assert!(units.only_units(), "listed as list --units does");
        let both = query(Some(&mine), Some("is:pr"), &registry)
            .unwrap()
            .unwrap();
        let only = query(Some(&mine), None, &registry).unwrap().unwrap();
        assert!(!both.can_match(fields::Kind::Issue));
        assert!(only.can_match(fields::Kind::Issue) && only.names_me());
        assert!(query(None, None, &registry).unwrap().is_none());
        let error = query(Some(&mine), Some("efort:3"), &registry).unwrap_err();
        assert!(
            error.to_string().ends_with("\n  efort:3\n  ^^^^^"),
            "points into the filter given: {error}"
        );
    }

    #[test]
    fn a_filter_of_list_reads_the_repositorys_fields_of_your_own() {
        let config: Config = toml::from_str(
            r#"
            [field.effort]
            on = "pr"
            type = "scale"
            min = 1
            max = 5

            [repo."acme/rocket".field.area]
            options = ["ui", "core"]
            "#,
        )
        .unwrap();
        let now = "2026-12-08T09:00:00Z".parse().unwrap();
        let pages = include_str!("../tests/fixtures/rocket.json");
        let snapshot = github::parse("acme/rocket", pages, now).unwrap();
        let rows = rules::rows(&snapshot, &config.rules("acme/rocket"));
        let mut records = Records::default();
        for (number, effort) in [(101, 4), (102, 2), (103, 5)] {
            let value = FieldValue {
                v: effort.into(),
                by: "me".into(),
                at: now,
                basis: String::new(),
                until: "never".into(),
                why: None,
                rules_said: None,
                seen: BTreeMap::new(),
            };
            records.set_field(number, "effort", Some(value));
        }
        let cx = Context {
            viewer: &snapshot.viewer,
            now,
            records: &records,
            marks: Vec::new(),
        };
        let rocket = registry(&config, &config.rules("acme/rocket"), "acme/rocket").unwrap();
        let query = Query::new("is:pr effort:>=3", &rocket).unwrap();
        let passing: Vec<u64> = rows
            .iter()
            .filter(|row| query.matches(Item::Pr(row), &cx))
            .map(|row| row.pr.number)
            .collect();
        assert_eq!(passing, [101, 103]);
        assert!(Query::new("area:ui", &rocket).is_ok());
        let other = registry(&config, &config.rules("acme/other"), "acme/other").unwrap();
        let error = Query::new("area:ui", &other).unwrap_err();
        assert!(error.message.starts_with("area is not a field."), "{error}");
    }

    fn context(records: &Records) -> Context<'_> {
        Context {
            viewer: "me",
            now: "2026-12-08T09:00:00Z".parse().unwrap(),
            records,
            marks: Vec::new(),
        }
    }

    #[test]
    fn the_json_says_what_is_unread_and_what_it_was() {
        let now = "2026-12-08T09:00:00Z".parse().unwrap();
        let pages = include_str!("../tests/fixtures/rocket.json");
        let snapshot = github::parse("acme/rocket", pages, now).unwrap();
        let rules = RepoRules::default();
        let rows = rules::rows(&snapshot, &rules);
        let open: Vec<u64> = snapshot.prs.iter().map(|pr| pr.number).collect();
        let mut records = Records::default();
        let status = |id: &str| Seen::from([(records::STATUS.to_owned(), id.into())]);
        let earlier = [(105, status("author_responded")), (106, status("reviewed"))];
        records.observe(Kind::Pr, &open, &earlier, now);
        let registry = Registry::new([]);
        let watching = Config::default().unread.fields;
        let items = rows.iter().map(Item::Pr);
        let seen = watched(&registry, &watching, items, "me", &records);
        records.observe(Kind::Pr, &open, &seen, now);
        let cx = context(&records);
        let json = |number: u64| {
            let row = rows.iter().find(|row| row.pr.number == number).unwrap();
            serde_json::to_value(entry(row, status_field(&rules), &cx)).unwrap()
        };
        assert_eq!(json(105)["status"], "Changes Requested");
        assert_eq!(json(105)["unread"], true);
        assert_eq!(json(105)["was"], "Author Responded");
        assert_eq!(json(106)["unread"], false);
        assert_eq!(json(106)["was"], serde_json::Value::Null);
        assert_eq!(json(101)["unread"], true, "new since the first read");
        assert_eq!(json(101)["was"], serde_json::Value::Null);
    }

    #[test]
    fn the_json_gives_the_values_of_fields_of_your_own() {
        let now = "2026-12-08T09:00:00Z".parse().unwrap();
        let pages = include_str!("../tests/fixtures/rocket.json");
        let snapshot = github::parse("acme/rocket", pages, now).unwrap();
        let rules = RepoRules::default();
        let rows = rules::rows(&snapshot, &rules);
        let pages = include_str!("../tests/fixtures/issues.json");
        let issues = github::parse_issues("acme/rocket", pages, now).unwrap();
        let issue_rows = rules::issue_rows(&issues, now, 30);
        let mut records = Records::default();
        let value = |v: &str, basis: String| FieldValue {
            v: v.into(),
            by: "me".into(),
            at: now,
            basis,
            until: "change".into(),
            why: Some("Two points have no reply".into()),
            rules_said: None,
            seen: BTreeMap::new(),
        };
        let (pr, issue) = (&rows[0], &issue_rows[0]);
        records.set_field(
            pr.pr.number,
            "addressed",
            Some(value("partly", basis(&pr.pr))),
        );
        let effort = value("3", issue_basis(&issue.issue));
        records.set_field(issue.issue.number, "effort", Some(effort));

        let (status, cx) = (status_field(&rules), context(&records));
        let json = serde_json::to_value(entry(pr, status, &cx)).unwrap();
        assert_eq!(json["fields"]["addressed"]["v"], "partly");
        assert_eq!(
            json["fields"]["addressed"]["why"],
            "Two points have no reply"
        );
        let json = serde_json::to_value(issue_entry(issue, status, &cx)).unwrap();
        assert_eq!(json["fields"]["effort"]["basis"], issue_basis(&issue.issue));
        assert_eq!(json["status"], "Answered", "by its name");
        let json = serde_json::to_value(entry(&rows[1], status, &cx)).unwrap();
        assert_eq!(json["fields"], serde_json::json!({}), "none set");
    }

    #[test]
    fn set_takes_a_number_or_a_filter() {
        let parse = |args: &[&str]| {
            let args = ["gh-tui", "set"].iter().chain(args);
            match Cli::try_parse_from(args).map(|cli| cli.command) {
                Ok(Some(Cmd::Set { number, filter, .. })) => Ok((number, filter)),
                Ok(_) => panic!("not set"),
                Err(e) => Err(e.kind()),
            }
        };
        assert_eq!(parse(&["104", "status=reviewed"]), Ok((Some(104), None)));
        assert_eq!(
            parse(&["--filter", "is:pr label:bug", "status="]),
            Ok((None, Some("is:pr label:bug".to_owned())))
        );
        use clap::error::ErrorKind;
        assert_eq!(
            parse(&["status=reviewed"]),
            Err(ErrorKind::MissingRequiredArgument)
        );
        assert_eq!(
            parse(&["104", "status=x", "--filter", "is:pr"]),
            Err(ErrorKind::ArgumentConflict)
        );
        assert_eq!(
            parse(&["--filter", "is:pr", "status=x", "--basis", "a.0"]),
            Err(ErrorKind::ArgumentConflict)
        );
    }

    #[test]
    fn set_keeps_a_value_set_by_hand_with_what_the_rules_say_and_stops_on_a_change() {
        let now = "2026-12-08T09:00:00Z".parse().unwrap();
        let config = Config::default();
        let rules = config.rules("acme/rocket");
        let fields = stored::fields(&config, "acme/rocket").unwrap();
        let pages = include_str!("../tests/fixtures/rocket.json");
        let snapshot = github::parse("acme/rocket", pages, now).unwrap();
        let rows = rules::rows(&snapshot, &rules);
        let row = rows.iter().find(|row| row.pr.number == 105).unwrap();
        let records = Records::default();
        let cx = Context {
            viewer: &snapshot.viewer,
            now,
            records: &records,
            marks: Vec::new(),
        };
        let setting = |assignment, basis: Option<&str>| Setting {
            assignment,
            basis: basis.map(str::to_owned),
            by: "me".into(),
            until: None,
            why: None,
            at: now,
        };
        let item = Item::Pr(row);
        let (key, value) = stored::kept(
            &fields,
            &rules.computed,
            item,
            &cx,
            setting("Status=Reviewed", None),
        )
        .unwrap();
        let value = value.unwrap();
        assert_eq!((key.as_str(), &value.v), ("status", &"reviewed".into()));
        assert_eq!(value.basis, basis(&row.pr), "the basis it has now");
        assert_eq!(value.until, "change", "the status's own");
        assert_eq!(value.rules_said.as_deref(), Some("changes_requested"));
        assert_eq!(value.seen["decision"], "changes_requested");

        let wrong = |assignment, basis| {
            stored::kept(
                &fields,
                &rules.computed,
                item,
                &cx,
                setting(assignment, basis),
            )
            .unwrap_err()
            .to_string()
        };
        assert_eq!(
            wrong("status=reviewed", Some("aaaaaaa.0")),
            format!(
                "#105 has changed since you read it: its basis is {} now, not aaaaaaa.0. Read \
                 it again before you set it",
                basis(&row.pr)
            )
        );
        assert_eq!(
            wrong("status=needs_reply", None),
            "`needs_reply` is not an option of `status` on a pull request: not_reviewed, \
             review_requested, changes_requested, author_responded, review_addressed, reviewed"
        );
        assert!(
            wrong("status=maybe", None).starts_with(
                "`maybe` is not an option of `status`: not_reviewed, review_requested,"
            )
        );
        assert!(wrong("stage=done", None).starts_with(
            "`stage` is worked out by rules, and has no `manual` setting to set it by hand. \
                 The fields you can set:\n  addressed (yes, partly, no), on pull requests\n  \
                 started (yes or no), on issues\n  status ("
        ));
        let (_, cleared) = stored::kept(
            &fields,
            &rules.computed,
            item,
            &cx,
            setting("status=", None),
        )
        .unwrap();
        assert_eq!(cleared, None);
    }

    #[test]
    fn list_finds_what_is_set_by_hand_and_what_has_ended() {
        let now = "2026-12-08T09:00:00Z".parse().unwrap();
        let config = Config::default();
        let rules = config.rules("acme/rocket");
        let pages = include_str!("../tests/fixtures/rocket.json");
        let snapshot = github::parse("acme/rocket", pages, now).unwrap();
        let rows = rules::rows(&snapshot, &rules);
        let mut records = Records::default();
        for (number, kept) in [(103, "current"), (105, "old"), (106, "agrees")] {
            let row = rows.iter().find(|row| row.pr.number == number).unwrap();
            let (v, basis) = match kept {
                "current" => ("reviewed", basis(&row.pr)),
                "old" => ("reviewed", "aaaaaaa.0".to_owned()),
                _ => ("reviewed", basis(&row.pr)),
            };
            let value = FieldValue {
                v: v.into(),
                by: "me".into(),
                at: now,
                basis,
                until: "change".into(),
                why: None,
                rules_said: None,
                seen: BTreeMap::new(),
            };
            records.set_field(number, "status", Some(value));
        }
        let cx = Context {
            viewer: &snapshot.viewer,
            now,
            records: &records,
            marks: Vec::new(),
        };
        let registry = registry(&config, &rules, "acme/rocket").unwrap();
        let passing = |text: &str| -> Vec<u64> {
            let query = Query::new(text, &registry).unwrap();
            let rows = rows.iter().filter(|row| query.matches(Item::Pr(row), &cx));
            rows.map(|row| row.pr.number).collect()
        };
        assert_eq!(passing("manual:yes"), [103]);
        assert_eq!(passing("manual:stale"), [105], "#105 changed since");
        assert_eq!(
            passing("has:manual"),
            [103, 105],
            "#106 is Reviewed by the rules too"
        );
        assert_eq!(passing("status:reviewed"), [103, 106, 107, 112]);
        let json = |number: u64| {
            let row = rows.iter().find(|row| row.pr.number == number).unwrap();
            serde_json::to_value(entry(row, status_field(&rules), &cx)).unwrap()
        };
        assert_eq!(json(103)["status"], "Reviewed", "set by hand");
        assert_eq!(json(105)["status"], "Changes Requested", "it ended");
    }

    #[test]
    fn a_change_set_makes_is_read_at_once_unless_the_item_was_unread() {
        let now = "2026-12-08T09:00:00Z".parse().unwrap();
        let config = Config::default();
        let rules = config.rules("acme/rocket");
        let pages = include_str!("../tests/fixtures/rocket.json");
        let snapshot = github::parse("acme/rocket", pages, now).unwrap();
        let rows = rules::rows(&snapshot, &rules);
        let registry = registry(&config, &rules, "acme/rocket").unwrap();
        let watching = &config.unread.fields;
        let dir = std::env::temp_dir().join(format!("gh-tui-keep-{}", std::process::id()));
        let path = dir.join("rocket.json");
        let open: Vec<u64> = rows.iter().map(|row| row.pr.number).collect();
        Records::update(&path, |records| {
            let seen = watched(
                &registry,
                watching,
                rows.iter().map(Item::Pr),
                "ann",
                records,
            );
            records.observe(Kind::Pr, &open, &seen, now);
            records.mark(103, false, now);
        })
        .unwrap();
        let watched = Watched {
            registry: &registry,
            watching,
            viewer: "ann",
        };
        let value = |number: u64| {
            let row = rows.iter().find(|row| row.pr.number == number).unwrap();
            let kept = FieldValue {
                v: "reviewed".into(),
                by: "me".into(),
                at: now,
                basis: basis(&row.pr),
                until: "change".into(),
                why: None,
                rules_said: None,
                seen: BTreeMap::new(),
            };
            (Item::Pr(row), "status".to_owned(), Some(kept))
        };
        stored::keep(&path, vec![value(105), value(103)], &watched, now).unwrap();
        let records = Records::load(&path).unwrap();
        assert!(!records.is_unread(105), "you set it");
        assert_eq!(records.inbox[&105].seen["status"], "reviewed");
        assert_eq!(records.was(105), None);
        assert!(records.is_unread(103), "unread before, and still");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
