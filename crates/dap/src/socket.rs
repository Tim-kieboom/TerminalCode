//! The socket an adapter that is only a server dials in on (delve's `--client-addr`): the editor
//! listens, starts the adapter with the address in its command and takes the one connection.
//!
//! Where the system has unix sockets the address is `unix:<path>` of a socket in a folder only the
//! user can use (mode `0700`), so no other user or process can reach it; elsewhere it is
//! `127.0.0.1:<port>`. The listener is closed as soon as the adapter has connected, so nobody
//! can connect after it, and the folder goes with the client.
//!
//! The connection is made on a thread of its own and the streams of the client wait for it, so
//! starting an adapter never makes the editor wait for the adapter to be ready.

use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};

/// How long an adapter has to dial in.
pub(crate) const PATIENCE: Duration = Duration::from_secs(30);
/// How often the listener is looked at.
const POLL: Duration = Duration::from_millis(10);

/// Which kind of socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    #[cfg(unix)]
    Unix,
    #[cfg_attr(all(unix, not(test)), allow(dead_code))]
    Tcp,
}

impl Kind {
    /// What the system has: a unix socket where there are any.
    pub(crate) const fn preferred() -> Self {
        #[cfg(unix)]
        {
            Self::Unix
        }
        #[cfg(not(unix))]
        {
            Self::Tcp
        }
    }
}

pub(crate) enum Stream {
    #[cfg(unix)]
    Unix(UnixStream),
    Tcp(TcpStream),
}

impl Stream {
    fn try_clone(&self) -> io::Result<Self> {
        match self {
            #[cfg(unix)]
            Self::Unix(stream) => stream.try_clone().map(Self::Unix),
            Self::Tcp(stream) => stream.try_clone().map(Self::Tcp),
        }
    }
}

impl Read for Stream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self {
            #[cfg(unix)]
            Self::Unix(stream) => stream.read(buffer),
            Self::Tcp(stream) => stream.read(buffer),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        match self {
            #[cfg(unix)]
            Self::Unix(stream) => stream.write(buffer),
            Self::Tcp(stream) => stream.write(buffer),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            #[cfg(unix)]
            Self::Unix(stream) => stream.flush(),
            Self::Tcp(stream) => stream.flush(),
        }
    }
}

/// What listens, and the address to give the adapter.
pub(crate) struct Listening {
    listener: Listener,
    address: String,
    /// The private folder of a unix socket, removed with this.
    folder: Option<PathBuf>,
}

enum Listener {
    #[cfg(unix)]
    Unix(UnixListener),
    Tcp(TcpListener),
}

/// Where private folders are made: the runtime folder of the user when there is one (it is theirs
/// alone), else the temporary folder, where the private folder keeps others out.
pub(crate) fn base_folder() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|folder| folder.is_dir())
        .unwrap_or_else(std::env::temp_dir)
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

impl Listening {
    /// Listens, with the private folder of a unix socket made in `base`.
    pub(crate) fn new_in(kind: Kind, base: &std::path::Path) -> io::Result<Self> {
        match kind {
            #[cfg(unix)]
            Kind::Unix => Self::unix(base),
            Kind::Tcp => Self::tcp(),
        }
    }

