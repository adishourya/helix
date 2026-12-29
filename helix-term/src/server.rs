//! One helix per project, that outlives its terminal (`editor.server`).
//!
//! The first `hx` in a project starts a server: helix as it always is, on a pseudo terminal of
//! its own. What a user looks at is a client: it passes keys, sizes and drawing between their
//! terminal and that one. So the editor itself needn't know, bar three things: files asked for
//! by another `hx` in the project, a client coming, and a client leaving.
//!
//! ```text
//! terminal ⇄ hx (client) ⇄ socket ⇄ pump thread ⇄ pty ⇄ helix (main thread)
//! ```
//!
//! The pump is a thread, for a helix busy running `:sh` still takes keys, and answers another
//! `hx` at once.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, IsTerminal, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use helix_core::Position;
use helix_view::tree::Layout;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

use crate::args::Args;
use crate::config::Config;

/// Of what the two say to each other. A server left from another version says it is one.
const VERSION: u32 = 1;

/// Set for whatever runs inside a server's helix: an `hx` there (lazygit's editor, a file
/// picked in `:insert-output yazi`) is one of its own, for the server's is waiting for it.
const INSIDE: &str = "HELIX_INSIDE_SERVER";

/// The socket of the server whose files these are: set for the file manager beside a client,
/// so that all it opens goes to that client, wherever the file is.
pub const SERVER: &str = "HELIX_SERVER";

/// What a client's terminal is, for what the server runs: taken on from each client.
const CLIENTS_ENV: [&str; 13] = [
    "REX_BLOCK",
    "REX_SERVER",
    "REX_BIN_DIR",
    "TERM",
    "COLORTERM",
    "TERM_PROGRAM",
    "TERM_PROGRAM_VERSION",
    "WAYLAND_DISPLAY",
    "DISPLAY",
    "SSH_AUTH_SOCK",
    "TMUX",
    "TMUX_PANE",
    "KITTY_WINDOW_ID",
];

/// The files an `hx` was asked to open.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Open {
    pub files: Vec<(OsString, Vec<(usize, usize)>)>,
    /// `--vsplit` or `--hsplit`.
    pub vertical: Option<bool>,
}

impl Open {
    fn of(args: &Args) -> Self {
        Self {
            files: args
                .files
                .iter()
                .map(|(path, at)| (path.into(), at.iter().map(|p| (p.row, p.col)).collect()))
                .collect(),
            vertical: args.split.map(|split| split == Layout::Vertical),
        }
    }

    pub fn paths(&self) -> impl Iterator<Item = (PathBuf, Vec<Position>)> + '_ {
        self.files.iter().map(|(path, at)| {
            let at = at.iter().map(|&(row, col)| Position::new(row, col));
            (path.into(), at.collect())
        })
    }

    pub fn split(&self) -> Option<Layout> {
        self.vertical.map(|vertical| {
            if vertical {
                Layout::Vertical
            } else {
                Layout::Horizontal
            }
        })
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
struct Size {
    rows: u16,
    cols: u16,
    width: u16,
    height: u16,
}

/// The first thing a client says.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Hello {
    version: u32,
    /// It has a terminal to show helix in.
    attach: bool,
    size: Size,
    open: Open,
    env: BTreeMap<String, String>,
}

/// What a second client is told of the one there is.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Taken {
    root: PathBuf,
    env: BTreeMap<String, String>,
}

/// What the server's helix hears about its clients.
#[derive(Debug)]
pub enum Event {
    /// There's a terminal again, and files to open in it, if any.
    Attached(Open, BTreeMap<String, String>),
    Open(Open),
    /// The client is gone, with its terminal.
    Lost,
    /// The client's shell has been in front, and it is back.
    Resumed,
    /// `:detach`
    Detach,
    /// `suspend` (C-z)
    Suspend,
    /// `:yazi`
    Yazi,
}

enum Command {
    Detach,
    Suspend,
    Exit(i32, mpsc::Sender<()>),
}

struct Handle {
    socket: PathBuf,
    commands: Mutex<mpsc::Sender<Command>>,
    wake: UnixStream,
    events: UnboundedSender<Event>,
}

static HANDLE: OnceLock<Handle> = OnceLock::new();
static EVENTS: Mutex<Option<UnboundedReceiver<Event>>> = Mutex::new(None);

/// The server's socket, when this helix is one.
pub fn socket() -> Option<&'static Path> {
    HANDLE.get().map(|handle| handle.socket.as_path())
}

