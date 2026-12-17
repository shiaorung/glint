//! The app's line to the service (the app is a client over the pipe), on its
//! own thread so the window never waits. It keeps the status fresh, fetches preview
//! frames while Studio shows them, carries the app's requests, and reconnects when
//! the service comes back. Whenever the service is not running, the app starts it,
//! at most once every [`RESTART_GAP`]: a window without its service is broken (only
//! the tray's Quit ends the service on purpose, and that closes the app too).

use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use glint_core::ipc::{Request, Response};

use crate::studio::PreviewPlan;

/// How often the status is refreshed.
const STATUS_EVERY: Duration = Duration::from_millis(250);
/// How often the mixer's meters ask for levels while they show: about 30
/// a second, enough for a meter, which falls smoothly between them on its own.
const LEVELS_EVERY: Duration = Duration::from_millis(33);
/// The longest the line sleeps between looks while Studio's preview or the meters
/// poll, so each is asked for on time.
const POLL_WAIT: Duration = Duration::from_millis(15);
/// How long to wait before trying the pipe again.
const RETRY: Duration = Duration::from_secs(1);
/// The least time between two starts of the service, so one that cannot start is not
/// started over and over.
pub const RESTART_GAP: Duration = Duration::from_secs(10);

/// Whether `request`, made while the service is away, waits for it: the app's own
/// edits do, so none is lost; polls are asked again, and the overlay's preview is
/// of the moment it was pressed, so it is let go rather than played late.
fn waits(request: &Request) -> bool {
    !matches!(
        request,
        Request::Status { .. }
            | Request::Preview { .. }
            | Request::Levels
            | Request::PreviewOverlay
    )
}

/// How long the line sleeps before it looks again, the status falling due in
/// `status_in`. While Studio's preview or the meters poll, often enough for their
/// rates; otherwise until the status is due, not about 67 times a second for
/// nothing. An ask wakes it at once either way.
fn wait(previews: Option<&PreviewPlan>, levels: bool, status_in: Duration) -> Duration {
    if previews.is_none() && !levels {
        return status_in.min(STATUS_EVERY);
    }
    let wait = previews.map_or(POLL_WAIT, |p| POLL_WAIT.min(p.every / 2));
    if levels {
        wait.min(LEVELS_EVERY / 2)
    } else {
        wait
    }
}

/// Whether the service may be started at `now`, last started at `last`.
fn may_start(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= RESTART_GAP)
}

/// What the window asks of the line.
#[derive(Debug)]
pub enum Ask {
    /// Send a request; its answer comes back as news.
    Request(Request),
    /// What preview frames Studio wants now, if any.
    Previews(Option<PreviewPlan>),
    /// Whether the mixer's meters show, so levels are asked for.
    Levels(bool),
    /// Whether Studio or System shows the sources (the apps with a window or sound
    /// open, the cameras), so the status lists them again.
    Sources(bool),
}

/// What the line tells the window.
#[derive(Debug)]
pub enum News {
    /// Connected, or not.
    Connected(bool),
    /// An answer, with the request it answers.
    Answer(Request, Response),
}

/// Something that can carry one request to the service and back.
pub trait Pipe {
    /// Connects, or says why not; `NotFound` means the service is not running.
    fn connect(&mut self) -> std::io::Result<()>;
    /// One request and its answer; an error drops the connection.
    fn call(&mut self, request: &Request) -> Result<Response, String>;
    /// Starts the service.
    fn start_service(&mut self);
}

