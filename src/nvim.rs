//! An embedded Neovim, which draws the notes on the item page with the user's own Neovim:
//! its keys, its config and its pictures.
//!
//! gh-tui starts the command the config names with `--embed` and attaches to it as a UI
//! with `ext_linegrid`, as Neovide does. A thread reads Neovim's msgpack-RPC and sends
//! what it reads over a channel, as [`crate::plugins`] does with plugins; [`Nvim::events`]
//! takes it, keeps the grid of cells Neovim draws, and says what the page must act on.
//! [`Nvim::render`] copies the grid into the page, cell by cell.
//!
//! Neovim writes what is meant for the terminal itself, such as kitty's picture commands,
//! with `nvim_ui_send`. gh-tui answers the queries among it in the terminal's place, so
//! that no answer reaches gh-tui's own input as keys, and hands the rest to the page to
//! write after it draws: [`Nvim::take_sent`].

use std::borrow::Cow;
use std::collections::HashMap;
use std::io::{BufRead as _, BufReader, ErrorKind, Write as _};
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use rmpv::Value;

/// How long Neovim may take to start, through the user's config.
const STARTUP: Duration = Duration::from_secs(3);
/// How long Neovim may take to quit before it is killed.
const QUIT: Duration = Duration::from_millis(300);
/// How long to wait for the status of a Neovim that has closed its output.
const ENDING: Duration = Duration::from_millis(100);

/// Neovim's own frame, which the page draws instead: no status line, command line, ruler or
/// line numbers, and long lines wrapped at a word.
const CHROME: &str = "set laststatus=0 cmdheight=0 noruler noshowmode nonumber norelativenumber \
    signcolumn=no fillchars=eob:\\  shortmess+=IF linebreak breakindent";

/// Maps the keys that call back to gh-tui, and tells it the cursor line and the window's top
/// line as they change. A file shown again opens where it was left. It runs once Neovim has
/// started, after the config's own mappings, and then says it is ready. Its argument is
/// gh-tui's channel.
const SETUP: &str = r#"
local chan = ...
local function send(...)
  vim.rpcnotify(chan, 'gh_tui', ...)
end
local function setup()
  vim.keymap.set('n', '<Tab>', function() send('tab', false) end, { desc = 'gh-tui: next tab' })
  vim.keymap.set('n', '<S-Tab>', function() send('tab', true) end, { desc = 'gh-tui: tab before' })
  vim.keymap.set('n', '<Esc>', function() send('back') end, { desc = 'gh-tui: back to the list' })
  local group = vim.api.nvim_create_augroup('gh_tui', {})
  vim.api.nvim_create_autocmd('BufLeave', {
    group = group,
    callback = function() vim.b.gh_tui_view = vim.fn.winsaveview() end,
  })
  vim.api.nvim_create_autocmd('BufEnter', {
    group = group,
    callback = function()
      if vim.b.gh_tui_view then vim.fn.winrestview(vim.b.gh_tui_view) end
    end,
  })
  vim.api.nvim_create_autocmd({ 'BufEnter', 'CursorMoved', 'CursorMovedI', 'WinScrolled' }, {
    group = group,
    callback = function() send('cursor', vim.fn.line('.'), vim.fn.line('w0')) end,
  })
  send('ready')
end
if vim.v.vim_did_enter == 1 then
  setup()
else
  vim.api.nvim_create_autocmd('VimEnter', {
    once = true,
    callback = function() vim.schedule(setup) end,
  })
end
"#;

/// Shows the file at the absolute path given: its buffer when it has one, or else a new one.
const SHOW: &str = r#"
local path = ...
for _, buf in ipairs(vim.api.nvim_list_bufs()) do
  if vim.api.nvim_buf_is_loaded(buf) and vim.api.nvim_buf_get_name(buf) == path then
    vim.api.nvim_set_current_buf(buf)
    return
  end
end
vim.cmd.edit(vim.fn.fnameescape(path))
"#;

/// Puts the cursor on the line given, at the top of the window.
const GO_TO_LINE: &str = r#"
local line = math.max(1, math.min(..., vim.api.nvim_buf_line_count(0)))
vim.api.nvim_win_set_cursor(0, { line, 0 })
vim.cmd('normal! zt')
"#;

/// What the page must act on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Neovim drew a new screen.
    Redrawn,
    /// The mode changed, such as to "insert" or "visual".
    Mode(String),
    /// Tab or Shift+Tab in normal mode: the next tab, or the one before.
    Tab { back: bool },
    /// Esc in normal mode: back to the list.
    Back,
    /// The cursor's line and the window's top line, from 1.
    Cursor { line: usize, top: usize },
    /// Neovim is gone, and why.
    Exited(String),
}

/// The terminal gh-tui runs in, as Neovim's plugins are told when they ask (XTVERSION):
/// kitty, or `$TERM_PROGRAM`, such as ghostty or WezTerm, and gh-tui itself when neither
/// says. snacks.image chooses how to draw pictures by it.
pub fn terminal() -> String {
    let kitty = std::env::var_os("KITTY_WINDOW_ID").is_some()
        || std::env::var("TERM").is_ok_and(|term| term.contains("kitty"));
    match std::env::var("TERM_PROGRAM") {
        _ if kitty => "kitty".to_owned(),
        Ok(program) if !program.is_empty() => program,
        _ => "gh-tui".to_owned(),
    }
}

/// One embedded Neovim. Dropping it stops the process: it is told to quit, discarding
/// changes not written, and killed when it has not after a moment.
pub struct Nvim {
    /// The program the command runs, for messages.
    program: String,
    child: Child,
    /// To the thread that writes to Neovim.
    writer: Sender<Vec<u8>>,
    /// From the thread that reads from Neovim.
    messages: Receiver<Message>,
    /// The last line Neovim wrote to stderr.
    said: Arc<Mutex<String>>,
    /// Latte instead of Mocha, for the answer to a query of the background colour.
    light: Arc<AtomicBool>,
    last_id: u32,
    grid: Grid,
    size: (u16, u16),
    mode: String,
    sent: Vec<Vec<u8>>,
    /// Events taken while waiting for a reply, for the next call of [`Nvim::events`].
    held: Vec<Event>,
    alive: bool,
}