/// The clients' news, for the one application there is.
pub fn events() -> Option<UnboundedReceiver<Event>> {
    EVENTS.lock().unwrap().take()
}

/// Has the application hear `event` when it is done with what it's doing. False without a
/// server.
pub fn tell(event: Event) -> bool {
    HANDLE
        .get()
        .is_some_and(|handle| handle.events.send(event).is_ok())
}

fn command(command: Command) {
    if let Some(handle) = HANDLE.get() {
        let _ = handle.commands.lock().unwrap().send(command);
        let _ = (&handle.wake).write_all(b"!");
    }
}

/// Lets the client go: helix has given its terminal back.
pub fn detach() {
    command(Command::Detach);
}

/// Has the client stop, for its shell to go on. `Event::Resumed` comes after.
pub fn suspend() {
    command(Command::Suspend);
}

/// Shows the client the last there is to see, and ends it with `code`.
pub fn finish(code: i32) {
    if HANDLE.get().is_none() {
        return;
    }
    let (done, wait) = mpsc::channel();
    command(Command::Exit(code, done));
    let _ = wait.recv_timeout(Duration::from_secs(3));
}

/// Takes on what a new client's terminal says about itself.
pub fn take_env(env: &BTreeMap<String, String>) {
    for name in CLIENTS_ENV {
        let new = env.get(name);
        if std::env::var(name).ok().as_ref() != new {
            match new {
                Some(value) => std::env::set_var(name, value),
                None => std::env::remove_var(name),
            }
        }
    }
}

/// What this process's terminal says about itself.
pub fn own_env() -> BTreeMap<String, String> {
    CLIENTS_ENV
        .iter()
        .filter_map(|name| Some((name.to_string(), std::env::var(name).ok()?)))
        .collect()
}

// ---- Which server ----

/// The folder of the sockets: only the user's.
fn folder() -> Result<PathBuf> {
    let dir = match std::env::var_os("XDG_RUNTIME_DIR").filter(|dir| !dir.is_empty()) {
        Some(dir) => PathBuf::from(dir).join("helix"),
        // SAFETY: always succeeds.
        None => std::env::temp_dir().join(format!("helix-{}", unsafe { libc::getuid() })),
    };
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(&dir)?;
    // SAFETY: always succeeds.
    if meta.uid() != unsafe { libc::getuid() } || !meta.is_dir() || meta.mode() & 0o077 != 0 {
        bail!("{} isn't only yours", dir.display());
    }
    Ok(dir)
}

/// The socket of the project at `root`. A path to a socket can't be long, so it is a hash,
/// with the folder's name for people.
fn socket_of(root: &Path) -> Result<PathBuf> {
    // FNV-1a: the same in every build.
    let hash = root
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
        });
    let name: String = root
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(24)
        .collect();
    Ok(folder()?.join(format!("{name}-{hash:016x}.sock")))
}

/// Whether a file is a program's own, to be edited while that program waits: a commit message,
/// a rebase's list.
fn is_a_programs(path: &Path) -> bool {
    path.components().any(|part| {
        matches!(
            part.as_os_str().to_str(),
            Some(".git" | ".jj" | ".hg" | ".svn")
        )
    })
}

/// The project these files are in, by the first; without files, the one around `cwd`. None
/// outside of a project.
fn project(files: &[PathBuf], cwd: &Path) -> Option<PathBuf> {
    if files.iter().any(|file| is_a_programs(file)) {
        return None;
    }
    let dir = match files.first() {
        Some(dir) if dir.is_dir() => dir.clone(),
        Some(file) => file.parent()?.to_path_buf(),
        None => cwd.to_path_buf(),
    };
    let (root, outside) = helix_loader::find_workspace_in(dir);
    (!outside).then_some(root)
}

// ---- What goes over the socket ----

/// A message: its kind, the length of what follows, and that.
fn frame(kind: u8, data: &[u8], out: &mut Vec<u8>) {
    out.push(kind);
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
}

/// Takes the first whole message off `input`.
fn unframe(input: &mut Vec<u8>) -> Option<(u8, Vec<u8>)> {
    let len = u32::from_le_bytes(input.get(1..5)?.try_into().unwrap()) as usize;
    if input.len() < 5 + len {
        return None;
    }
    let kind = input[0];
    let data = input[5..5 + len].to_vec();
    input.drain(..5 + len);
    Some((kind, data))
}

