use std::fs::File;
use std::io::Write;

use super::{Action, App, Confirm, Edit, Editor, Id, Key, Tone};
use crate::model::Issue;
use crate::records::{Records, Todo};
use crate::rules::IssueRow;
use crate::todo;

impl App {
    pub(super) fn selected_todo(&self) -> Option<(u64, &Todo)> {
        if self.page.is_some() {
            return None;
        }
        let Key::Todo(id) = self.here().selected?.key else {
            return None;
        };
        let todo = self.records.todos.get(&id)?;
        todo.issue.is_none().then_some((id, todo))
    }

    pub(super) fn edit_todo(&mut self, action: Action) {
        let Some((id, todo)) = self.selected_todo() else {
            return;
        };
        self.editor = Some(if action == Action::Note {
            Editor::todo(Edit::TodoNote(id, todo.note.clone()))
        } else {
            Editor::todo(Edit::Title(id, todo.title.clone()))
        });
    }

    pub(super) fn save_todo(&mut self, editor: Editor) {
        let path = &self.records_path;
        let text = editor.note.text();
        let result = match editor.edit {
            Edit::Add => {
                let (title, note) = text.split_once('\n').unwrap_or((text, ""));
                todo::add(
                    path,
                    title.trim().into(),
                    note.trim().into(),
                    if self.viewer.is_empty() {
                        "@me".into()
                    } else {
                        self.viewer.clone()
                    },
                    self.now(),
                )
            }
            Edit::Title(id, ref old) => {
                todo::edit_checked(path, id, Some(text.trim().into()), None, Some(old))
                    .map(|r| (r, id))
            }
            Edit::TodoNote(id, ref old) => {
                todo::edit_checked(path, id, None, Some(text.trim().into()), Some(old))
                    .map(|r| (r, id))
            }
            Edit::Note { .. } => unreachable!(),
        };
        match result {
            Ok((records, id)) => {
                self.records = records;
                self.regroup();
                let selected = Id::unit(Key::Todo(id));
                if self.order().contains(&selected) {
                    self.select(selected);
                } else {
                    self.keep_chosen_listed(Some(selected));
                    self.toast(format!("Saved T{id} outside this filter"), Tone::Good);
                }
            }
            Err(error) => {
                self.editor = Some(editor);
                self.toast(format!("{error:#}"), Tone::Bad);
            }
        }
    }

    pub(super) fn toggle_todo(&mut self) {
        let Some((id, todo)) = self.selected_todo() else {
            return;
        };
        let done = todo.done.is_none().then(|| self.now());
        match todo::done(&self.records_path, id, done) {
            Ok(records) => {
                self.records = records;
                self.regroup();
                self.keep_chosen_listed(Some(Id::unit(Key::Todo(id))));
            }
            Err(error) => self.toast(format!("{error:#}"), Tone::Bad),
        }
    }

    pub(super) fn draft_issue(&mut self) {
        let Some((id, todo)) = self.selected_todo() else {
            return;
        };
        if todo.done.is_some() {
            self.toast(format!("Reopen T{id} with x first"), Tone::Info);
            return;
        }
        if self.creating.is_some() {
            self.toast("An issue is already being created".into(), Tone::Info);
            return;
        }
        self.edit_external(super::ExternalEdit::Issue(id, todo.clone()));
    }

    pub(super) fn edit_issue(&mut self, id: u64, todo: Todo) {
        let path = std::env::temp_dir().join(format!(
            "gh-tui-{}-T{id}-{}.md",
            std::process::id(),
            self.now().as_nanosecond()
        ));
        let mut options = File::options();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let write = options.open(&path).and_then(|mut file| {
            let result = writeln!(file, "{}\n\n{}", todo.title, todo.note);
            if result.is_err() {
                let _ = std::fs::remove_file(&path);
            }
            result
        });
        if let Err(e) = write {
            self.toast(format!("Cannot write the issue draft. {e}"), Tone::Bad);
            return;
        }
        let draft = self.run_editor(&path).and_then(|()| {
            std::fs::read_to_string(&path).map_err(|e| format!("Cannot read the issue draft. {e}"))
        });
        let _ = std::fs::remove_file(&path);
        let text = match draft {
            Ok(text) => text.replace("\r\n", "\n"),
            Err(error) => return self.toast(error, Tone::Bad),
        };
        let (title, body) = text.split_once('\n').unwrap_or((&text, ""));
        let title = title.trim();
        if title.is_empty() {
            self.toast("No title. The todo is unchanged.".into(), Tone::Info);
            return;
        }
        let body = body.strip_prefix('\n').unwrap_or(body);
        let body = body.strip_suffix('\n').unwrap_or(body);
        self.confirm = Some(Confirm::Issue {
            id,
            expected: todo,
            title: title.into(),
            body: body.into(),
            scroll: 0,
        });
    }

    pub(super) fn create_issue(&mut self, id: u64, expected: Todo, title: String, body: String) {
        if let Some(worker) = &self.worker {
            if !worker.create_issue(id, expected, title, body) {
                self.toast(
                    "Could not send the issue to the background worker".into(),
                    Tone::Bad,
                );
                return;
            }
            self.creating = Some(super::Creating {
                id,
                asked_to_quit: false,
            });
        }
        self.toast(format!("Creating an issue from T{id}…"), Tone::Info);
    }

    /// A CLI-created issue can be missing from the last read.
    pub(super) fn follow_todo_links(&mut self, records: &Records) {
        let mut missing = None;
        for (&id, todo) in &records.todos {
            let Some(number) = todo.issue else { continue };
            if self
                .creating
                .as_ref()
                .is_some_and(|request| request.id == id)
                || self.records.todos.get(&id).and_then(|todo| todo.issue) == Some(number)
            {
                continue;
            }
            if self.issue_row(number).is_none() {
                missing = Some((id, number));
            }
            self.follow_todo(id, number);
        }
        if let Some((id, number)) = missing {
            self.toast(format!("Linked T{id} to #{number}"), Tone::Info);
            if self.issues_asked
                && let Some(worker) = &self.worker
            {
                worker.want_issues();
            }
        }
    }

    fn follow_todo(&mut self, id: u64, number: u64) {
        for tab in &mut self.tabs {
            if tab.selected == Some(Id::unit(Key::Todo(id))) {
                tab.selected = Some(Id::unit(Key::GitHub(number)));
            }
        }
    }

    pub(super) fn created(&mut self, id: u64, result: Result<(Records, Issue), String>) {
        self.creating = None;
        let (records, issue) = match result {
            Ok(created) => created,
            Err(error) => return self.toast(format!("T{id} — {error}"), Tone::Bad),
        };
        let number = issue.number;
        self.records = records;
        let row = IssueRow {
            issue,
            quiet: false,
        };
        match self
            .issue_rows
            .binary_search_by_key(&number, |row| row.issue.number)
        {
            Ok(at) => self.issue_rows[at] = row,
            Err(at) => self.issue_rows.insert(at, row),
        }
        if let Some((kind, seen)) = self.watched_one(number) {
            let now = self.now();
            self.update_records(|records| {
                // Keep the first full read of issues from flagging every other issue as new.
                if records.inbox.values().any(|item| item.kind == kind) {
                    records.set_here(number, kind, seen, now);
                }
            });
        }
        self.regroup();
        self.follow_todo(id, number);
        self.keep_chosen_listed(self.here().selected);
        self.toast(format!("Opened #{number} from T{id}"), Tone::Good);
    }
}