impl Nvim {
    /// Starts `command`, such as `["nvim"]` or a wrapper, and attaches to it as a UI
    /// `width` × `height` cells. Neovim sets `g:gh_tui` and its `background` before the
    /// config loads. It waits until Neovim has started and drawn, for up to 3 s. When a
    /// plugin asks what the terminal is, Neovim is told `terminal`: see [`terminal`].
    pub fn start(
        command: &[String],
        width: u16,
        height: u16,
        light: bool,
        terminal: &str,
    ) -> Result<Nvim, String> {
        let (program, args) = command.split_first().ok_or("the Neovim command is empty")?;
        let background = format!("set background={}", flavour(light));
        let mut child = Command::new(program)
            .args(args)
            .args(["--embed", "-n", "--cmd", "let g:gh_tui = 1", "--cmd"])
            .arg(background)
            .args(["-c", CHROME])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // A process group of its own, so that stopping it stops what it started.
            .process_group(0)
            .spawn()
            .map_err(|e| format!("could not run {program}: {e}"))?;
        let stdin = child.stdin.take().expect("stdin is piped");
        let stdout = child.stdout.take().expect("stdout is piped");
        let stderr = child.stderr.take().expect("stderr is piped");

        let (writer, bytes) = mpsc::channel();
        std::thread::spawn(move || write(stdin, &bytes));
        let said = Arc::new(Mutex::new(String::new()));
        let keep = said.clone();
        std::thread::spawn(move || keep_last_line(stderr, &keep));
        let light = Arc::new(AtomicBool::new(light));
        let (send, messages) = mpsc::channel();
        let reader = Reader {
            messages: send,
            writer: writer.clone(),
            light: light.clone(),
            terminal: terminal.to_owned(),
            frame: Vec::new(),
        };
        std::thread::spawn(move || reader.run(stdout));

        let mut nvim = Nvim {
            program: program.clone(),
            child,
            writer,
            messages,
            said,
            light,
            last_id: 0,
            grid: Grid::default(),
            size: (width, height),
            mode: String::new(),
            sent: Vec::new(),
            held: Vec::new(),
            alive: true,
        };
        nvim.attach(width, height)?;
        Ok(nvim)
    }

    /// Attaches as a UI, sets up the keys that call back, and waits until Neovim has
    /// started and drawn.
    fn attach(&mut self, width: u16, height: u16) -> Result<(), String> {
        let deadline = Instant::now() + STARTUP;
        let info = self.call("nvim_get_api_info", Vec::new(), deadline)?;
        let channel = info
            .as_array()
            .and_then(|info| info.first()?.as_u64())
            .ok_or("Neovim did not say which channel gh-tui is")?;
        let options = Value::Map(vec![
            ("rgb".into(), true.into()),
            ("ext_linegrid".into(), true.into()),
            ("stdout_tty".into(), true.into()),
        ]);
        let size = vec![width.max(1).into(), height.max(1).into(), options];
        self.call("nvim_ui_attach", size, deadline)?;
        self.lua(SETUP, vec![channel.into()]);
        let (mut ready, mut drawn) = (false, false);
        while !(ready && drawn) {
            match self.wait(deadline)? {
                Message::Ready => ready = true,
                message => {
                    drawn |= matches!(message, Message::Frame(_));
                    if let Some(event) = self.take(message) {
                        self.held.push(event);
                    }
                }
            }
        }
        Ok(())
    }

    /// Shows the file at `path`: in a buffer of its own the first time, and in the same
    /// buffer, where it was left, after that.
    pub fn show(&mut self, path: &Path) {
        // Back to normal mode first: Neovim holds requests while a count or an operator
        // waits for its next key. Not Esc, which gh-tui maps.
        self.notify("nvim_input", vec![r"<C-\><C-n>".into()]);
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
        self.lua(SHOW, vec![path.to_string_lossy().as_ref().into()]);
    }

    /// Makes the grid `width` × `height` cells, when it is not.
    pub fn resize(&mut self, width: u16, height: u16) {
        let size = (width.max(1), height.max(1));
        if size != self.size {
            self.size = size;
            self.notify("nvim_ui_try_resize", vec![size.0.into(), size.1.into()]);
        }
    }

    /// Sends a key press.
    pub fn key(&mut self, key: KeyEvent) {
        if let Some(keys) = notation(key) {
            self.notify("nvim_input", vec![keys.into()]);
        }
    }

    /// Pastes `text` at the cursor, in any mode.
    pub fn paste(&mut self, text: &str) {
        let args = vec![text.into(), true.into(), (-1).into()];
        self.notify("nvim_paste", args);
    }

    /// Sends a click, a drag or a turn of the wheel at `row` and `col` of the grid.
    pub fn mouse(&mut self, event: MouseEvent, row: u16, col: u16) {
        let (button, action) = match event.kind {
            MouseEventKind::Down(button) => (button_name(button), "press"),
            MouseEventKind::Drag(button) => (button_name(button), "drag"),
            MouseEventKind::Up(button) => (button_name(button), "release"),
            MouseEventKind::ScrollUp => ("wheel", "up"),
            MouseEventKind::ScrollDown => ("wheel", "down"),
            MouseEventKind::ScrollLeft => ("wheel", "left"),
            MouseEventKind::ScrollRight => ("wheel", "right"),
            MouseEventKind::Moved => return,
        };
        let modifier: String = [
            (KeyModifiers::SHIFT, 'S'),
            (KeyModifiers::CONTROL, 'C'),
            (KeyModifiers::ALT, 'A'),
        ]
        .into_iter()
        .filter(|&(held, _)| event.modifiers.contains(held))
        .map(|(_, letter)| letter)
        .collect();
        let args = vec![
            button.into(),
            action.into(),
            modifier.into(),
            0.into(),
            row.into(),
            col.into(),
        ];
        self.notify("nvim_input_mouse", args);
    }

    /// Sets Neovim's `background`, so that a config that follows it changes its colours.
    pub fn set_background(&mut self, light: bool) {
        self.light.store(light, Ordering::Relaxed);
        let args = vec![
            "background".into(),
            flavour(light).into(),
            Value::Map(Vec::new()),
        ];
        self.notify("nvim_set_option_value", args);
    }

    /// Puts the cursor on `line`, from 1, at the top of the window.
    pub fn go_to_line(&mut self, line: usize) {
        self.lua(GO_TO_LINE, vec![line.into()]);
    }

    /// Takes what Neovim has sent since the last call: draws the screens it finished into
    /// the grid, keeps what it writes to the terminal, and returns what the page must act on.
    pub fn events(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        for event in std::mem::take(&mut self.held) {
            add(&mut events, event);
        }
        loop {
            let message = match self.messages.try_recv() {
                Ok(message) => message,
                Err(TryRecvError::Empty) => break,
                // The reader is gone without a word: it always says why it ends.
                Err(TryRecvError::Disconnected) => Message::Ended(None),
            };
            let ended = matches!(message, Message::Ended(_));
            if let Some(event) = self.take(message) {
                add(&mut events, event);
            }
            if ended {
                break;
            }
        }
        events
    }

    /// Copies the grid into `area` of `buf`, cell by cell, with the cursor. Cells of `area`
    /// outside the grid are left as they are.
    pub fn render(&self, area: Rect, buf: &mut Buffer) {
        self.grid.render(area, buf);
    }

    /// The mode, such as "normal", "insert" or "visual".
    pub fn mode(&self) -> &str {
        &self.mode
    }

