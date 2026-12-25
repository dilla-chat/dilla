//! The fixture relay behind a socket, as the two programs reach the instance: "everything from this seq on".

use crate::support::Relay;
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

const PATIENCE: Duration = Duration::from_secs(10);

/// One answer: the rows as `group_apply` takes them, and the seq they are complete through.
pub struct Page {
    pub handshakes: Vec<u8>,
    pub messages: Vec<u8>,
    pub through: u64,
}

pub struct Server {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    socket: std::path::PathBuf,
}

impl Server {
    pub fn start(socket: &Path, relay: Arc<Mutex<Relay>>) -> std::io::Result<Self> {
        let listener = UnixListener::bind(socket)?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let thread = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stopped.load(Ordering::Relaxed) {
                    return;
                }
                // A program killed while it asks breaks its own connection and nothing else.
                let _ = stream.and_then(|s| answer(s, &relay));
            }
        });
        Ok(Self {
            stop,
            thread: Some(thread),
            socket: socket.to_owned(),
        })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let woken = UnixStream::connect(&self.socket).is_ok();
        if let Some(thread) = self.thread.take().filter(|_| woken) {
            let _ = thread.join();
        }
    }
}

fn answer(mut stream: UnixStream, relay: &Mutex<Relay>) -> std::io::Result<()> {
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    let from = read_u64(&mut stream)?;
    let page = {
        let relay = relay.lock().unwrap_or_else(PoisonError::into_inner);
        Page {
            handshakes: relay.handshakes_from(from),
            messages: relay.messages_from(from),
            through: relay.through(),
        }
    };
    let mut bytes = page.through.to_le_bytes().to_vec();
    for part in [&page.handshakes, &page.messages] {
        bytes.extend((part.len() as u64).to_le_bytes());
        bytes.extend(part);
    }
    stream.write_all(&bytes)
}

pub fn fetch(socket: &Path, from: u64) -> std::io::Result<Page> {
    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.write_all(&from.to_le_bytes())?;
    let through = read_u64(&mut stream)?;
    let mut part = || {
        let len = read_u64(&mut stream)?;
        let mut bytes = Vec::new();
        Read::by_ref(&mut stream)
            .take(len)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 == len {
            Ok(bytes)
        } else {
            Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof))
        }
    };
    Ok(Page {
        handshakes: part()?,
        messages: part()?,
        through,
    })
}

fn read_u64(stream: &mut UnixStream) -> std::io::Result<u64> {
    let mut bytes = [0; 8];
    stream.read_exact(&mut bytes)?;
    Ok(u64::from_le_bytes(bytes))
}