fn json<T: Serialize>(value: &T) -> Vec<u8> {
    serde_json::to_vec(value).expect("plain data")
}

fn would_block(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}

/// Reads what there is, up to a point. False at the end.
fn read_some(mut from: impl Read, into: &mut Vec<u8>) -> bool {
    let mut buf = [0; 64 * 1024];
    match from.read(&mut buf) {
        Ok(0) => false,
        Ok(n) => {
            into.extend_from_slice(&buf[..n]);
            true
        }
        Err(err) => would_block(&err),
    }
}

/// Writes what can be. False when it never will.
fn write_some(mut to: impl Write, from: &mut Vec<u8>) -> bool {
    match to.write(from) {
        Ok(n) => {
            from.drain(..n);
            true
        }
        Err(err) => would_block(&err),
    }
}

fn poll(fds: &mut [libc::pollfd]) {
    // SAFETY: the slice is valid for its length. Interrupted, nothing is ready.
    if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) } < 0 {
        fds.iter_mut().for_each(|fd| fd.revents = 0);
    }
}

fn watch(fd: RawFd, read: bool, write: bool) -> libc::pollfd {
    libc::pollfd {
        fd,
        events: if read { libc::POLLIN } else { 0 } | if write { libc::POLLOUT } else { 0 },
        revents: 0,
    }
}

const READABLE: i16 = libc::POLLIN | libc::POLLHUP | libc::POLLERR;

// ---- The server ----

/// Makes this process the server of the project at `root`: gives it a terminal of its own, and
/// waits for the client that started it. Its files go into `args`.
pub async fn start(root: &Path, args: &mut Args) -> Result<()> {
    helix_stdx::env::set_current_working_dir(root)?;
    let socket = socket_of(root)?;
    let _ = std::fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket)
        .with_context(|| format!("can't listen on {}", socket.display()))?;
    listener.set_nonblocking(true)?;
    std::env::set_var(INSIDE, &socket);
    std::env::remove_var(SERVER);
    // The client waits for this line.
    println!("ready");

    let (mut master, mut slave) = (-1, -1);
    let size = winsize(Size {
        rows: 24,
        cols: 80,
        ..Size::default()
    });
    // SAFETY: plain system calls on descriptors made here. This process leads its session (the
    // client had it do so), so the terminal can be its own.
    let master = unsafe {
        let (no_name, no_modes) = (std::ptr::null_mut(), std::ptr::null_mut());
        if libc::openpty(&mut master, &mut slave, no_name, no_modes, &mut { size }) != 0 {
            return Err(io::Error::last_os_error()).context("no pseudo terminal");
        }
        libc::fcntl(master, libc::F_SETFD, libc::FD_CLOEXEC);
        libc::fcntl(master, libc::F_SETFL, libc::O_NONBLOCK);
        libc::ioctl(slave, libc::TIOCSCTTY as _, 0);
        for fd in 0..3 {
            libc::dup2(slave, fd);
        }
        if slave > 2 {
            libc::close(slave);
        }
        File::from_raw_fd(master)
    };

    let (wake, woken) = UnixStream::pair()?;
    woken.set_nonblocking(true)?;
    let (commands, orders) = mpsc::channel();
    let (tx, mut events) = unbounded_channel();
    let pump = Pump {
        root: root.to_path_buf(),
        listener,
        master,
        woken,
        orders,
        events: tx.clone(),
        client: None,
        others: Vec::new(),
        to_pty: Vec::new(),
    };
    let _ = HANDLE.set(Handle {
        socket,
        commands: Mutex::new(commands),
        wake,
        events: tx,
    });
    std::thread::Builder::new()
        .name("server".into())
        .spawn(move || pump.run())?;

    match tokio::time::timeout(Duration::from_secs(10), events.recv()).await {
        Ok(Some(Event::Attached(open, _))) => {
            args.split = open.split();
            args.files = open.paths().collect();
        }
        _ => {
            remove_socket();
            bail!("no client came")
        }
    }
    *EVENTS.lock().unwrap() = Some(events);
    Ok(())
}

/// So that the next `hx` starts another. Only ours: that one may have come already.
fn remove_socket() {
    if let Some(handle) = HANDLE.get() {
        let _ = std::fs::remove_file(&handle.socket);
    }
}

fn winsize(size: Size) -> libc::winsize {
    libc::winsize {
        ws_row: size.rows,
        ws_col: size.cols,
        ws_xpixel: size.width,
        ws_ypixel: size.height,
    }
}