    /// What Neovim wrote to the terminal since the last call, such as pictures, for the
    /// page to write after it draws.
    pub fn take_sent(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.sent)
    }

    /// False once Neovim is gone.
    pub fn alive(&self) -> bool {
        self.alive
    }

    /// Takes one message from the reader thread, and the event it makes, if any.
    fn take(&mut self, message: Message) -> Option<Event> {
        match message {
            Message::Frame(updates) => {
                for update in updates {
                    self.grid.apply(update);
                }
                Some(Event::Redrawn)
            }
            Message::Mode(mode) if mode != self.mode => {
                self.mode.clone_from(&mode);
                Some(Event::Mode(mode))
            }
            Message::Mode(_) | Message::Reply(..) | Message::Ready => None,
            Message::Sent(bytes) => {
                self.sent.push(bytes);
                None
            }
            Message::Event(event) => Some(event),
            Message::Ended(error) if self.alive => {
                self.alive = false;
                Some(Event::Exited(self.why_ended(error)))
            }
            Message::Ended(_) => None,
        }
    }

    /// Why Neovim is gone: what was wrong with what it sent, or how it ended, with the last
    /// line it wrote to stderr.
    fn why_ended(&mut self, error: Option<String>) -> String {
        let program = &self.program;
        if let Some(error) = error {
            return format!("{program} sent what gh-tui cannot read: {error}");
        }
        let deadline = Instant::now() + ENDING;
        let status = loop {
            match self.child.try_wait() {
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Ok(status) => break status,
                Err(_) => break None,
            }
        };
        let said = self
            .said
            .lock()
            .map(|said| said.clone())
            .unwrap_or_default();
        match status {
            Some(status) if status.success() => format!("{program} quit"),
            Some(status) if said.is_empty() => format!("{program} ended with {status}"),
            Some(status) => format!("{program} ended with {status}: {said}"),
            None => format!("{program} closed its output"),
        }
    }

    /// The next message from the reader thread, waiting until `deadline`. An error says
    /// why none will come.
    fn wait(&mut self, deadline: Instant) -> Result<Message, String> {
        let left = deadline.saturating_duration_since(Instant::now());
        match self.messages.recv_timeout(left) {
            Ok(Message::Ended(error)) => {
                self.alive = false;
                Err(self.why_ended(error))
            }
            Ok(message) => Ok(message),
            Err(RecvTimeoutError::Disconnected) => {
                self.alive = false;
                Err(self.why_ended(None))
            }
            Err(RecvTimeoutError::Timeout) => {
                let mut why = format!(
                    "{} did not start within {} s",
                    self.program,
                    STARTUP.as_secs()
                );
                // Such as an error in the config, waiting at a prompt.
                if let Some(line) = self.grid.first_line() {
                    why = format!("{why}: {line}");
                }
                Err(why)
            }
        }
    }

    /// Calls `method` and waits for its reply until `deadline`, taking what else comes
    /// meanwhile.
    fn call(&mut self, method: &str, args: Vec<Value>, deadline: Instant) -> Result<Value, String> {
        self.last_id = self.last_id.wrapping_add(1);
        let id = self.last_id;
        self.send(Value::Array(vec![
            0.into(),
            id.into(),
            method.into(),
            Value::Array(args),
        ]));
        loop {
            match self.wait(deadline)? {
                Message::Reply(got, reply) if got == id => {
                    return reply.map_err(|e| format!("{} refused {method}: {e}", self.program));
                }
                message => {
                    if let Some(event) = self.take(message) {
                        self.held.push(event);
                    }
                }
            }
        }
    }

    /// Calls `method` without waiting for an answer.
    fn notify(&self, method: &str, args: Vec<Value>) {
        self.send(notification(method, args));
    }

    /// Runs `code` in Neovim with `args` as `...`, without waiting for an answer.
    fn lua(&self, code: &str, args: Vec<Value>) {
        self.notify("nvim_exec_lua", vec![code.into(), Value::Array(args)]);
    }

    fn send(&self, message: Value) {
        // A Neovim that is gone has nobody to tell; `events` says it is gone.
        let _ = self.writer.send(encode(&message));
    }
}

impl Drop for Nvim {
    fn drop(&mut self) {
        self.notify("nvim_command", vec!["qall!".into()]);
        let deadline = Instant::now() + QUIT;
        while Instant::now() < deadline {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let group = rustix::process::Pid::from_child(&self.child);
        let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Adds `event` to `events`, once for a redraw.
fn add(events: &mut Vec<Event>, event: Event) {
    if event != Event::Redrawn || !events.contains(&Event::Redrawn) {
        events.push(event);
    }
}

fn flavour(light: bool) -> &'static str {
    if light { "light" } else { "dark" }
}

fn button_name(button: MouseButton) -> &'static str {
    match button {
        MouseButton::Left => "left",
        MouseButton::Right => "right",
        MouseButton::Middle => "middle",
    }
}

/// A key press in Neovim's key notation, as `nvim_input` takes it, such as `j`, `<lt>`,
/// `<CR>`, `<S-Tab>` or `<C-d>`. `None` for a release and for keys Neovim has no name for.
fn notation(key: KeyEvent) -> Option<String> {
    if key.kind == KeyEventKind::Release {
        return None;
    }
    let mut shift = key.modifiers.contains(KeyModifiers::SHIFT);
    let name = match key.code {
        KeyCode::Char(c) => {
            // The character already has the Shift in it.
            shift = false;
            match c {
                '<' => "lt".to_owned(),
                ' ' => "Space".to_owned(),
                c => c.to_string(),
            }
        }
        KeyCode::BackTab => {
            shift = true;
            "Tab".to_owned()
        }
        KeyCode::F(n) => format!("F{n}"),
        code => match code {
            KeyCode::Enter => "CR",
            KeyCode::Esc => "Esc",
            KeyCode::Tab => "Tab",
            KeyCode::Backspace => "BS",
            KeyCode::Delete => "Del",
            KeyCode::Insert => "Insert",
            KeyCode::Home => "Home",
            KeyCode::End => "End",
            KeyCode::PageUp => "PageUp",
            KeyCode::PageDown => "PageDown",
            KeyCode::Up => "Up",
            KeyCode::Down => "Down",
            KeyCode::Left => "Left",
            KeyCode::Right => "Right",
            _ => return None,
        }
        .to_owned(),
    };
    let mut modifiers = String::new();
    for (held, prefix) in [
        (shift, "S-"),
        (key.modifiers.contains(KeyModifiers::CONTROL), "C-"),
        (key.modifiers.contains(KeyModifiers::ALT), "M-"),
        (key.modifiers.contains(KeyModifiers::SUPER), "D-"),
    ] {
        if held {
            modifiers.push_str(prefix);
        }
    }
    if let KeyCode::Char(c) = key.code
        && modifiers.is_empty()
        && c != '<'
    {
        return Some(c.to_string());
    }
    Some(format!("<{modifiers}{name}>"))
}

fn encode(message: &Value) -> Vec<u8> {
    let mut bytes = Vec::new();
    rmpv::encode::write_value(&mut bytes, message).expect("writing to a Vec does not fail");
    bytes
}

fn notification(method: &str, args: Vec<Value>) -> Value {
    Value::Array(vec![2.into(), method.into(), Value::Array(args)])
}

/// Writes each message it is sent to Neovim, until Neovim or gh-tui is gone.
fn write(mut stdin: ChildStdin, messages: &Receiver<Vec<u8>>) {
    for message in messages {
        if stdin.write_all(&message).is_err() {
            return;
        }
    }
}

/// Keeps the last line Neovim writes to stderr, to say why it ended.
fn keep_last_line(stderr: ChildStderr, said: &Mutex<String>) {
    let mut stderr = BufReader::new(stderr);
    let mut line = Vec::new();
    loop {
        line.clear();
        if matches!(stderr.read_until(b'\n', &mut line), Ok(0) | Err(_)) {
            return;
        }
        let text = String::from_utf8_lossy(&line);
        let text = text.trim();
        if !text.is_empty()
            && let Ok(mut said) = said.lock()
        {
            *said = text.chars().take(200).collect();
        }
    }
}

/// What the reader thread sends.
enum Message {
    /// The changes to the grid up to a `flush`, when Neovim has finished a screen.
    Frame(Vec<Update>),
    Mode(String),
    /// Bytes for the terminal.
    Sent(Vec<u8>),
    /// A call back from a key gh-tui maps, or the cursor moving.
    Event(Event),
    /// Neovim has started and gh-tui's keys are set up.
    Ready,
    Reply(u32, Result<Value, String>),
    /// Neovim closed its output, or sent what is not msgpack-RPC, and what was wrong.
    Ended(Option<String>),
}

/// Reads Neovim's msgpack-RPC and sends what it reads to [`Nvim`]. It answers the
/// terminal queries itself, so that Neovim gets the answers while it waits for them,
/// as it does at startup.
struct Reader {
    messages: Sender<Message>,
    writer: Sender<Vec<u8>>,
    light: Arc<AtomicBool>,
    terminal: String,
    /// The changes to the grid since the last `flush`.
    frame: Vec<Update>,
}

impl Reader {
    fn run(mut self, stdout: ChildStdout) {
        let mut input = BufReader::new(stdout);
        loop {
            let message = match rmpv::decode::read_value(&mut input) {
                Ok(message) => message,
                Err(rmpv::decode::Error::InvalidMarkerRead(e))
                    if e.kind() == ErrorKind::UnexpectedEof =>
                {
                    let _ = self.messages.send(Message::Ended(None));
                    return;
                }
                Err(e) => {
                    let _ = self.messages.send(Message::Ended(Some(e.to_string())));
                    return;
                }
            };
            if !self.take(&message) {
                return;
            }
        }
    }

