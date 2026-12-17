//! The service end of the CLI pipe. Each connection gets a thread; each request
//! becomes an [`Event::Request`] for the control loop, and the answer goes back on the
//! same connection.

use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use glint_core::ipc::{self, Failure, Response};

use crate::service::Event;

/// Longest a client waits for an answer. A save of the longest buffer finishes far
/// sooner; this only bounds a wedged service.
pub const ANSWER_TIMEOUT: Duration = Duration::from_secs(30);

/// Something that accepts client connections.
pub trait Listener: Send + 'static {
    /// A connected client.
    type Conn: Read + Write + Send + 'static;

    /// Waits for the next client.
    fn accept(&mut self) -> io::Result<Self::Conn>;
}

/// Accepts clients on its own thread until `stop` is set (then one more connection,
/// for example a dummy one, wakes it to exit).
pub fn start<L: Listener>(
    mut listener: L,
    events: Sender<Event>,
    stop: Arc<AtomicBool>,
) -> io::Result<JoinHandle<()>> {
    let events = Arc::new(Mutex::new(events));
    std::thread::Builder::new()
        .name("glint-ipc".into())
        .spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                let conn = match listener.accept() {
                    Ok(conn) => conn,
                    Err(error) => {
                        tracing::warn!(%error, "pipe accept failed");
                        std::thread::sleep(Duration::from_millis(200));
                        continue;
                    }
                };
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                let events = Arc::clone(&events);
                let _ = std::thread::Builder::new()
                    .name("glint-ipc-client".into())
                    .spawn(move || handle(conn, &events));
            }
        })
}

fn handle(mut conn: impl Read + Write, events: &Mutex<Sender<Event>>) {
    let result = ipc::serve(&mut conn, |request| {
        let (tx, rx) = mpsc::channel();
        let sent = events
            .lock()
            .map(|events| events.send(Event::Request(request, tx)).is_ok())
            .unwrap_or(false);
        if !sent {
            return Response::Failed(Failure::Io("the service is stopping".into()));
        }
        rx.recv_timeout(ANSWER_TIMEOUT)
            .unwrap_or_else(|_| Response::Failed(Failure::Io("no answer in time".into())))
    });
    if let Err(error) = result {
        tracing::info!(%error, "client connection ended");
    }
}