/// Another process on the socket.
struct Peer {
    stream: UnixStream,
    input: Vec<u8>,
    output: Vec<u8>,
    env: BTreeMap<String, String>,
    /// It has heard all it will.
    done: bool,
}

/// How much waits for a slow terminal before helix has to.
const FULL: usize = 1024 * 1024;

struct Pump {
    root: PathBuf,
    listener: UnixListener,
    master: File,
    woken: UnixStream,
    orders: mpsc::Receiver<Command>,
    events: UnboundedSender<Event>,
    client: Option<Peer>,
    /// Those that haven't said what they want, or are being told something last.
    others: Vec<Peer>,
    to_pty: Vec<u8>,
}

impl Pump {
    fn run(mut self) {
        loop {
            let room = self.client.as_ref().is_none_or(|c| c.output.len() < FULL);
            let mut fds = vec![
                watch(self.woken.as_raw_fd(), true, false),
                watch(self.listener.as_raw_fd(), true, false),
                watch(self.master.as_raw_fd(), room, !self.to_pty.is_empty()),
            ];
            let to_pty = self.to_pty.len();
            for peer in self.client.iter().chain(&self.others) {
                // A client pasting a lot waits for helix to take it.
                let read = to_pty < FULL;
                let write = !peer.output.is_empty();
                fds.push(watch(peer.stream.as_raw_fd(), read, write));
            }
            poll(&mut fds);

            if fds[2].revents & libc::POLLOUT != 0 {
                write_some(&self.master, &mut self.to_pty);
            }
            if fds[2].revents & READABLE != 0 && room {
                self.show();
            }
            let ready: Vec<i16> = fds[3..].iter().map(|fd| fd.revents).collect();
            let had_client = self.client.is_some();
            let mut ready = ready.into_iter();
            if had_client {
                let revents = ready.next().unwrap();
                self.serve_client(revents);
            }
            let others = std::mem::take(&mut self.others);
            for (mut peer, revents) in others.into_iter().zip(ready) {
                let open = revents & READABLE == 0 || read_some(&peer.stream, &mut peer.input);
                let written = peer.output.is_empty() || write_some(&peer.stream, &mut peer.output);
                if !open || !written || (peer.done && peer.output.is_empty()) {
                    continue;
                }
                match unframe(&mut peer.input) {
                    Some((b'H', hello)) if !peer.done => self.greet(peer, &hello),
                    _ => self.others.push(peer),
                }
            }
            if fds[1].revents & READABLE != 0 {
                if let Ok((stream, _)) = self.listener.accept() {
                    let _ = stream.set_nonblocking(true);
                    self.others.push(Peer {
                        stream,
                        input: Vec::new(),
                        output: Vec::new(),
                        env: BTreeMap::new(),
                        done: false,
                    });
                }
            }
            if fds[0].revents & READABLE != 0 {
                read_some(&self.woken, &mut Vec::new());
                while let Ok(order) = self.orders.try_recv() {
                    self.obey(order);
                }
            }
        }
    }

    /// Passes on what helix drew. Without a client it's gone: the next one gets it all anew.
    fn show(&mut self) -> bool {
        let mut drawn = Vec::new();
        let more = read_some(&self.master, &mut drawn) && !drawn.is_empty();
        if let Some(client) = self.client.as_mut().filter(|_| !drawn.is_empty()) {
            frame(b'O', &drawn, &mut client.output);
            // Now, rather than a turn later.
            write_some(&client.stream, &mut client.output);
        }
        more
    }

    fn serve_client(&mut self, revents: i16) {
        let Some(client) = &mut self.client else {
            return;
        };
        let open = revents & READABLE == 0 || read_some(&client.stream, &mut client.input);
        let written = client.output.is_empty() || write_some(&client.stream, &mut client.output);
        let mut resumed = false;
        while let Some((kind, data)) = unframe(&mut client.input) {
            match kind {
                b'I' => self.to_pty.extend_from_slice(&data),
                b'W' | b'C' => {
                    if let Ok(size) = serde_json::from_slice(&data) {
                        resize(&self.master, size);
                    }
                    resumed |= kind == b'C';
                }
                _ => {}
            }
        }
        if !self.to_pty.is_empty() {
            write_some(&self.master, &mut self.to_pty);
        }
        if resumed {
            let _ = self.events.send(Event::Resumed);
        }
        if !open || !written {
            self.client = None;
            self.to_pty.clear();
            let _ = self.events.send(Event::Lost);
        }
    }