    /// Takes one message from Neovim. False once [`Nvim`] is gone.
    fn take(&mut self, message: &Value) -> bool {
        let Some(parts) = message.as_array() else {
            return true;
        };
        match parts.as_slice() {
            [kind, id, error, result] if kind.as_u64() == Some(1) => {
                let Some(id) = id.as_u64().and_then(|id| u32::try_from(id).ok()) else {
                    return true;
                };
                let reply = match error {
                    Value::Nil => Ok(result.clone()),
                    // Neovim's errors are `[type, message]`.
                    error => Err(match error.as_array().and_then(|e| e.get(1)?.as_str()) {
                        Some(text) => text.to_owned(),
                        None => error.to_string(),
                    }),
                };
                self.messages.send(Message::Reply(id, reply)).is_ok()
            }
            // A request would hold Neovim up until it has an answer.
            [kind, id, method, _] if kind.as_u64() == Some(0) => {
                let error = format!("gh-tui does not answer {method}");
                let reply = Value::Array(vec![1.into(), id.clone(), error.into(), Value::Nil]);
                let _ = self.writer.send(encode(&reply));
                true
            }
            [kind, method, params] if kind.as_u64() == Some(2) => match method.as_str() {
                Some("redraw") => self.redraw(params),
                Some("gh_tui") => self.called(params),
                _ => true,
            },
            _ => true,
        }
    }

    fn redraw(&mut self, batches: &Value) -> bool {
        for batch in batches.as_array().into_iter().flatten() {
            let Some([name, calls @ ..]) = batch.as_array().map(Vec::as_slice) else {
                continue;
            };
            let Some(name) = name.as_str() else {
                continue;
            };
            for args in calls {
                let Some(args) = args.as_array() else {
                    continue;
                };
                let sent = match name {
                    "flush" => {
                        let frame = std::mem::take(&mut self.frame);
                        self.messages.send(Message::Frame(frame)).is_ok()
                    }
                    "mode_change" => match args.first().and_then(Value::as_str) {
                        Some(mode) => self.messages.send(Message::Mode(mode.to_owned())).is_ok(),
                        None => true,
                    },
                    "ui_send" => match args.first() {
                        Some(Value::String(text)) => self.ui_send(text.as_bytes()),
                        Some(Value::Binary(bytes)) => self.ui_send(bytes),
                        _ => true,
                    },
                    name => {
                        self.frame.extend(update(name, args));
                        true
                    }
                };
                if !sent {
                    return false;
                }
            }
        }
        true
    }

    /// Answers the queries in what Neovim writes to the terminal, and passes on the rest.
    fn ui_send(&mut self, content: &[u8]) -> bool {
        let light = self.light.load(Ordering::Relaxed);
        let (pass, answers) = queries(content, light, &self.terminal);
        for answer in answers {
            let args = vec!["termresponse".into(), answer.into()];
            let _ = self
                .writer
                .send(encode(&notification("nvim_ui_term_event", args)));
        }
        pass.is_empty() || self.messages.send(Message::Sent(pass)).is_ok()
    }

