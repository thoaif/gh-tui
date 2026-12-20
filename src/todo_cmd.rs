use anyhow::{Context as _, Result};
use clap::Subcommand;
use jiff::Timestamp;
use serde::Serialize;

use gh_tui::records::{self, Records, Todo};
use gh_tui::{github, todo};

use crate::printable;

#[derive(Subcommand)]
pub enum TodoCmd {
    /// Add a todo and print its id.
    Add {
        title: String,
        #[arg(long, default_value = "")]
        note: String,
        /// Defaults to the login in gh's local config, then @me.
        #[arg(long, value_name = "NAME")]
        by: Option<String>,
    },
    /// Print open todos.
    List {
        /// Include done todos and those linked to issues.
        #[arg(long)]
        all: bool,
        /// Include the note, author and timestamps as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Mark a todo done.
    Done {
        #[arg(value_parser = todo_id)]
        id: u64,
        /// Reopen it instead.
        #[arg(long)]
        undo: bool,
    },
    /// Change a title, a note or both. An empty note clears it.
    Edit {
        #[arg(value_parser = todo_id)]
        id: u64,
        #[arg(long, required_unless_present = "note")]
        title: Option<String>,
        #[arg(long)]
        note: Option<String>,
    },
    /// Remove a local todo. Leaves any linked issue and its note alone.
    Remove {
        #[arg(value_parser = todo_id)]
        id: u64,
    },
    /// Open an issue on GitHub with the todo's title and note and print its number.
    Issue {
        #[arg(value_parser = todo_id)]
        id: u64,
    },
    /// Link a todo to an existing issue by number.
    Link {
        #[arg(value_parser = todo_id)]
        id: u64,
        #[arg(required_unless_present = "remove")]
        issue: Option<u64>,
        /// Remove the link. Keeps the issue's note.
        #[arg(long, conflicts_with = "issue")]
        remove: bool,
    },
}

fn todo_id(text: &str) -> Result<u64, &'static str> {
    text.strip_prefix('T')
        .filter(|s| !s.starts_with('0') && s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse().ok())
        .ok_or("give a todo id such as T3")
}

impl TodoCmd {
    pub fn run(self, repo: &str) -> Result<()> {
        let path = records::path(repo)?;
        match self {
            Self::Add { title, note, by } => {
                let by = by
                    .or_else(|| github::account().map(|account| account.login().to_owned()))
                    .unwrap_or_else(|| "@me".into());
                let (_, id) = todo::add(&path, title, note, by, Timestamp::now())?;
                println!("T{id}");
            }
            Self::List { all, json } => list(&Records::load(&path)?, all, json)?,
            Self::Done { id, undo } => {
                todo::done(&path, id, (!undo).then(Timestamp::now))?;
            }
            Self::Edit { id, title, note } => {
                todo::edit(&path, id, title, note)?;
            }
            Self::Remove { id } => {
                todo::remove(&path, id)?;
            }
            Self::Issue { id } => {
                let records = Records::load(&path)?;
                let todo = records
                    .todos
                    .get(&id)
                    .with_context(|| format!("no todo T{id}"))?;
                let (_, issue) =
                    todo::create_issue(&path, repo, id, todo, &todo.title, &todo.note)?;
                println!("{}", issue.number);
            }
            Self::Link { id, issue, .. } => {
                todo::link(&path, id, issue)?;
            }
        }
        Ok(())
    }
}

fn list(records: &Records, all: bool, json: bool) -> Result<()> {
    #[derive(Serialize)]
    struct Entry<'a> {
        id: String,
        #[serde(flatten)]
        todo: &'a Todo,
    }
    let entries = records
        .todos
        .iter()
        .filter(|(_, todo)| all || (todo.done.is_none() && todo.issue.is_none()))
        .map(|(id, todo)| Entry {
            id: format!("T{id}"),
            todo,
        });
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&entries.collect::<Vec<_>>())?
        );
    } else {
        for Entry { id, todo } in entries {
            let state = match todo.issue {
                Some(issue) => format!("#{issue}"),
                None if todo.done.is_some() => "Done".to_owned(),
                None => "Todo".to_owned(),
            };
            println!("{id}\t{state}\t{}", printable(&todo.title));
        }
    }
    Ok(())
}