    /// Somebody says what they came for.
    fn greet(&mut self, mut peer: Peer, hello: &[u8]) {
        let hello: Hello = serde_json::from_slice(hello).unwrap_or_default();
        let (kind, answer) = if hello.version != VERSION {
            (b'V', Vec::new())
        } else if let Some(client) = &self.client {
            let taken = Taken {
                root: self.root.clone(),
                env: client.env.clone(),
            };
            let _ = self.events.send(Event::Open(hello.open));
            (b'T', json(&taken))
        } else if !hello.attach {
            (b'N', Vec::new())
        } else {
            resize(&self.master, hello.size);
            frame(b'A', &[], &mut peer.output);
            peer.env = hello.env.clone();
            self.client = Some(peer);
            let _ = self.events.send(Event::Attached(hello.open, hello.env));
            return;
        };
        frame(kind, &answer, &mut peer.output);
        peer.done = true;
        self.others.push(peer);
    }

    fn obey(&mut self, order: Command) {
        // Helix wrote all it had to before it said this.
        while self.show() {}
        match order {
            Command::Suspend => {
                if let Some(client) = &mut self.client {
                    frame(b'S', &[], &mut client.output);
                }
            }
            Command::Detach => {
                if let Some(mut client) = self.client.take() {
                    frame(b'D', &[], &mut client.output);
                    client.done = true;
                    self.others.push(client);
                }
            }
            Command::Exit(code, done) => {
                remove_socket();
                if let Some(client) = &mut self.client {
                    frame(b'X', &code.to_le_bytes(), &mut client.output);
                    let _ = client.stream.set_nonblocking(false);
                    let _ = client
                        .stream
                        .set_write_timeout(Some(Duration::from_secs(2)));
                    let _ = client.stream.write_all(&client.output);
                }
                let _ = done.send(());
            }
        }
    }
}

fn resize(master: &File, size: Size) {
    // SAFETY: a valid descriptor and struct. Helix gets SIGWINCH if it changed.
    unsafe { libc::ioctl(master.as_raw_fd(), libc::TIOCSWINSZ as _, &winsize(size)) };
}

// ---- The client ----

/// Shows the project's helix here, or hands it the files if it's shown elsewhere. The code to
/// exit with; None if this `hx` is to be a helix of its own.
pub fn client(args: &Args, config: &Config) -> Result<Option<i32>> {
    let special = args.standalone || args.load_tutor || args.config_file.is_some();
    if special || std::env::var_os(INSIDE).is_some() {
        return Ok(None);
    }
    let attach = io::stdin().is_terminal() && io::stdout().is_terminal();
    let files: Vec<PathBuf> = args.files.keys().cloned().collect();
    // Something is piped in, to be edited.
    if !attach && files.is_empty() {
        return Ok(None);
    }

    let beside = std::env::var_os(SERVER)
        .filter(|_| !files.iter().any(|file| is_a_programs(file)))
        .and_then(|socket| UnixStream::connect(socket).ok());
    let from_beside = beside.is_some();
    let stream = match beside {
        Some(stream) => stream,
        None if !config.editor.server.enable => return Ok(None),
        None => {
            let Some(root) = project(&files, &helix_stdx::env::current_working_dir()) else {
                return Ok(None);
            };
            match connect(&root, attach, args.verbosity)? {
                Some(stream) => stream,
                None => return Ok(None),
            }
        }
    };

    let mut client = Client {
        stream,
        input: Vec::new(),
        output: Vec::new(),
        modes: None,
    };
    let hello = Hello {
        version: VERSION,
        attach,
        size: size(),
        open: Open::of(args),
        env: own_env(),
    };
    let mut first = Vec::new();
    frame(b'H', &json(&hello), &mut first);
    client.stream.write_all(&first)?;
    let (kind, data) = loop {
        if let Some(answer) = unframe(&mut client.input) {
            break answer;
        }
        if !read_some(&client.stream, &mut client.input) {
            bail!("helix's server for this project ended before it answered; try again");
        }
    };
    match kind {
        b'A' => client.run().map(Some),
        b'T' => {
            let taken: Taken = serde_json::from_slice(&data).unwrap_or_default();
            show_where(&taken, from_beside);
            Ok(Some(0))
        }
        b'V' => bail!(
            "this project's helix is still running an older version: quit it there, \
             or use `hx --standalone`"
        ),
        _ => Ok(None),
    }
}