    /// Takes a call from what [`SETUP`] maps and watches.
    fn called(&mut self, params: &Value) -> bool {
        let params = params.as_array().map(Vec::as_slice).unwrap_or_default();
        let number = |i: usize| usize::try_from(params.get(i)?.as_u64()?).ok();
        let message = match params.first().and_then(Value::as_str) {
            Some("tab") => Message::Event(Event::Tab {
                back: params.get(1).and_then(Value::as_bool).unwrap_or(false),
            }),
            Some("back") => Message::Event(Event::Back),
            Some("cursor") => match (number(1), number(2)) {
                (Some(line), Some(top)) => Message::Event(Event::Cursor { line, top }),
                _ => return true,
            },
            Some("ready") => Message::Ready,
            _ => return true,
        };
        self.messages.send(message).is_ok()
    }
}

/// What a sequence written to the terminal is to gh-tui.
#[derive(Debug, PartialEq, Eq)]
enum Sequence {
    /// Not a query: it goes to the terminal.
    Pass,
    /// A query gh-tui answers in the terminal's place.
    Answer(String),
    /// A query left unanswered, which the terminal must not see either, since its answer
    /// would come to gh-tui as keys.
    Drop,
}

/// Splits what Neovim writes to the terminal into what goes on to it and the answers
/// gh-tui gives in its place, as Neovim's TUI passes them: without the closing `ST` or
/// `BEL`.
fn queries(content: &[u8], light: bool, terminal: &str) -> (Vec<u8>, Vec<String>) {
    let mut pass = Vec::with_capacity(content.len());
    let mut answers = Vec::new();
    let mut rest = content;
    while let Some(start) = rest.iter().position(|&b| b == ESC) {
        pass.extend_from_slice(&rest[..start]);
        rest = &rest[start..];
        let length = sequence_length(rest);
        let (sequence, after) = rest.split_at(length);
        match classify(sequence, light, terminal) {
            Sequence::Pass => pass.extend_from_slice(sequence),
            Sequence::Answer(answer) => answers.push(answer),
            Sequence::Drop => {}
        }
        rest = after;
    }
    pass.extend_from_slice(rest);
    (pass, answers)
}

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;

/// The length of the escape sequence `bytes` starts with, to its end or to the end of
/// `bytes` when it does not end.
fn sequence_length(bytes: &[u8]) -> usize {
    let string_end = |from: usize| {
        (from..bytes.len())
            .find_map(|i| match bytes[i] {
                BEL => Some(i + 1),
                ESC if bytes.get(i + 1) == Some(&b'\\') => Some(i + 2),
                _ => None,
            })
            .unwrap_or(bytes.len())
    };
    match bytes.get(1) {
        Some(b'[') => bytes[2..]
            .iter()
            .position(|b| (0x40..=0x7e).contains(b))
            .map_or(bytes.len(), |i| i + 3),
        Some(b']' | b'P' | b'_' | b'^' | b'X') => string_end(2),
        Some(_) => 2,
        None => 1,
    }
}

/// Whether an escape sequence is a query, and gh-tui's answer to it.
fn classify(sequence: &[u8], light: bool, terminal: &str) -> Sequence {
    let body = |from: usize, end: usize| sequence.get(from..sequence.len().saturating_sub(end));
    match sequence.get(1) {
        Some(b'[') => {
            let Some((&last, params)) = sequence[2..].split_last() else {
                return Sequence::Pass;
            };
            match (last, params) {
                // XTVERSION: what the terminal is.
                (b'q', b">" | b">0") => Sequence::Answer(format!("\x1bP>|{terminal}")),
                // Device status: all is well.
                (b'n', b"5") => Sequence::Answer("\x1b[0n".to_owned()),
                // Primary device attributes: a VT220 with colours, without OSC 52.
                (b'c', b"" | b"0") => Sequence::Answer("\x1b[?62;22c".to_owned()),
                // Where the cursor is, the other device attributes, a mode's state, and
                // the keyboard protocol.
                (b'n', b"6") | (b'c', _) | (b'u', b"?") => Sequence::Drop,
                (b'p', params) if params.ends_with(b"$") => Sequence::Drop,
                _ => Sequence::Pass,
            }
        }
        Some(b']') => {
            let end = if sequence.ends_with(&[BEL]) { 1 } else { 2 };
            match body(2, end) {
                // The background colour: the page's.
                Some(b"11;?") => {
                    let [_, r, g, b] = (if light { 0xeff1f5_u32 } else { 0x1e1e2e }).to_be_bytes();
                    Sequence::Answer(format!(
                        "\x1b]11;rgb:{r:02x}{r:02x}/{g:02x}{g:02x}/{b:02x}{b:02x}"
                    ))
                }
                // Other colours and the clipboard.
                Some(body) if body.ends_with(b"?") => Sequence::Drop,
                _ => Sequence::Pass,
            }
        }
        // XTGETTCAP and DECRQSS: the terminal's capabilities and settings.
        Some(b'P') if sequence[2..].starts_with(b"+q") || sequence[2..].starts_with(b"$q") => {
            Sequence::Drop
        }
        _ => Sequence::Pass,
    }
}

/// A change to the grid, from one of Neovim's redraw events.
#[derive(Clone, Debug, PartialEq)]
enum Update {
    Resize {
        width: usize,
        height: usize,
    },
    Clear,
    /// Cells from `col` on: each text with its highlight, repeated.
    Line {
        row: usize,
        col: usize,
        cells: Vec<(String, u64, usize)>,
    },
    /// Moves the rows of the region up by `rows`, or down when it is less than 0.
    Scroll {
        top: usize,
        bottom: usize,
        left: usize,
        right: usize,
        rows: i64,
    },
    Highlight(u64, Attr),
    /// The default colours; `None` keeps the one before.
    Colors {
        fg: Option<u32>,
        bg: Option<u32>,
    },
    Cursor {
        row: usize,
        col: usize,
    },
    /// Whether the cursor is hidden.
    Busy(bool),
}

/// The change to the grid a redraw event makes, if any. Events for other grids, and those
/// that are not what the protocol says, make none.
fn update(name: &str, args: &[Value]) -> Option<Update> {
    let number = |i: usize| usize::try_from(args.get(i)?.as_u64()?).ok();
    let color = |i: usize| args.get(i)?.as_i64().and_then(|c| u32::try_from(c).ok());
    let on_grid = || args.first().and_then(Value::as_u64) == Some(1);
    Some(match name {
        "grid_resize" if on_grid() => Update::Resize {
            width: number(1)?,
            height: number(2)?,
        },
        "grid_clear" if on_grid() => Update::Clear,
        "grid_line" if on_grid() => {
            let mut hl = 0;
            let cells = args
                .get(3)?
                .as_array()?
                .iter()
                .filter_map(|cell| {
                    let cell = cell.as_array()?;
                    let text = text(cell.first()?)?;
                    // A cell without a highlight has the one before it.
                    if let Some(id) = cell.get(1).and_then(Value::as_u64) {
                        hl = id;
                    }
                    let repeat = cell.get(2).and_then(Value::as_u64).unwrap_or(1);
                    Some((
                        text.into_owned(),
                        hl,
                        usize::try_from(repeat).unwrap_or(usize::MAX),
                    ))
                })
                .collect();
            Update::Line {
                row: number(1)?,
                col: number(2)?,
                cells,
            }
        }
        "grid_scroll" if on_grid() => Update::Scroll {
            top: number(1)?,
            bottom: number(2)?,
            left: number(3)?,
            right: number(4)?,
            rows: args.get(5)?.as_i64()?,
        },
        "grid_cursor_goto" if on_grid() => Update::Cursor {
            row: number(1)?,
            col: number(2)?,
        },
        "hl_attr_define" => {
            Update::Highlight(args.first()?.as_u64()?, attr(args.get(1)?.as_map()?))
        }
        "default_colors_set" => Update::Colors {
            fg: color(0),
            bg: color(1),
        },
        "busy_start" => Update::Busy(true),
        "busy_stop" => Update::Busy(false),
        _ => return None,
    })
}

/// The text of a msgpack string, which Neovim need not send as UTF-8.
fn text(value: &Value) -> Option<Cow<'_, str>> {
    match value {
        Value::String(text) => Some(String::from_utf8_lossy(text.as_bytes())),
        _ => None,
    }
}

/// A highlight's look, from the RGB attributes of `hl_attr_define`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Attr {
    fg: Option<u32>,
    bg: Option<u32>,
    /// The colour of underlines, which also carries the placement of a kitty picture.
    special: Option<u32>,
    reverse: bool,
    modifier: Modifier,
}

/// A highlight with nothing set: the default colours.
const PLAIN: Attr = Attr {
    fg: None,
    bg: None,
    special: None,
    reverse: false,
    modifier: Modifier::empty(),
};

