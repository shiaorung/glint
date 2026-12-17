//! An in-process pipe with the same shape as the named pipe: a listener handing out
//! connected byte streams. Used by tests and by the self-test where no OS pipe exists.

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::sync::mpsc::{self, Receiver, Sender};

use crate::ipc_server::Listener;

/// One end of a connection.
pub struct MemoryConn {
    tx: Sender<Vec<u8>>,
    rx: Receiver<Vec<u8>>,
    pending: VecDeque<u8>,
}

impl MemoryConn {
    /// Two connected ends.
    pub fn pair() -> (Self, Self) {
        let (a_tx, b_rx) = mpsc::channel();
        let (b_tx, a_rx) = mpsc::channel();
        (
            Self {
                tx: a_tx,
                rx: a_rx,
                pending: VecDeque::new(),
            },
            Self {
                tx: b_tx,
                rx: b_rx,
                pending: VecDeque::new(),
            },
        )
    }
}

impl Read for MemoryConn {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pending.is_empty() {
            match self.rx.recv() {
                Ok(bytes) => self.pending.extend(bytes),
                Err(_) => return Ok(0), // the other end hung up
            }
        }
        self.pending.read(buf)
    }
}

impl Write for MemoryConn {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.tx
            .send(buf.to_vec())
            .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The listening side.
pub struct MemoryListener(Receiver<MemoryConn>);

/// Makes client connections to a [`MemoryListener`].
#[derive(Clone)]
pub struct MemoryConnector(Sender<MemoryConn>);

/// A listener and a way to connect to it.
pub fn memory_pipe() -> (MemoryListener, MemoryConnector) {
    let (tx, rx) = mpsc::channel();
    (MemoryListener(rx), MemoryConnector(tx))
}

impl MemoryConnector {
    /// Connects; the listener's next `accept` returns the other end.
    pub fn connect(&self) -> io::Result<MemoryConn> {
        let (client, server) = MemoryConn::pair();
        self.0
            .send(server)
            .map_err(|_| io::Error::from(io::ErrorKind::ConnectionRefused))?;
        Ok(client)
    }
}

impl Listener for MemoryListener {
    type Conn = MemoryConn;

    fn accept(&mut self) -> io::Result<MemoryConn> {
        self.0
            .recv()
            .map_err(|_| io::Error::from(io::ErrorKind::ConnectionAborted))
    }
}
