use std::path::PathBuf;

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use jiff::Timestamp;
use serde::Serialize;

use gh_tui::config::{self, Config};
use gh_tui::github;
use gh_tui::records::{self, ISSUE_BASIS, Record, Records, Verdict, basis, issue_basis};
use gh_tui::rules::{self, IssueRow, Row};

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
    /// Print the open pull requests with their review status, or the open issues with
    /// theirs.
    List {
        /// Print JSON, with the basis token that `note` takes.
        #[arg(long)]
        json: bool,
        /// Only the pull requests whose review someone still has to read.
        #[arg(long, conflicts_with = "issues")]
        needs_reading: bool,
        /// The open issues instead of the pull requests.
        #[arg(long)]
        issues: bool,
    },
    /// Record what you found by reading a pull request's review, or a note on an issue.
    /// Replaces the record it had. Does not use the network.
    Note {
        /// The pull request's or the issue's number.
        pr: u64,
        /// The basis `list --json` or `list --issues --json` gave when you read it.
        #[arg(long, value_name = "TOKEN", required_unless_present = "clear")]
        basis: Option<String>,
        /// What is still outstanding on a pull request. An issue has no verdict.
        #[arg(long)]
        verdict: Option<Verdict>,
        /// A note of a sentence or two.
        #[arg(long)]
        text: Option<String>,
        /// Who read it. The default is $USER.
        #[arg(long, value_name = "NAME")]
        by: Option<String>,
        /// Remove the record.
        #[arg(long, conflicts_with_all = ["basis", "verdict", "text", "by"])]
        clear: bool,
    },
    /// Print, set or clear what a plugin keeps about a pull request. Does not use the
    /// network.
    Data {
        /// The pull request's number.
        pr: u64,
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
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let repo = config::repo(cli.repo.as_deref())?;
    match cli.command {
        None => gh_tui::ui::run(repo, &Config::load(cli.config.as_deref())?),
        Some(Cmd::List {
            json,
            needs_reading,
            issues,
        }) => {
            let config = Config::load(cli.config.as_deref())?;
            if issues {
                list_issues(&repo, &config, json)
            } else {
                list(&repo, &config, json, needs_reading)
            }
        }
        Some(Cmd::Note {
            pr,
            basis,
            verdict,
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
            if basis.starts_with(ISSUE_BASIS) {
                if verdict.is_some() {
                    bail!("an issue has no verdict: give --text alone");
                }
                if text.is_none() {
                    bail!("give --text");
                }
            } else if verdict.is_none() && text.is_none() {
                bail!("give --verdict, --text or both");
            }
            let record = Record {
                note: text.unwrap_or_default(),
                verdict,
                by: by
                    .or_else(|| std::env::var("USER").ok())
                    .unwrap_or_else(|| "unknown".to_owned()),
                at: Timestamp::now(),
                basis,
            };
            Records::update(&path, |records| {
                records.records.insert(pr, record);
            })?;
            Ok(())
        }
        Some(Cmd::Data {
            pr,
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
                    if let Some(data) = records.plugin_data(&plugin, pr) {
                        println!("{data}");
                    }
                    return Ok(());
                }
            };
            Records::update(&path, |records| {
                records.set_plugin_data(&plugin, pr, data);
            })?;
            Ok(())
        }
    }
}

fn list(repo: &str, config: &Config, json: bool, needs_reading: bool) -> Result<()> {
    let snapshot = github::fetch(repo)?;
    let records = Records::load(&records::path(repo)?)?;
    let mut rows = rules::rows(&snapshot, &config.rules(repo));
    if needs_reading {
        rows.retain(|row| records.needs_reading(row));
    }
    if json {
        let listing = Listing {
            repo,
            fetched_at: snapshot.fetched_at,
            prs: rows.iter().map(|row| entry(row, &records)).collect(),
        };
        println!("{}", serde_json::to_string_pretty(&listing)?);
        return Ok(());
    }
    for row in &rows {
        let reading = match records.standing(&row.pr) {
            _ if records.needs_reading(row) => "needs reading",
            Some(standing) if standing.is_stale() => "stale record",
            Some(standing) => standing.record().verdict.map_or("noted", Verdict::words),
            None => "",
        };
        println!(
            "#{:<5} {:<18} {:<20} {:<24} {}",
            row.pr.number,
            row.status.name(),
            reading,
            printable(&row.pr.base),
            printable(&row.pr.title)
        );
    }
    eprintln!("{} pull requests in {repo}", rows.len());
    Ok(())
}

fn list_issues(repo: &str, config: &Config, json: bool) -> Result<()> {
    let issues = github::fetch_issues(repo)?;
    let records = Records::load(&records::path(repo)?)?;
    if !issues.enabled {
        bail!("{repo} has issues turned off on GitHub");
    }
    let rows = rules::issue_rows(&issues, Timestamp::now(), config.quiet_days);
    if json {
        let listing = IssueListing {
            repo,
            fetched_at: issues.fetched_at,
            issues: rows.iter().map(|row| issue_entry(row, &records)).collect(),
        };
        println!("{}", serde_json::to_string_pretty(&listing)?);
        return Ok(());
    }
    for row in &rows {
        let note = match records.issue_standing(&row.issue) {
            Some(standing) if standing.is_stale() => "stale note",
            Some(_) => "noted",
            None => "",
        };
        println!(
            "#{:<5} {:<12} {:<6} {:<10} {}",
            row.issue.number,
            row.status.name(),
            if row.quiet { "quiet" } else { "" },
            note,
            printable(&row.issue.title)
        );
    }
    eprintln!("{} issues in {repo}", rows.len());
    Ok(())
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
    prs: Vec<Entry<'a>>,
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
    status: &'static str,
    reviewed_by: Vec<ReviewedBy<'a>>,
    review_requested: &'a [String],
    assignees: &'a [String],
    labels: &'a [String],
    checks: Option<&'static str>,
    threads: ThreadCounts,
    changes_asked: Option<ChangesAsked<'a>>,
    needs_reading: bool,
    /// Pass this to `note --basis` after reading the pull request in this state.
    basis: String,
    record: Option<RecordOut<'a>>,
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
struct IssueListing<'a> {
    repo: &'a str,
    fetched_at: Timestamp,
    issues: Vec<IssueEntry<'a>>,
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
    status: &'static str,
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
}

fn issue_entry<'a>(row: &'a IssueRow, records: &'a Records) -> IssueEntry<'a> {
    let issue = &row.issue;
    IssueEntry {
        number: issue.number,
        title: &issue.title,
        url: &issue.url,
        author: &issue.author,
        author_on_team: issue.author_on_team,
        created_at: issue.created_at,
        updated_at: issue.updated_at,
        status: row.status.name(),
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
    }
}

fn entry<'a>(row: &'a Row, records: &'a Records) -> Entry<'a> {
    let pr = &row.pr;
    Entry {
        number: pr.number,
        title: &pr.title,
        url: &pr.url,
        author: &pr.author,
        base: &pr.base,
        head: &pr.head,
        depends_on: row.depends_on,
        updated_at: pr.updated_at,
        status: row.status.name(),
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
        needs_reading: records.needs_reading(row),
        basis: basis(pr),
        record: records.standing(pr).map(|standing| RecordOut {
            record: standing.record(),
            stale: standing.is_stale(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::printable;

    #[test]
    fn printable_drops_escape_sequences() {
        assert_eq!(
            printable("Fix \x1b[2Jthe\u{9b}31m build\x07"),
            "Fix [2Jthe31m build"
        );
    }
}