/// Connects to the project's server, started first if it has to be and there's a terminal for
/// it.
fn connect(root: &Path, start: bool, verbosity: u64) -> Result<Option<UnixStream>> {
    let socket = socket_of(root)?;
    if let Ok(stream) = UnixStream::connect(&socket) {
        return Ok(Some(stream));
    }
    if !start {
        return Ok(None);
    }
    // Two at once start one.
    let lock = File::options()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(socket.with_extension("lock"))?;
    // SAFETY: a valid descriptor; let go when it closes.
    unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) };
    if let Ok(stream) = UnixStream::connect(&socket) {
        return Ok(Some(stream));
    }

    let mut server = std::process::Command::new(std::env::current_exe()?);
    server.arg("--serve").arg(root).current_dir(root);
    if verbosity > 0 {
        server.arg(format!("-{}", "v".repeat(verbosity as usize)));
    }
    server
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    // SAFETY: setsid is safe to call between fork and exec. The server is of no terminal: it
    // lives on when this one closes.
    unsafe {
        server.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut server = server.spawn().context("can't start helix's server")?;
    let mut line = [0; 6];
    if server.stdout.take().unwrap().read_exact(&mut line).is_err() {
        let mut why = String::new();
        let _ = server.stderr.take().unwrap().read_to_string(&mut why);
        bail!("helix's server didn't start: {}", why.trim());
    }
    Ok(Some(UnixStream::connect(&socket)?))
}

/// The terminal this is in.
fn size() -> Size {
    let mut size = winsize(Size::default());
    // SAFETY: a valid descriptor and struct.
    unsafe { libc::ioctl(1, libc::TIOCGWINSZ as _, &mut size) };
    Size {
        rows: size.ws_row,
        cols: size.ws_col,
        width: size.ws_xpixel,
        height: size.ws_ypixel,
    }
}

/// Goes to the terminal helix is in, where that can be done, or says where it is.
fn show_where(taken: &Taken, quiet: bool) {
    if let Some(block) = taken.env.get("REX_BLOCK") {
        if crate::file_manager::focus(block, &taken.env) {
            return;
        }
    }
    if !quiet && io::stdout().is_terminal() {
        let root = helix_stdx::path::fold_home_dir(&taken.root);
        println!("{} is open in a helix already", root.display());
    }
}

struct Client {
    stream: UnixStream,
    input: Vec<u8>,
    output: Vec<u8>,
    /// How the terminal was, while it's helix's.
    modes: Option<libc::termios>,
}

impl Client {
    fn raw(&mut self) {
        // SAFETY: a valid descriptor, and a struct filled before it's used.
        unsafe {
            let mut modes = std::mem::zeroed();
            if libc::tcgetattr(0, &mut modes) != 0 {
                return;
            }
            self.modes.get_or_insert(modes);
            libc::cfmakeraw(&mut modes);
            libc::tcsetattr(0, libc::TCSANOW, &modes);
        }
    }

    fn cooked(&mut self) {
        if let Some(modes) = self.modes.take() {
            // SAFETY: a valid descriptor and struct.
            unsafe { libc::tcsetattr(0, libc::TCSADRAIN, &modes) };
        }
    }