fn attr(map: &[(Value, Value)]) -> Attr {
    let mut attr = Attr::default();
    for (key, value) in map {
        let color = value.as_u64().and_then(|c| u32::try_from(c).ok());
        let on = value.as_bool() == Some(true);
        match key.as_str() {
            Some("foreground") => attr.fg = color,
            Some("background") => attr.bg = color,
            Some("special") => attr.special = color,
            Some("reverse") => attr.reverse = on,
            Some("bold") if on => attr.modifier |= Modifier::BOLD,
            Some("italic") if on => attr.modifier |= Modifier::ITALIC,
            Some("strikethrough") if on => attr.modifier |= Modifier::CROSSED_OUT,
            Some("underline" | "undercurl" | "underdouble" | "underdotted" | "underdashed")
                if on =>
            {
                attr.modifier |= Modifier::UNDERLINED;
            }
            _ => {}
        }
    }
    attr
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Cell {
    /// Empty for the right half of a wide character.
    text: String,
    hl: u64,
}

impl Cell {
    fn blank() -> Self {
        Self {
            text: " ".to_owned(),
            hl: 0,
        }
    }
}

/// The screen Neovim draws, as `ext_linegrid` sends it.
#[derive(Debug)]
struct Grid {
    width: usize,
    height: usize,
    /// Row by row.
    cells: Vec<Cell>,
    highlights: HashMap<u64, Attr>,
    fg: u32,
    bg: u32,
    cursor: Option<(usize, usize)>,
    busy: bool,
}

impl Default for Grid {
    fn default() -> Self {
        Self {
            width: 0,
            height: 0,
            cells: Vec::new(),
            highlights: HashMap::new(),
            // Mocha's text and base, until Neovim says.
            fg: 0xcdd6f4,
            bg: 0x1e1e2e,
            cursor: None,
            busy: false,
        }
    }
}

impl Grid {
    fn apply(&mut self, update: Update) {
        match update {
            Update::Resize { width, height } => {
                // No bigger than a terminal gets, against a Neovim that says otherwise.
                (self.width, self.height) = (width.min(1 << 12), height.min(1 << 12));
                self.cells = vec![Cell::blank(); self.width * self.height];
            }
            Update::Clear => self.cells.fill(Cell::blank()),
            Update::Line { row, col, cells } => self.line(row, col, &cells),
            Update::Scroll {
                top,
                bottom,
                left,
                right,
                rows,
            } => self.scroll(top, bottom, left, right, rows),
            Update::Highlight(id, attr) => {
                self.highlights.insert(id, attr);
            }
            Update::Colors { fg, bg } => {
                self.fg = fg.unwrap_or(self.fg);
                self.bg = bg.unwrap_or(self.bg);
            }
            Update::Cursor { row, col } => self.cursor = Some((row, col)),
            Update::Busy(busy) => self.busy = busy,
        }
    }

    fn line(&mut self, row: usize, col: usize, cells: &[(String, u64, usize)]) {
        if row >= self.height {
            return;
        }
        let mut x = col;
        for (text, hl, repeat) in cells {
            for _ in 0..*repeat {
                if x >= self.width {
                    return;
                }
                let cell = &mut self.cells[row * self.width + x];
                cell.text.clone_from(text);
                cell.hl = *hl;
                x += 1;
            }
        }
    }

    fn scroll(&mut self, top: usize, bottom: usize, left: usize, right: usize, rows: i64) {
        let (bottom, right) = (bottom.min(self.height), right.min(self.width));
        let by = usize::try_from(rows.unsigned_abs()).unwrap_or(usize::MAX);
        if left >= right || by >= bottom.saturating_sub(top) {
            return;
        }
        let mut copy = |from: usize, to: usize| {
            for col in left..right {
                let cell = self.cells[from * self.width + col].clone();
                self.cells[to * self.width + col] = cell;
            }
        };
        if rows > 0 {
            (top..bottom - by).for_each(|row| copy(row + by, row));
        } else {
            (top + by..bottom).rev().for_each(|row| copy(row - by, row));
        }
    }

    /// The text of the first row that has any, for saying what Neovim shows.
    fn first_line(&self) -> Option<String> {
        self.cells.chunks(self.width.max(1)).find_map(|row| {
            let text: String = row.iter().map(|cell| cell.text.as_str()).collect();
            let text = text.trim();
            (!text.is_empty()).then(|| text.to_owned())
        })
    }

    fn style(&self, hl: u64, cursor: bool) -> Style {
        let attr = self.highlights.get(&hl).unwrap_or(&PLAIN);
        let (mut fg, mut bg) = (attr.fg.unwrap_or(self.fg), attr.bg.unwrap_or(self.bg));
        // The cursor is drawn reversed, as a terminal draws a block cursor.
        if attr.reverse != cursor {
            (fg, bg) = (bg, fg);
        }
        let style = Style::new()
            .fg(rgb(fg))
            .bg(rgb(bg))
            .add_modifier(attr.modifier);
        match attr.special {
            Some(special) => style.underline_color(rgb(special)),
            None => style,
        }
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        let area = area.intersection(buf.area);
        let width = usize::from(area.width).min(self.width);
        let height = usize::from(area.height).min(self.height);
        let cursor = self.cursor.filter(|_| !self.busy);
        for row in 0..height {
            let cells = &self.cells[row * self.width..(row + 1) * self.width];
            for (col, cell) in cells.iter().enumerate().take(width) {
                let wide = cells.get(col + 1).is_some_and(|next| next.text.is_empty());
                // A wide character cut off by the area, or the right half of one.
                let symbol = if cell.text.is_empty() || (wide && col + 1 == width) {
                    " "
                } else {
                    cell.text.as_str()
                };
                let style = self.style(cell.hl, cursor == Some((row, col)));
                // Within `area`, so these fit in u16.
                let at = (area.x + col as u16, area.y + row as u16);
                if let Some(target) = buf.cell_mut(at) {
                    target.reset();
                    target.set_symbol(symbol).set_style(style);
                }
            }
        }
    }
}

fn rgb(color: u32) -> Color {
    let [_, r, g, b] = color.to_be_bytes();
    Color::Rgb(r, g, b)
}

#[cfg(test)]
mod tests {
    use ratatui::crossterm::event::KeyEventState;
    use serde_json::json;

    use super::*;

    /// A msgpack value from JSON, as Neovim would send it.
    fn value(json: &serde_json::Value) -> Value {
        match json {
            serde_json::Value::Null => Value::Nil,
            serde_json::Value::Bool(b) => (*b).into(),
            serde_json::Value::Number(n) => match n.as_u64() {
                Some(n) => n.into(),
                None => n.as_i64().expect("a whole number").into(),
            },
            serde_json::Value::String(s) => s.as_str().into(),
            serde_json::Value::Array(items) => Value::Array(items.iter().map(value).collect()),
            serde_json::Value::Object(map) => Value::Map(
                map.iter()
                    .map(|(k, v)| (k.as_str().into(), value(v)))
                    .collect(),
            ),
        }
    }

    /// Applies redraw events, written as Neovim sends them, to `grid`.
    fn draw(grid: &mut Grid, events: serde_json::Value) {
        for event in value(&events).as_array().unwrap() {
            let [name, calls @ ..] = event.as_array().unwrap().as_slice() else {
                panic!("an event has a name");
            };
            for args in calls {
                let update = update(name.as_str().unwrap(), args.as_array().unwrap());
                grid.apply(update.expect("the test's events change the grid"));
            }
        }
    }

    fn grid(width: usize, height: usize) -> Grid {
        let mut grid = Grid::default();
        draw(&mut grid, json!([["grid_resize", [1, width, height]]]));
        grid
    }

    fn rows(grid: &Grid) -> Vec<String> {
        grid.cells
            .chunks(grid.width)
            .map(|row| row.iter().map(|cell| cell.text.as_str()).collect())
            .collect()
    }

    fn rendered(buf: &Buffer) -> Vec<String> {
        (0..buf.area.height)
            .map(|y| (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect())
            .collect()
    }

    #[test]
    fn a_cell_without_a_highlight_has_the_one_before_it_and_a_repeat_fills_cells() {
        let mut grid = grid(8, 2);
        draw(
            &mut grid,
            json!([[
                "grid_line",
                [1, 0, 0, [["a", 3], ["b"], [" ", 0, 2], ["c", 5, 2]], false],
                [1, 1, 5, [["x", 7], ["y"], ["z"], ["!"]], false]
            ]]),
        );
        assert_eq!(
            rows(&grid),
            ["ab  cc  ", "     xyz"],
            "a line stops at the edge"
        );
        let hls: Vec<u64> = grid.cells[..6].iter().map(|cell| cell.hl).collect();
        assert_eq!(hls, [3, 3, 0, 0, 5, 5]);
        assert_eq!(grid.cells[8 + 7].hl, 7);
    }

    #[test]
    fn a_wide_character_takes_two_cells_and_is_left_out_when_cut_off() {
        let mut grid = grid(4, 1);
        draw(
            &mut grid,
            json!([[
                "grid_line",
                [1, 0, 0, [["a", 0], ["界"], [""], ["b"]], false]
            ]]),
        );
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 1));
        grid.render(buf.area, &mut buf);
        assert_eq!(buf[(1, 0)].symbol(), "界");
        assert_eq!(buf[(2, 0)].symbol(), " ", "the right half is blank");
        assert_eq!(buf[(3, 0)].symbol(), "b");

        let mut buf = Buffer::empty(Rect::new(0, 0, 2, 1));
        grid.render(buf.area, &mut buf);
        assert_eq!(rendered(&buf), ["a "]);
    }

    #[test]
    fn a_scroll_moves_the_region_up_or_down() {
        let mut grid = grid(3, 4);
        let line = |row: usize, text: &str| json!([1, row, 0, [[text, 0, 3]], false]);
        draw(
            &mut grid,
            json!([[
                "grid_line",
                line(0, "a"),
                line(1, "b"),
                line(2, "c"),
                line(3, "d")
            ]]),
        );
        // Up by one in rows 0 to 3 and columns 1 to 3: row 3 is left for Neovim to draw.
        draw(&mut grid, json!([["grid_scroll", [1, 0, 4, 1, 3, 1, 0]]]));
        assert_eq!(rows(&grid), ["abb", "bcc", "cdd", "ddd"]);
        // Down by two in rows 1 to 4.
        draw(&mut grid, json!([["grid_scroll", [1, 1, 4, 0, 3, -2, 0]]]));
        assert_eq!(rows(&grid), ["abb", "bcc", "cdd", "bcc"]);
        // More than the region, or past the grid, moves nothing and does not panic.
        draw(&mut grid, json!([["grid_scroll", [1, 0, 99, 0, 99, 9, 0]]]));
        assert_eq!(rows(&grid)[0], "abb");
    }

    #[test]
    fn a_clear_blanks_every_cell() {
        let mut grid = grid(2, 2);
        draw(
            &mut grid,
            json!([
                ["grid_line", [1, 1, 0, [["x", 4, 2]], false]],
                ["grid_clear", [1]]
            ]),
        );
        assert_eq!(rows(&grid), ["  ", "  "]);
        assert!(grid.cells.iter().all(|cell| cell.hl == 0));
    }

    #[test]
    fn a_cell_takes_its_highlights_colours_and_the_defaults_for_the_rest() {
        let mut grid = grid(4, 1);
        draw(
            &mut grid,
            json!([
                ["default_colors_set", [0x111111, 0x222222, 0xff0000, 0, 0]],
                ["hl_attr_define",
                    [1, {"foreground": 0x00aa00, "bold": true, "italic": true}, {}, []],
                    [2, {"background": 0x0000aa, "reverse": true, "strikethrough": true}, {}, []],
                    [3, {"undercurl": true, "special": 0x123456}, {}, []]],
                ["grid_line", [1, 0, 0, [["a", 1], ["b", 2], ["c", 3], ["d", 0]], false]],
            ]),
        );
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 1));
        grid.render(buf.area, &mut buf);
        let style = |x: u16| buf[(x, 0)].style();
        assert_eq!(style(0).fg, Some(Color::Rgb(0, 0xaa, 0)));
        assert_eq!(style(0).bg, Some(Color::Rgb(0x22, 0x22, 0x22)));
        assert_eq!(style(0).add_modifier, Modifier::BOLD | Modifier::ITALIC);
        // Reversed: the highlight's background is the text's colour.
        assert_eq!(style(1).fg, Some(Color::Rgb(0, 0, 0xaa)));
        assert_eq!(style(1).bg, Some(Color::Rgb(0x11, 0x11, 0x11)));
        assert_eq!(style(1).add_modifier, Modifier::CROSSED_OUT);
        assert_eq!(style(2).add_modifier, Modifier::UNDERLINED);
        assert_eq!(style(2).underline_color, Some(Color::Rgb(0x12, 0x34, 0x56)));
        assert_eq!(style(3).fg, Some(Color::Rgb(0x11, 0x11, 0x11)));
        assert_eq!(style(3).underline_color, Some(Color::Reset));
    }

    #[test]
    fn the_cursor_is_drawn_reversed_unless_neovim_is_busy() {
        let mut grid = grid(2, 1);
        draw(
            &mut grid,
            json!([
                ["default_colors_set", [0x111111, 0x222222, 0, 0, 0]],
                ["grid_cursor_goto", [1, 0, 1]],
            ]),
        );
        let mut buf = Buffer::empty(Rect::new(0, 0, 2, 1));
        grid.render(buf.area, &mut buf);
        assert_eq!(buf[(1, 0)].style().bg, Some(Color::Rgb(0x11, 0x11, 0x11)));
        assert_eq!(buf[(0, 0)].style().bg, Some(Color::Rgb(0x22, 0x22, 0x22)));

        grid.apply(Update::Busy(true));
        grid.render(buf.area, &mut buf);
        assert_eq!(buf[(1, 0)].style().bg, Some(Color::Rgb(0x22, 0x22, 0x22)));
    }

    #[test]
    fn rendering_leaves_the_cells_outside_the_grid_alone() {
        let mut grid = grid(2, 1);
        draw(
            &mut grid,
            json!([["grid_line", [1, 0, 0, [["a", 0], ["b"]], false]]]),
        );
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 3));
        for cell in &mut buf.content {
            cell.set_symbol("z");
        }
        grid.render(Rect::new(1, 1, 3, 2), &mut buf);
        assert_eq!(rendered(&buf), ["zzzz", "zabz", "zzzz"]);
    }

    #[test]
    fn events_that_are_not_what_the_protocol_says_change_nothing() {
        for (name, args) in [
            ("grid_line", json!([1, 0])),
            ("grid_line", json!([2, 0, 0, [["x", 0]], false])),
            ("grid_resize", json!([1, -3, 2])),
            ("grid_scroll", json!([1, "top"])),
            ("hl_attr_define", json!(["one", {}])),
            ("win_viewport", json!([2])),
        ] {
            assert_eq!(
                update(name, value(&args).as_array().unwrap()),
                None,
                "{name}"
            );
        }
        let mut reader = test_reader();
        for message in [
            json!("hello"),
            json!([2, "redraw", "batches"]),
            json!([2, "redraw", [["grid_line", 5], [7]]]),
            json!([1, "id", null, null]),
            json!([2, "gh_tui", ["cursor", "one", 1]]),
        ] {
            assert!(reader.take(&value(&message)));
        }
        assert!(reader.frame.is_empty());
    }

    fn test_reader() -> Reader {
        Reader {
            messages: mpsc::channel().0,
            writer: mpsc::channel().0,
            light: Arc::new(AtomicBool::new(false)),
            terminal: "kitty".to_owned(),
            frame: Vec::new(),
        }
    }

    fn key(code: KeyCode, modifiers: KeyModifiers) -> Option<String> {
        notation(KeyEvent {
            code,
            modifiers,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        })
    }

    #[test]
    fn keys_are_written_in_neovims_notation() {
        let none = KeyModifiers::NONE;
        let cases = [
            (key(KeyCode::Char('j'), none), "j"),
            (key(KeyCode::Char('J'), KeyModifiers::SHIFT), "J"),
            (key(KeyCode::Char('<'), none), "<lt>"),
            (key(KeyCode::Char(' '), none), " "),
            (key(KeyCode::Char(' '), KeyModifiers::CONTROL), "<C-Space>"),
            (key(KeyCode::Char('d'), KeyModifiers::CONTROL), "<C-d>"),
            (key(KeyCode::Char('x'), KeyModifiers::ALT), "<M-x>"),
            (key(KeyCode::Enter, none), "<CR>"),
            (key(KeyCode::Esc, none), "<Esc>"),
            (key(KeyCode::Tab, none), "<Tab>"),
            (key(KeyCode::BackTab, KeyModifiers::SHIFT), "<S-Tab>"),
            (key(KeyCode::Backspace, none), "<BS>"),
            (key(KeyCode::Up, KeyModifiers::SHIFT), "<S-Up>"),
            (
                key(KeyCode::Right, KeyModifiers::CONTROL | KeyModifiers::ALT),
                "<C-M-Right>",
            ),
            (key(KeyCode::PageDown, none), "<PageDown>"),
            (key(KeyCode::F(5), none), "<F5>"),
        ];
        for (got, want) in cases {
            assert_eq!(got.as_deref(), Some(want));
        }
        assert_eq!(key(KeyCode::CapsLock, none), None);
        let release = KeyEvent {
            kind: KeyEventKind::Release,
            ..KeyEvent::from(KeyCode::Char('j'))
        };
        assert_eq!(notation(release), None);
    }

    #[test]
    fn queries_are_answered_or_dropped_and_the_rest_passes() {
        let content = b"a\x1b[>q\x1b]11;?\x07\x1b[5n\x1b[c\x1b_Gq=2;AAAA\x1b\\\x1b[6n\
            \x1b]52;c;?\x1b\\\x1bP+q4d73\x1b\\\x1b[1;2Hb\x1b]9;4;0;0\x1b\\";
        let (pass, answers) = queries(content, false, "kitty");
        assert_eq!(
            String::from_utf8(pass).unwrap(),
            "a\x1b_Gq=2;AAAA\x1b\\\x1b[1;2Hb\x1b]9;4;0;0\x1b\\"
        );
        assert_eq!(
            answers,
            [
                "\x1bP>|kitty",
                "\x1b]11;rgb:1e1e/1e1e/2e2e",
                "\x1b[0n",
                "\x1b[?62;22c",
            ]
        );
        let (_, answers) = queries(b"\x1b]11;?\x1b\\", true, "kitty");
        assert_eq!(answers, ["\x1b]11;rgb:efef/f1f1/f5f5"]);
        // A sequence cut off at the end passes as it is.
        let (pass, answers) = queries(b"x\x1b[>", false, "kitty");
        assert_eq!((pass.as_slice(), answers.len()), (b"x\x1b[>".as_slice(), 0));
    }

    /// Whether `nvim` is on the PATH, saying that a test is skipped when it is not.
    fn have_nvim() -> bool {
        let found = Command::new("nvim").arg("--version").output().is_ok();
        if !found {
            eprintln!("skipped: no nvim on the PATH");
        }
        found
    }

    #[test]
    fn neovim_hears_the_terminals_answers_from_gh_tui() {
        if !have_nvim() {
            return;
        }
        let command = ["nvim".to_owned(), "--clean".to_owned()];
        let mut nvim = Nvim::start(&command, 40, 6, true, "kitty(0.42)").unwrap();
        let deadline = Instant::now() + STARTUP;
        let lua = |code: &str| vec![code.into(), Value::Array(Vec::new())];
        let messages = nvim
            .call(
                "nvim_exec2",
                vec!["messages".into(), json_map("output")],
                deadline,
            )
            .unwrap();
        assert!(
            !messages.to_string().contains("E1568"),
            "Neovim waited for the device status: {messages}"
        );
        let background = nvim.call("nvim_eval", vec!["&background".into()], deadline);
        assert_eq!(background.unwrap().as_str(), Some("light"));
        let code = r"
            vim.api.nvim_create_autocmd('TermResponse', {
              once = true,
              callback = function(ev) vim.g.answer = ev.data.sequence end,
            })
            vim.api.nvim_ui_send('\27[>q')";
        nvim.call("nvim_exec_lua", lua(code), deadline).unwrap();
        let answer = loop {
            let answer = nvim.call("nvim_get_var", vec!["answer".into()], deadline);
            if answer.is_ok() || Instant::now() >= deadline {
                break answer.expect("Neovim heard an answer");
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(answer.as_str(), Some("\x1bP>|kitty(0.42)"));
        assert!(
            nvim.take_sent().concat().is_empty(),
            "the query is not passed on"
        );
    }

    fn json_map(key: &str) -> Value {
        Value::Map(vec![(key.into(), true.into())])
    }
}