/// Runs the line until the window goes away (`asks` closes or `news` fails).
pub fn run(mut pipe: impl Pipe, asks: &Receiver<Ask>, news: &dyn Fn(News) -> bool) {
    let mut connected = false;
    let mut started: Option<Instant> = None;
    let mut previews: Option<PreviewPlan> = None;
    let mut levels = false;
    let mut sources = false;
    let mut last_levels: Option<Instant> = None;
    let mut last_status: Option<Instant> = None;
    let mut last_preview: Option<Instant> = None;
    // Requests made while the service was away: they go once it is back, so an
    // edit made meanwhile is not lost.
    let mut pending: Vec<Request> = Vec::new();
    loop {
        if !connected {
            match pipe.connect() {
                Ok(()) => {
                    connected = true;
                    if !news(News::Connected(true)) {
                        return;
                    }
                }
                Err(error) => {
                    let now = Instant::now();
                    if error.kind() == std::io::ErrorKind::NotFound && may_start(started, now) {
                        started = Some(now);
                        pipe.start_service();
                    }
                    if !news(News::Connected(false)) {
                        return;
                    }
                    match asks.recv_timeout(RETRY) {
                        Ok(Ask::Previews(plan)) => previews = plan,
                        Ok(Ask::Levels(on)) => levels = on,
                        Ok(Ask::Sources(on)) => sources = on,
                        Ok(Ask::Request(request)) if waits(&request) => pending.push(request),
                        Ok(Ask::Request(_)) | Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                    continue;
                }
            }
        }
        let mut wanted: Vec<Request> = std::mem::take(&mut pending);
        let status_in =
            last_status.map_or(Duration::ZERO, |t| STATUS_EVERY.saturating_sub(t.elapsed()));
        match asks.recv_timeout(wait(previews.as_ref(), levels, status_in)) {
            Ok(Ask::Request(request)) => wanted.push(request),
            Ok(Ask::Previews(plan)) => previews = plan,
            Ok(Ask::Levels(on)) => levels = on,
            Ok(Ask::Sources(on)) => sources = on,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        while let Ok(ask) = asks.try_recv() {
            match ask {
                Ask::Request(request) => wanted.push(request),
                Ask::Previews(plan) => previews = plan,
                Ask::Levels(on) => levels = on,
                Ask::Sources(on) => sources = on,
            }
        }
        let due =
            |last: Option<Instant>, every: Duration| last.is_none_or(|t| t.elapsed() >= every);
        if due(last_status, STATUS_EVERY) {
            last_status = Some(Instant::now());
            wanted.push(Request::Status { sources });
        }
        if let Some(plan) = previews
            && due(last_preview, plan.every)
        {
            last_preview = Some(Instant::now());
            wanted.push(Request::Preview {
                width: plan.size.0,
                height: plan.size.1,
            });
        }
        if levels && due(last_levels, LEVELS_EVERY) {
            last_levels = Some(Instant::now());
            wanted.push(Request::Levels);
        }
        let mut queue = wanted.into_iter();
        while let Some(request) = queue.next() {
            if let Ok(response) = pipe.call(&request) {
                let set = matches!(
                    request,
                    Request::SetProfile(_) | Request::CaptureByDisplay { .. }
                );
                if !news(News::Answer(request, response)) {
                    return;
                }
                if set
                    && let Ok(profiles) = pipe.call(&Request::Profiles)
                    && !news(News::Answer(Request::Profiles, profiles))
                {
                    return;
                }
            } else {
                connected = false;
                pending.extend(std::iter::once(request).chain(queue.by_ref()).filter(waits));
                if !news(News::Connected(false)) {
                    return;
                }
                break;
            }
        }
    }
}

/// The real pipe (Windows).
#[cfg(windows)]
#[derive(Default)]
pub struct NamedPipe {
    stream: Option<std::fs::File>,
}

#[cfg(windows)]
impl NamedPipe {
    /// Not yet connected.
    pub fn new() -> Self {
        Self { stream: None }
    }
}

#[cfg(windows)]
impl Pipe for NamedPipe {
    fn connect(&mut self) -> std::io::Result<()> {
        let name = glint_service::win::pipe::name(None)?;
        let mut stream = glint_service::win::pipe::connect(&name, Duration::from_secs(1))?;
        // One handshake per connection; every request after it rides the session.
        glint_core::ipc::hello(&mut stream).map_err(std::io::Error::other)?;
        self.stream = Some(stream);
        Ok(())
    }

    fn call(&mut self, request: &Request) -> Result<Response, String> {
        let stream = self.stream.as_mut().ok_or("not connected")?;
        let result = glint_core::ipc::ask(stream, request).map_err(|e| e.to_string());
        if result.is_err() {
            self.stream = None;
        }
        result
    }

    fn start_service(&mut self) {
        let service = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("glint-service.exe")));
        if let Some(path) = service {
            match std::process::Command::new(&path).spawn() {
                Ok(_) => tracing::info!(path = %path.display(), "started the service"),
                Err(error) => tracing::warn!(%error, "could not start the service"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex};

    /// Not running at first; then up, answering everything with `Done`.
    struct Fake {
        attempts: u32,
        calls: Arc<Mutex<Vec<Request>>>,
        started: Arc<Mutex<u32>>,
    }

    impl Pipe for Fake {
        fn connect(&mut self) -> std::io::Result<()> {
            self.attempts += 1;
            if self.attempts == 1 {
                Err(std::io::ErrorKind::NotFound.into())
            } else {
                Ok(())
            }
        }

        fn call(&mut self, request: &Request) -> Result<Response, String> {
            self.calls.lock().expect("lock").push(request.clone());
            Ok(Response::Done)
        }

        fn start_service(&mut self) {
            *self.started.lock().expect("lock") += 1;
        }
    }

    #[test]
    fn it_starts_the_service_once_connects_and_carries_requests() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let started = Arc::new(Mutex::new(0));
        let pipe = Fake {
            attempts: 0,
            calls: Arc::clone(&calls),
            started: Arc::clone(&started),
        };
        let (tx, rx) = mpsc::channel();
        tx.send(Ask::Request(Request::Profiles)).expect("sent");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        let thread = std::thread::spawn(move || {
            run(pipe, &rx, &|news| {
                let mut log = log.lock().expect("lock");
                log.push(format!("{news:?}"));
                log.len() < 6
            });
        });
        thread.join().expect("joined");
        drop(tx);
        assert_eq!(*started.lock().expect("lock"), 1);
        let seen = seen.lock().expect("lock");
        assert!(seen[0].contains("Connected(false)"), "{seen:?}");
        assert!(seen[1].contains("Connected(true)"), "{seen:?}");
        let calls = calls.lock().expect("lock");
        assert!(calls.contains(&Request::Profiles));
        assert!(calls.contains(&Request::Status { sources: false }));
    }

    /// the overlay's preview asked while the service is away is of that
    /// moment: it is let go, never played once the service is back. An edit waits.
    #[test]
    fn a_preview_asked_while_the_service_is_away_is_let_go() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let pipe = Fake {
            attempts: 0,
            calls: Arc::clone(&calls),
            started: Arc::new(Mutex::new(0)),
        };
        let (tx, rx) = mpsc::channel();
        tx.send(Ask::Request(Request::PreviewOverlay))
            .expect("sent");
        tx.send(Ask::Request(Request::Profiles)).expect("sent");
        let told = Arc::new(Mutex::new(0));
        let count = Arc::clone(&told);
        run(pipe, &rx, &|_| {
            let mut told = count.lock().expect("lock");
            *told += 1;
            *told < 6
        });
        let calls = calls.lock().expect("lock");
        assert!(calls.contains(&Request::Profiles), "{calls:?}");
        assert!(!calls.contains(&Request::PreviewOverlay), "{calls:?}");
    }

    #[test]
    fn the_line_sleeps_until_the_status_is_due_unless_something_polls() {
        let status_in = Duration::from_millis(180);
        assert_eq!(wait(None, false, status_in), status_in);
        assert_eq!(wait(None, false, Duration::from_secs(9)), STATUS_EVERY);
        assert_eq!(wait(None, false, Duration::ZERO), Duration::ZERO);
        let plan = PreviewPlan {
            every: Duration::from_millis(100),
            size: (640, 360),
        };
        assert_eq!(wait(Some(&plan), false, status_in), POLL_WAIT);
        let fast = PreviewPlan {
            every: Duration::from_millis(16),
            ..plan
        };
        assert_eq!(
            wait(Some(&fast), false, status_in),
            Duration::from_millis(8)
        );
        assert_eq!(wait(None, true, status_in), POLL_WAIT);
    }

    #[test]
    fn previews_are_asked_for_at_the_plan_s_size_and_stop_when_unwanted() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let pipe = Fake {
            attempts: 1,
            calls: Arc::clone(&calls),
            started: Arc::new(Mutex::new(0)),
        };
        let (tx, rx) = mpsc::channel();
        let plan = PreviewPlan {
            every: Duration::from_millis(1),
            size: (3240, 1080),
        };
        tx.send(Ask::Previews(Some(plan))).expect("sent");
        let count = Arc::new(Mutex::new(0));
        let seen = Arc::clone(&count);
        let thread = std::thread::spawn(move || {
            run(pipe, &rx, &|_| {
                let mut n = seen.lock().expect("lock");
                *n += 1;
                *n < 12
            });
        });
        thread.join().expect("joined");
        drop(tx);
        let calls = calls.lock().expect("lock");
        let previews = calls
            .iter()
            .filter(|r| matches!(r, Request::Preview { .. }))
            .collect::<Vec<_>>();
        assert!(!previews.is_empty(), "{calls:?}");
        assert!(
            previews.iter().all(|r| **r
                == Request::Preview {
                    width: 3240,
                    height: 1080
                }),
            "{previews:?}"
        );
    }

    #[test]
    fn levels_are_asked_for_only_while_the_meters_show() {
        let asked = |on: bool| {
            let calls = Arc::new(Mutex::new(Vec::new()));
            let pipe = Fake {
                attempts: 1,
                calls: Arc::clone(&calls),
                started: Arc::new(Mutex::new(0)),
            };
            let (tx, rx) = mpsc::channel();
            // Previews keep the line busy, so the run is short either way.
            let plan = PreviewPlan {
                every: Duration::from_millis(1),
                size: (640, 360),
            };
            tx.send(Ask::Previews(Some(plan))).expect("sent");
            tx.send(Ask::Levels(on)).expect("sent");
            let count = Arc::new(Mutex::new(0));
            let seen = Arc::clone(&count);
            let thread = std::thread::spawn(move || {
                run(pipe, &rx, &|_| {
                    let mut n = seen.lock().expect("lock");
                    *n += 1;
                    *n < 40
                });
            });
            thread.join().expect("joined");
            drop(tx);
            let calls = calls.lock().expect("lock");
            calls.iter().filter(|r| **r == Request::Levels).count()
        };
        assert!(asked(true) > 0);
        assert_eq!(asked(false), 0);
    }

    /// Up at first; goes away twice (a call fails, then the pipe is not found).
    struct Flaky {
        connects: u32,
        calls: u32,
        started: Arc<Mutex<u32>>,
    }

    impl Pipe for Flaky {
        fn connect(&mut self) -> std::io::Result<()> {
            self.connects += 1;
            if matches!(self.connects, 2 | 4) {
                return Err(std::io::ErrorKind::NotFound.into());
            }
            self.calls = 0;
            Ok(())
        }

        fn call(&mut self, _: &Request) -> Result<Response, String> {
            self.calls += 1;
            if self.connects <= 3 && self.calls == 1 {
                return Err("gone".into());
            }
            Ok(Response::Done)
        }

        fn start_service(&mut self) {
            *self.started.lock().expect("lock") += 1;
        }
    }

    #[test]
    fn a_service_that_goes_away_is_started_again_but_not_twice_in_a_row() {
        let started = Arc::new(Mutex::new(0));
        let pipe = Flaky {
            connects: 0,
            calls: 0,
            started: Arc::clone(&started),
        };
        let (_tx, rx) = mpsc::channel();
        let ups = Arc::new(Mutex::new(0));
        let count = Arc::clone(&ups);
        run(pipe, &rx, &|news| {
            let mut ups = count.lock().expect("lock");
            if matches!(news, News::Connected(true)) {
                *ups += 1;
            }
            *ups < 3
        });
        assert_eq!(*ups.lock().expect("lock"), 3);
        // Once when it first went away; the second time was inside the gap.
        assert_eq!(*started.lock().expect("lock"), 1);
    }

    #[test]
    fn the_service_may_start_again_once_the_gap_has_passed() {
        let t = Instant::now();
        assert!(may_start(None, t));
        assert!(!may_start(Some(t), t + RESTART_GAP / 2));
        assert!(may_start(Some(t), t + RESTART_GAP));
    }
}