    fn tcp() -> io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        listener.set_nonblocking(true)?;
        let address = format!("127.0.0.1:{}", listener.local_addr()?.port());
        Ok(Self {
            listener: Listener::Tcp(listener),
            address,
            folder: None,
        })
    }

    #[cfg(unix)]
    fn unix(base: &std::path::Path) -> io::Result<Self> {
        use std::os::unix::fs::DirBuilderExt;
        let folder = base.join(format!(
            "trcode-dap-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::DirBuilder::new().mode(0o700).create(&folder)?;
        let path = folder.join("dap.sock");
        let made = UnixListener::bind(&path).and_then(|listener| {
            listener.set_nonblocking(true)?;
            Ok(listener)
        });
        match made {
            Ok(listener) => Ok(Self {
                listener: Listener::Unix(listener),
                address: format!("unix:{}", path.display()),
                folder: Some(folder),
            }),
            Err(error) => {
                let _ = std::fs::remove_dir_all(&folder);
                Err(error)
            }
        }
    }

    /// What the adapter is given in the place of the address.
    pub(crate) fn address(&self) -> &str {
        &self.address
    }

    /// The private folder, so that it can be removed when the client goes.
    pub(crate) fn folder(&self) -> Option<PathBuf> {
        self.folder.clone()
    }

    /// The one connection, or why there is none: nobody dialed in within `patience`, `give_up`
    /// says the adapter is gone, or the client was dropped (`abandoned`). The listener is closed
    /// (and its socket file removed) before this returns, whatever the answer.
    fn accept(
        self,
        patience: Duration,
        abandoned: &AtomicBool,
        give_up: &dyn Fn() -> bool,
    ) -> io::Result<Stream> {
        let until = Instant::now() + patience;
        let result = loop {
            let attempt = match &self.listener {
                #[cfg(unix)]
                Listener::Unix(listener) => {
                    listener.accept().map(|(stream, _)| Stream::Unix(stream))
                }
                Listener::Tcp(listener) => listener.accept().map(|(stream, _)| Stream::Tcp(stream)),
            };
            match attempt {
                Ok(stream) => break Ok(stream),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(error) => break Err(error),
            }
            if abandoned.load(Ordering::SeqCst) {
                break Err(io::Error::other(
                    "the session ended before the adapter connected",
                ));
            }
            if give_up() {
                break Err(io::Error::other("the adapter ended before it connected"));
            }
            if Instant::now() >= until {
                break Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!(
                        "the adapter did not connect in {} seconds",
                        patience.as_secs().max(1)
                    ),
                ));
            }
            std::thread::sleep(POLL);
        };
        // Nobody else may connect now: the socket goes before the connection is used.
        if let Some(folder) = &self.folder {
            let _ = std::fs::remove_file(folder.join("dap.sock"));
        }
        let stream = result?;
        // A connection that is taken is blocking, whatever the listener was.
        match &stream {
            #[cfg(unix)]
            Stream::Unix(stream) => stream.set_nonblocking(false)?,
            Stream::Tcp(stream) => {
                stream.set_nonblocking(false)?;
                stream.set_nodelay(true)?;
            }
        }
        Ok(stream)
    }
}

/// Where the connection will be, for the streams that wait for it.
#[derive(Default)]
pub(crate) struct Slot {
    stream: Mutex<Option<Result<Stream, String>>>,
    ready: Condvar,
}

impl Slot {
    fn set(&self, outcome: Result<Stream, String>) {
        *self
            .stream
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(outcome);
        self.ready.notify_all();
    }

    /// A handle on the connection once there is one; the reason there is none otherwise.
    fn wait(&self) -> io::Result<Stream> {
        let mut guard = self
            .stream
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            match guard.as_ref() {
                Some(Ok(stream)) => return stream.try_clone(),
                Some(Err(why)) => return Err(io::Error::other(why.clone())),
                None => {
                    guard = self
                        .ready
                        .wait(guard)
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                }
            }
        }
    }
}

/// Starts waiting for the adapter on a thread of its own: the slot is filled when it has
/// connected, or with why it did not.
pub(crate) fn accept_in_background(
    listening: Listening,
    patience: Duration,
    abandoned: Arc<AtomicBool>,
    give_up: impl Fn() -> bool + Send + 'static,
) -> Arc<Slot> {
    let slot = Arc::new(Slot::default());
    let filling = Arc::clone(&slot);
    std::thread::spawn(move || {
        let outcome = listening
            .accept(patience, &abandoned, &give_up)
            .map_err(|error| error.to_string());
        filling.set(outcome);
    });
    slot
}

/// The reading side of the connection: the first read waits for it.
pub(crate) struct LateReader {
    slot: Arc<Slot>,
    stream: Option<Stream>,
}

/// The writing side: the first write waits for it.
pub(crate) struct LateWriter {
    slot: Arc<Slot>,
    stream: Option<Stream>,
}

pub(crate) fn late(slot: &Arc<Slot>) -> (LateReader, LateWriter) {
    (
        LateReader {
            slot: Arc::clone(slot),
            stream: None,
        },
        LateWriter {
            slot: Arc::clone(slot),
            stream: None,
        },
    )
}

impl Read for LateReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.stream.is_none() {
            self.stream = Some(self.slot.wait()?);
        }
        match self.stream.as_mut() {
            Some(stream) => stream.read(buffer),
            None => Ok(0),
        }
    }
}

impl Write for LateWriter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if self.stream.is_none() {
            self.stream = Some(self.slot.wait()?);
        }
        match self.stream.as_mut() {
            Some(stream) => stream.write(buffer),
            None => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.stream.as_mut() {
            Some(stream) => stream.flush(),
            None => Ok(()),
        }
    }
}
