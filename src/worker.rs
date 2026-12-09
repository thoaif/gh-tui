//! The TUI's background thread. It reads GitHub when asked and at a set interval, and
//! watches the records file for writes from the command line.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use crate::github;
use crate::model::Snapshot;
use crate::records::{self, Records};

/// How often the records file is checked for a change.
const RECORDS_CHECK: Duration = Duration::from_secs(2);

pub enum Event {
    /// A read of GitHub has started.
    Fetching,
    Loaded(Result<Snapshot, String>),
    /// The records file changed.
    Records(Result<Records, String>),
}

pub struct Worker {
    requests: Sender<()>,
    events: Receiver<Event>,
}

impl Worker {
    /// Starts the thread, which reads GitHub at once. `wake` is called after every event,
    /// to make the interface take it.
    pub fn spawn(
        repo: String,
        records_path: PathBuf,
        refresh_every: Option<Duration>,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        let (requests, wanted) = mpsc::channel();
        let (send, events) = mpsc::channel();
        std::thread::spawn(move || {
            let emit = |event| {
                let sent = send.send(event).is_ok();
                wake();
                sent
            };
            let mut records_seen = records::modified(&records_path);
            let mut fetched: Option<Instant> = None;
            let mut requested = true;
            loop {
                let due = fetched
                    .zip(refresh_every)
                    .is_some_and(|(at, every)| at.elapsed() >= every);
                if requested || due {
                    emit(Event::Fetching);
                    let loaded = github::fetch(&repo).map_err(|e| format!("{e:#}"));
                    fetched = Some(Instant::now());
                    if !emit(Event::Loaded(loaded)) {
                        return;
                    }
                }
                let modified = records::modified(&records_path);
                if modified != records_seen {
                    records_seen = modified;
                    let records = Records::load(&records_path).map_err(|e| format!("{e:#}"));
                    if !emit(Event::Records(records)) {
                        return;
                    }
                }
                requested = match wanted.recv_timeout(RECORDS_CHECK) {
                    Ok(()) => {
                        // Several presses of the refresh key are one request.
                        while wanted.try_recv().is_ok() {}
                        true
                    }
                    Err(RecvTimeoutError::Timeout) => false,
                    Err(RecvTimeoutError::Disconnected) => return,
                };
            }
        });
        Self { requests, events }
    }

    /// Asks for a read of GitHub now.
    pub fn refresh(&self) {
        let _ = self.requests.send(());
    }

    /// The events that have arrived since the last call.
    pub fn events(&self) -> impl Iterator<Item = Event> + '_ {
        self.events.try_iter()
    }
}