    fn run(mut self) -> Result<i32> {
        use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM, SIGWINCH};
        let (resized, tx) = UnixStream::pair()?;
        signal_hook::low_level::pipe::register(SIGWINCH, tx)?;
        let (ended, tx) = UnixStream::pair()?;
        for signal in [SIGHUP, SIGINT, SIGTERM] {
            signal_hook::low_level::pipe::register(signal, tx.try_clone()?)?;
        }
        for signal in [&resized, &ended] {
            signal.set_nonblocking(true)?;
        }
        self.raw();
        // It may have changed since it was told.
        frame(b'W', &json(&size()), &mut self.output);
        let result = self.pass(&resized, &ended);
        self.cooked();
        result
    }

    fn pass(&mut self, resized: &UnixStream, ended: &UnixStream) -> Result<i32> {
        self.stream.set_nonblocking(true)?;
        // SAFETY: standard output, left open.
        let screen = std::mem::ManuallyDrop::new(unsafe { File::from_raw_fd(1) });
        // SAFETY: standard input, left open.
        let keys = std::mem::ManuallyDrop::new(unsafe { File::from_raw_fd(0) });
        loop {
            while let Some((kind, data)) = unframe(&mut self.input) {
                match kind {
                    b'O' => (&*screen).write_all(&data)?,
                    b'X' => return Ok(i32::from_le_bytes(data.try_into().unwrap_or_default())),
                    b'D' => {
                        println!("Detached: `hx` here brings it back.\r");
                        return Ok(0);
                    }
                    b'S' => {
                        self.cooked();
                        // SAFETY: stops this process group, as helix itself does (see
                        // `Application::handle_signals`).
                        unsafe { libc::kill(0, libc::SIGSTOP) };
                        self.raw();
                        frame(b'C', &json(&size()), &mut self.output);
                    }
                    _ => {}
                }
            }
            let mut fds = [
                watch(0, self.output.len() < FULL, false),
                watch(self.stream.as_raw_fd(), true, !self.output.is_empty()),
                watch(resized.as_raw_fd(), true, false),
                watch(ended.as_raw_fd(), true, false),
            ];
            poll(&mut fds);
            if fds[0].revents & READABLE != 0 {
                let mut typed = Vec::new();
                if !read_some(&*keys, &mut typed) {
                    return Ok(0); // the terminal is gone
                }
                if !typed.is_empty() {
                    frame(b'I', &typed, &mut self.output);
                }
            }
            if fds[2].revents & READABLE != 0 {
                read_some(resized, &mut Vec::new());
                frame(b'W', &json(&size()), &mut self.output);
            }
            if fds[3].revents & READABLE != 0 {
                (&*screen).write_all(AS_IT_WAS)?;
                return Ok(1);
            }
            let written = self.output.is_empty() || write_some(&self.stream, &mut self.output);
            let open = fds[1].revents & READABLE == 0 || read_some(&self.stream, &mut self.input);
            if (!written || !open) && !has_frame(&self.input) {
                (&*screen).write_all(AS_IT_WAS)?;
                self.cooked();
                bail!(
                    "helix's server for this project ended unexpectedly; {} may say why",
                    helix_loader::log_file().display()
                );
            }
        }
    }
}

fn has_frame(input: &[u8]) -> bool {
    input
        .get(1..5)
        .is_some_and(|len| input.len() >= 5 + u32::from_le_bytes(len.try_into().unwrap()) as usize)
}

/// Undoes what helix does to a terminal, when helix can't: its keyboard and mouse modes, the
/// cursor, the background, the other screen.
const AS_IT_WAS: &[u8] = b"\x1b[<u\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[?1004l\
\x1b[?2004l\x1b[0 q\x1b]111\x1b\\\x1b[?25h\x1b[?1049l";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_come_out_whole() {
        let mut wire = Vec::new();
        frame(b'I', b"jk", &mut wire);
        frame(b'W', b"", &mut wire);
        let mut input = wire[..6].to_vec();
        assert_eq!(unframe(&mut input), None);
        assert!(!has_frame(&input));
        input.extend_from_slice(&wire[6..]);
        assert_eq!(unframe(&mut input), Some((b'I', b"jk".to_vec())));
        assert_eq!(unframe(&mut input), Some((b'W', vec![])));
        assert!(input.is_empty());
    }

    #[test]
    fn a_project_is_where_its_repository_is() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("trip-planner");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::create_dir_all(root.join("src/ui")).unwrap();
        let at = |file: &str| project(&[root.join(file)], Path::new("/"));
        assert_eq!(at("src/main.rs"), Some(root.clone()));
        assert_eq!(at("src/ui"), Some(root.clone()));
        assert_eq!(project(&[], &root.join("src")), Some(root.clone()));
        // `git commit` waits for its editor.
        assert_eq!(at(".git/COMMIT_EDITMSG"), None);
        assert_eq!(project(&[dir.path().join("notes.md")], &root), None);
    }

    #[test]
    fn files_keep_their_places() {
        let mut args = Args::default();
        args.files
            .insert("/a b/c.rs".into(), vec![Position::new(4, 2)]);
        args.split = Some(Layout::Horizontal);
        let open: Open = serde_json::from_slice(&json(&Open::of(&args))).unwrap();
        let files: Vec<_> = open.paths().collect();
        assert_eq!(files, [("/a b/c.rs".into(), vec![Position::new(4, 2)])]);
        assert_eq!(open.split(), Some(Layout::Horizontal));
    }
}
