//! Local todos shared by the TUI and the command line. Only `create_issue` contacts GitHub.

use std::fs::File;
use std::path::Path;

use anyhow::{Context as _, Result, bail, ensure};
use jiff::Timestamp;

use crate::github;
use crate::model::Issue;
use crate::records::{self, Record, Records, Todo};

fn check_title(title: &str) -> Result<()> {
    ensure!(
        !title.trim().is_empty() && !title.contains(['\n', '\r']),
        "give a nonempty title on one line"
    );
    Ok(())
}

pub fn add(
    path: &Path,
    title: String,
    note: String,
    by: String,
    now: Timestamp,
) -> Result<(Records, u64)> {
    check_title(&title)?;
    ensure!(!by.trim().is_empty(), "give a name for the todo's author");
    let records = Records::try_update(path, |records| {
        let last = records.todos.keys().next_back().copied().unwrap_or(0);
        let id = records.next_todo.max(last.saturating_add(1));
        records.next_todo = id.checked_add(1).context("no more todo ids")?;
        records.todos.insert(
            id,
            Todo {
                title,
                note,
                by,
                at: now,
                done: None,
                issue: None,
            },
        );
        Ok(())
    })?;
    let id = records.next_todo - 1;
    Ok((records, id))
}

/// Only this todo is locked while GitHub answers.
fn lock(path: &Path, id: u64) -> Result<File> {
    let file = records::lock_file(&path.with_extension(format!("json.T{id}.lock")))?;
    file.try_lock()
        .with_context(|| format!("T{id} is being changed"))?;
    Ok(file)
}

fn unlinked(records: &mut Records, id: u64) -> Result<&mut Todo> {
    let todo = records
        .todos
        .get_mut(&id)
        .with_context(|| format!("no todo T{id}"))?;
    if let Some(issue) = todo.issue {
        bail!("T{id} is already linked to #{issue}");
    }
    Ok(todo)
}

pub fn edit(path: &Path, id: u64, title: Option<String>, note: Option<String>) -> Result<Records> {
    edit_checked(path, id, title, note, None)
}

pub(crate) fn edit_checked(
    path: &Path,
    id: u64,
    title: Option<String>,
    note: Option<String>,
    original: Option<&str>,
) -> Result<Records> {
    let _lock = lock(path, id)?;
    Records::try_update(path, |records| {
        let todo = unlinked(records, id)?;
        if let Some(original) = original {
            let current = if title.is_some() {
                &todo.title
            } else {
                &todo.note
            };
            ensure!(
                original == current,
                "T{id} changed. Reopen it to see the new text."
            );
        }
        if let Some(title) = title {
            check_title(&title)?;
            todo.title = title;
        }
        if let Some(note) = note {
            todo.note = note;
        }
        Ok(())
    })
}

pub fn done(path: &Path, id: u64, done: Option<Timestamp>) -> Result<Records> {
    let _lock = lock(path, id)?;
    Records::try_update(path, |records| {
        let todo = unlinked(records, id)?;
        if todo.done.is_some() != done.is_some() {
            todo.done = done;
        }
        Ok(())
    })
}

pub fn remove(path: &Path, id: u64) -> Result<Records> {
    let _lock = lock(path, id)?;
    Records::try_update(path, |records| {
        records
            .todos
            .remove(&id)
            .with_context(|| format!("no todo T{id}"))?;
        Ok(())
    })
}

pub fn link(path: &Path, id: u64, issue: Option<u64>) -> Result<Records> {
    let _lock = lock(path, id)?;
    Records::try_update(path, |records| {
        if let Some(number) = issue {
            return attach(records, id, number);
        }
        let todo = records
            .todos
            .get_mut(&id)
            .with_context(|| format!("no todo T{id}"))?;
        todo.issue = None;
        Ok(())
    })
}

fn open(records: &mut Records, id: u64) -> Result<&mut Todo> {
    let todo = unlinked(records, id)?;
    ensure!(todo.done.is_none(), "T{id} is done. Undo that first.");
    Ok(todo)
}

fn attach(records: &mut Records, id: u64, issue: u64) -> Result<()> {
    ensure!(issue > 0, "give a positive issue number");
    let known_pr = records
        .inbox
        .get(&issue)
        .is_some_and(|item| item.kind == records::Kind::Pr)
        || records.links.contains_key(&issue)
        || records
            .records
            .get(&issue)
            .is_some_and(|note| !records::is_issue_basis(&note.basis));
    ensure!(!known_pr, "#{issue} is a pull request");
    if let Some((other, _)) = records
        .todos
        .iter()
        .find(|(_, todo)| todo.issue == Some(issue))
    {
        bail!("#{issue} is already linked to T{other}");
    }
    let todo = open(records, id)?;
    todo.issue = Some(issue);
    if todo.note.is_empty() {
        return Ok(());
    }
    let note = Record {
        note: todo.note.clone(),
        by: todo.by.clone(),
        at: todo.at,
        basis: "issue.0".to_owned(),
    };
    if let Some(existing) = records.records.get_mut(&issue) {
        // A re-link must not append the same note again, even over multiple paragraphs.
        let kept = format!("\n\n{}\n\n", existing.note);
        if !kept.contains(&format!("\n\n{}\n\n", note.note)) {
            existing.note.push_str("\n\n");
            existing.note.push_str(&note.note);
        }
    } else {
        records.records.insert(issue, note);
    }
    Ok(())
}

/// The edited public text can differ from the private todo in `expected`.
pub fn create_issue(
    path: &Path,
    repo: &str,
    id: u64,
    expected: &Todo,
    title: &str,
    body: &str,
) -> Result<(Records, Issue)> {
    check_title(title)?;
    let _lock = lock(path, id)?;
    let mut before = Records::load(path)?;
    ensure!(
        open(&mut before, id)? == expected,
        "T{id} changed. Read it again first."
    );
    drop(before);
    let issue = github::create_issue(repo, title, body)?;
    let number = issue.number;
    let records = Records::try_update(path, |records| {
        ensure!(records.todos.get(&id) == Some(expected), "T{id} changed");
        attach(records, id, number)
    }).with_context(|| format!(
        "Opened #{number} but could not save the link. Run `gh-tui -R {repo} todo link T{id} {number}`"
    ))?;
    Ok((records, issue))
}
