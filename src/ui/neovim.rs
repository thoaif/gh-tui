//! The note tabs of an item's page drawn by an embedded Neovim, when the config's `neovim`
//! names a command: one Neovim per page, started when the page opens, with a buffer for
//! each note. Neovim has every key on a note's tab; it calls back for Tab, Shift+Tab and Esc
//! in normal mode. Without the setting, or when Neovim cannot start or ends, gh-tui draws
//! the notes, and the bottom row says why.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use ratatui::Frame;
use ratatui::crossterm::event::{KeyEvent, MouseEvent};
use ratatui::layout::{Position, Rect};

use super::page::Open;
use super::{App, Tone};
use crate::nvim::{self, Event, Nvim};

/// What draws the note tabs of a page.
pub(super) enum Drawer {
    /// Neovim is starting, on a thread of its own.
    Starting(Receiver<Result<Nvim, String>>),
    Running {
        nvim: Box<Nvim>,
        /// The file it shows.
        shown: Option<PathBuf>,
        /// Where its grid was drawn last, for the mouse.
        area: Option<Rect>,
    },
    /// Neovim could not start, or it ended, and why. gh-tui draws the notes.
    Gone(String),
}

impl App {
    /// Starts the Neovim the config names for the page that has just opened: at once
    /// without a terminal, as in a headless render, else in the background.
    pub(super) fn start_neovim(&mut self) {
        let Some(command) = self.neovim.clone().filter(|_| !self.alone) else {
            return;
        };
        let light = self.preview_light;
        let drawer = if self.live {
            let (send, receive) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = send.send(Nvim::start(&command, 80, 24, light, &nvim::terminal()));
            });
            Drawer::Starting(receive)
        } else {
            match Nvim::start(&command, 80, 24, light, &nvim::terminal()) {
                Ok(nvim) => Drawer::Running {
                    nvim: Box::new(nvim),
                    shown: None,
                    area: None,
                },
                Err(why) => Drawer::Gone(why),
            }
        };
        if let Some(page) = &mut self.page {
            page.drawer = Some(drawer);
        }
    }

    /// Takes what the page's Neovim has done: started, drawn, moved its cursor, asked for
    /// another tab or the list, or ended.
    pub(super) fn take_neovim_events(&mut self) {
        let Some(drawer) = self.page.as_mut().and_then(|page| page.drawer.as_mut()) else {
            return;
        };
        if let Drawer::Starting(receive) = drawer {
            let started = match receive.try_recv() {
                Ok(started) => started,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Err("Neovim did not start".to_owned()),
            };
            *drawer = match started {
                Ok(nvim) => Drawer::Running {
                    nvim: Box::new(nvim),
                    shown: None,
                    area: None,
                },
                Err(why) => Drawer::Gone(why),
            };
            if let Drawer::Gone(why) = drawer {
                let why = format!("Neovim: {why}");
                self.toast(why, Tone::Bad);
                return;
            }
        }
        let Some(Drawer::Running { nvim, .. }) =
            self.page.as_mut().and_then(|page| page.drawer.as_mut())
        else {
            return;
        };
        for event in nvim.events() {
            match event {
                Event::Tab { back } => self.step_page(if back { -1 } else { 1 }),
                Event::Back => self.close_page(),
                Event::Cursor { line, .. } => {
                    if let Some(file) = self.page.as_mut().and_then(|page| page.open_file_mut()) {
                        file.cursor = Some(line);
                    }
                }
                Event::Exited(why) => {
                    if let Some(page) = &mut self.page {
                        page.drawer = Some(Drawer::Gone(why.clone()));
                    }
                    self.toast(format!("Neovim: {why}"), Tone::Bad);
                }
                Event::Redrawn | Event::Mode(_) => {}
            }
            if self.page.is_none() {
                return;
            }
        }
    }

    /// The page's Neovim, while it runs and a note's tab is open.
    fn neovim_on_note(&mut self) -> Option<&mut Nvim> {
        let page = self.page.as_mut()?;
        if !matches!(page.open, Open::File(_)) {
            return None;
        }
        match page.drawer.as_mut()? {
            Drawer::Running { nvim, .. } => Some(nvim),
            _ => None,
        }
    }

    /// Whether the page's Neovim draws the open tab.
    pub(super) fn neovim_draws(&self) -> bool {
        self.page.as_ref().is_some_and(|page| {
            matches!(page.open, Open::File(_))
                && matches!(page.drawer, Some(Drawer::Running { .. }))
        })
    }

    /// Why gh-tui draws the notes although the config names a Neovim.
    pub(super) fn neovim_gone(&self) -> Option<&str> {
        match self.page.as_ref()?.drawer.as_ref()? {
            Drawer::Gone(why) => Some(why),
            _ => None,
        }
    }

    /// The mode the page's Neovim is in, such as "NORMAL".
    pub(super) fn neovim_mode(&self) -> Option<String> {
        match self.page.as_ref()?.drawer.as_ref()? {
            Drawer::Running { nvim, .. } => Some(nvim.mode().to_uppercase()),
            _ => None,
        }
    }

    /// Gives the key to Neovim when it draws the open tab.
    pub(super) fn neovim_key(&mut self, key: KeyEvent) -> bool {
        match self.neovim_on_note() {
            Some(nvim) => {
                nvim.key(key);
                true
            }
            None => false,
        }
    }

    /// Gives pasted text to Neovim when it draws the open tab.
    pub(super) fn neovim_paste(&mut self, text: &str) -> bool {
        match self.neovim_on_note() {
            Some(nvim) => {
                nvim.paste(text);
                true
            }
            None => false,
        }
    }

    /// Gives a click, a drag or the wheel over Neovim's grid to it.
    pub(super) fn neovim_mouse(&mut self, mouse: MouseEvent) -> bool {
        let Some(page) = &mut self.page else {
            return false;
        };
        if !matches!(page.open, Open::File(_)) {
            return false;
        }
        let Some(Drawer::Running {
            nvim,
            area: Some(area),
            ..
        }) = &mut page.drawer
        else {
            return false;
        };
        if !area.contains(Position::new(mouse.column, mouse.row)) {
            return false;
        }
        nvim.mouse(mouse, mouse.row - area.y, mouse.column - area.x);
        true
    }

    /// Sets Neovim's `background` with the page's flavour.
    pub(super) fn neovim_background(&mut self, light: bool) {
        if let Some(Drawer::Running { nvim, .. }) =
            self.page.as_mut().and_then(|page| page.drawer.as_mut())
        {
            nvim.set_background(light);
        }
    }

    /// Puts Neovim's cursor on `line` of the open note, at the top of its window.
    pub(super) fn neovim_go_to(&mut self, line: usize) -> bool {
        match self.neovim_on_note() {
            Some(nvim) => {
                nvim.go_to_line(line);
                true
            }
            None => false,
        }
    }

    /// Draws note `index` with Neovim in `area`: shows its file, at the size of `area`.
    pub(super) fn render_neovim(&mut self, frame: &mut Frame, index: usize, area: Rect) {
        let Some(page) = &mut self.page else {
            return;
        };
        let path = page.files[index].path.clone();
        let Some(Drawer::Running {
            nvim,
            shown,
            area: drawn,
        }) = &mut page.drawer
        else {
            return;
        };
        nvim.resize(area.width, area.height);
        if shown.as_ref() != Some(&path) {
            nvim.show(&path);
            *shown = Some(path);
        }
        *drawn = Some(area);
        nvim.render(area, frame.buffer_mut());
    }

    /// What Neovim wrote for the terminal since the last frame, such as pictures, to write
    /// after it.
    pub(super) fn neovim_sent(&mut self) -> Vec<Vec<u8>> {
        match self.page.as_mut().and_then(|page| page.drawer.as_mut()) {
            Some(Drawer::Running { nvim, .. }) => nvim.take_sent(),
            _ => Vec::new(),
        }
    }

    /// Whether the page has a Neovim that may draw at any moment, so that the loop looks
    /// often.
    pub(super) fn neovim_busy(&self) -> bool {
        self.page.as_ref().is_some_and(|page| {
            matches!(
                page.drawer,
                Some(Drawer::Running { .. } | Drawer::Starting(_))
            )
        })
    }
}
