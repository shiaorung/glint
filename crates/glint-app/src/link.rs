//! The app's line to the service (the app is a client over the pipe), on its
//! own thread so the window never waits. It keeps the status fresh, fetches preview
//! frames while Studio shows them, carries the app's requests, and reconnects when
//! the service comes back. Whenever the service is not running, the app starts it,
//! at most once every [`RESTART_GAP`]: a window without its service is broken (only
//! the tray's Quit ends the service on purpose, and that closes the app too).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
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

/// How many seconds without an answer make a service that is connected away: the
/// status is asked for four times in each.
const AWAY_AFTER: u32 = 4;
/// How many while one is asked for that waits for a disk ([`is_slow`]): the service
/// answers each within [`glint_service::ipc_server::ANSWER_TIMEOUT`], be it that it
/// could not.
const SLOW_AFTER: u32 = 34;

/// Whether the service still answers. One that hangs keeps its end of the line, which
/// then waits for it without a word: the window counts the seconds itself.
#[derive(Clone, Copy, Debug, Default)]
pub struct Answering {
    quiet: u32,
    /// What was asked last waits for a disk.
    slow: bool,
}

impl Answering {
    /// An answer came.
    pub fn heard(&mut self) {
        *self = Self::default();
    }

    /// What is asked now waits for a disk: one that has spun down takes its seconds,
    /// and the service is well meanwhile.
    pub fn slow(&mut self) {
        *self = Self {
            quiet: 0,
            slow: true,
        };
    }

    /// A second of the window's own went by: the PC's sleep, or a dialog that held
    /// the window, is one at most. True when it is one too many without an answer.
    pub fn second(&mut self) -> bool {
        self.quiet = self.quiet.saturating_add(1);
        self.quiet == if self.slow { SLOW_AFTER } else { AWAY_AFTER }
    }
}

/// Whether the service answers `request` only once a file is written.
fn is_slow(request: &Request) -> bool {
    matches!(
        request,
        Request::Save { .. } | Request::EditClip { .. } | Request::SaveEdits { .. }
    )
}

/// Whether `answer` is the service's own word, so it is there. One that failed may be
/// the pipe's, for a service that hangs: a service that is well says something else
/// within the second.
pub fn from_the_service(answer: &Response) -> bool {
    !matches!(answer, Response::Failed(_))
}

/// Whether `request`, made while the service is away, waits for it: the app's own
/// edits do, so none is lost; polls are asked again, and the overlay's preview and
/// a save are of the moment they were pressed, so they are let go rather than done
/// late.
fn waits(request: &Request) -> bool {
    !matches!(
        request,
        Request::Status { .. }
            | Request::Preview { .. }
            | Request::Levels
            | Request::PreviewOverlay
            | Request::LendKeys
            | Request::Save { .. }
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

/// The longest a window that closes waits for what it asked to go to the service.
const FINISH_WAIT: Duration = Duration::from_secs(3);

/// The window closes, and its process with it: waits until all asked on `asks` so
/// far has gone to the service, for as long as [`FINISH_WAIT`] at most. Nothing is
/// waited for while the service is gone.
pub fn finish(asks: &Sender<Ask>) {
    let (held, gone) = mpsc::channel();
    if asks.send(Ask::Finish(held)).is_ok() {
        // Nothing is ever sent: it ends as the line lets go of its end.
        let _ = gone.recv_timeout(FINISH_WAIT);
    }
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
    /// The window was closed, its process staying for what it asked, or it is back. A
    /// service that goes from then on is not started again: the user may have quit it,
    /// which closes the window too. One that was away already still is.
    Closed(bool),
    /// Dropped once all asked before it has gone, or cannot go ([`finish`]).
    Finish(Sender<()>),
}

/// What the line tells the window.
#[derive(Debug)]
pub enum News {
    /// Connected, or not.
    Connected(bool),
    /// What is asked next waits for a disk: its answer may take a while.
    Slow,
    /// An answer, with the request it answers.
    Answer(Request, Response, Untaken),
}

/// Comes with a poll's answer: while it is there, the window has not taken the
/// answer, and no other is asked for. The window may take none for minutes (a file
/// dialog holds its thread), and a picture each few milliseconds would fill the
/// memory meanwhile.
#[derive(Debug, Default)]
pub struct Untaken(Option<Arc<AtomicBool>>);

impl Drop for Untaken {
    fn drop(&mut self) {
        if let Some(untaken) = &self.0 {
            untaken.store(false, Ordering::Release);
        }
    }
}

/// Something asked for again and again: when it was last, and whether the window
/// has yet to take that answer.
#[derive(Default)]
struct Poll {
    last: Option<Instant>,
    untaken: Arc<AtomicBool>,
}

impl Poll {
    /// How long until it is asked for again, `every` after the last at the soonest.
    fn due_in(&self, every: Duration) -> Duration {
        if self.untaken.load(Ordering::Acquire) {
            return every;
        }
        self.last
            .map_or(Duration::ZERO, |t| every.saturating_sub(t.elapsed()))
    }

    /// Whether it is due; if so, asked for now.
    fn ask(&mut self, every: Duration) -> bool {
        let due = self.due_in(every).is_zero();
        if due {
            self.last = Some(Instant::now());
        }
        due
    }

    /// Goes with its answer to the window.
    fn sent(&self) -> Untaken {
        self.untaken.store(true, Ordering::Release);
        Untaken(Some(Arc::clone(&self.untaken)))
    }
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
    let mut level_poll = Poll::default();
    let mut status_poll = Poll::default();
    let mut preview_poll = Poll::default();
    // Requests made while the service was away: they go once it is back, so an
    // edit made meanwhile is not lost.
    let mut pending: Vec<Request> = Vec::new();
    // The window was closed with the service there.
    let mut closed = false;
    // Why there is no line, as last logged: it is tried each second.
    let mut refused: Option<String> = None;
    loop {
        if !connected {
            match pipe.connect() {
                Ok(()) => {
                    connected = true;
                    refused = None;
                    if !news(News::Connected(true)) {
                        return;
                    }
                }
                Err(error) => {
                    let now = Instant::now();
                    let why = error.to_string();
                    if refused.as_ref() != Some(&why) {
                        tracing::warn!(error = %why, "no line to the service");
                        refused = Some(why);
                    }
                    if error.kind() == std::io::ErrorKind::NotFound
                        && !closed
                        && may_start(started, now)
                    {
                        started = Some(now);
                        pipe.start_service();
                    }
                    if !news(News::Connected(false)) {
                        return;
                    }
                    let asked = match asks.recv_timeout(RETRY) {
                        Ok(ask) => Some(ask),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => return,
                    };
                    // All asked while away: none waits on for the service's return
                    // that should not.
                    for ask in asked.into_iter().chain(asks.try_iter()) {
                        match ask {
                            Ask::Previews(plan) => previews = plan,
                            Ask::Levels(on) => levels = on,
                            Ask::Sources(on) => sources = on,
                            Ask::Closed(on) => closed &= on,
                            Ask::Request(request) if waits(&request) => pending.push(request),
                            Ask::Request(_) | Ask::Finish(_) => {}
                        }
                    }
                    continue;
                }
            }
        }
        let mut wanted: Vec<Request> = std::mem::take(&mut pending);
        // Dropped with this round, when what was asked before has gone.
        let mut finishing = Vec::new();
        let status_in = status_poll.due_in(STATUS_EVERY);
        match asks.recv_timeout(wait(previews.as_ref(), levels, status_in)) {
            Ok(Ask::Request(request)) => wanted.push(request),
            Ok(Ask::Previews(plan)) => previews = plan,
            Ok(Ask::Levels(on)) => levels = on,
            Ok(Ask::Sources(on)) => sources = on,
            Ok(Ask::Closed(on)) => closed = on,
            Ok(Ask::Finish(held)) => finishing.push(held),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        while let Ok(ask) = asks.try_recv() {
            match ask {
                Ask::Request(request) => wanted.push(request),
                Ask::Previews(plan) => previews = plan,
                Ask::Levels(on) => levels = on,
                Ask::Sources(on) => sources = on,
                Ask::Closed(on) => closed = on,
                Ask::Finish(held) => finishing.push(held),
            }
        }
        if status_poll.ask(STATUS_EVERY) {
            wanted.push(Request::Status { sources });
        }
        if let Some(plan) = previews
            && preview_poll.ask(plan.every)
        {
            wanted.push(Request::Preview {
                width: plan.size.0,
                height: plan.size.1,
            });
        }
        if levels && level_poll.ask(LEVELS_EVERY) {
            wanted.push(Request::Levels);
        }
        let mut queue = wanted.into_iter();
        while let Some(request) = queue.next() {
            if is_slow(&request) && !news(News::Slow) {
                return;
            }
            if let Ok(response) = pipe.call(&request) {
                let set = matches!(
                    request,
                    Request::SetProfile(_)
                        | Request::CaptureByDisplay { .. }
                        | Request::ForgetGame(_)
                );
                let untaken = match request {
                    Request::Status { .. } => status_poll.sent(),
                    Request::Preview { .. } => preview_poll.sent(),
                    Request::Levels => level_poll.sent(),
                    _ => Untaken::default(),
                };
                if !news(News::Answer(request, response, untaken)) {
                    return;
                }
                if set
                    && let Ok(profiles) = pipe.call(&Request::Profiles)
                    && !news(News::Answer(
                        Request::Profiles,
                        profiles,
                        Untaken::default(),
                    ))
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

    /// A service that hangs says nothing: it is away after a few seconds, once, and
    /// back with its next answer.
    #[test]
    fn a_service_that_stops_answering_is_away() {
        let mut answering = Answering::default();
        for _ in 0..60 {
            assert!(!answering.second());
            answering.heard();
        }
        let away: Vec<u32> = (1..=20).filter(|_| answering.second()).collect();
        assert_eq!(away, [4], "said once");
        answering.heard();
        assert!(!answering.second());
    }

    /// A star goes into a file, and a disk that has spun down takes its seconds to
    /// answer: the service is well meanwhile. It answers each within half a minute, so
    /// one silent for longer is away all the same.
    #[test]
    fn a_service_that_waits_for_a_disk_is_there() {
        let mut answering = Answering::default();
        answering.slow();
        let limit = glint_service::ipc_server::ANSWER_TIMEOUT.as_secs();
        for _ in 0..=limit {
            assert!(!answering.second());
        }
        assert!((0..AWAY_AFTER).any(|_| answering.second()));
        // Answered: what comes next is answered at once, or it hangs.
        answering.heard();
        let away: Vec<u32> = (1..=20).filter(|_| answering.second()).collect();
        assert_eq!(away, [4]);
    }

    /// An edit made just before the window closes goes to the service first, though it
    /// waits behind others: the process ends with the window.
    #[test]
    fn what_was_asked_before_the_window_closes_goes_first() {
        struct Slow(Arc<Mutex<Vec<Request>>>);
        impl Pipe for Slow {
            fn connect(&mut self) -> std::io::Result<()> {
                Ok(())
            }
            fn call(&mut self, request: &Request) -> Result<Response, String> {
                std::thread::sleep(Duration::from_millis(40));
                self.0.lock().expect("lock").push(request.clone());
                Ok(Response::Done)
            }
            fn start_service(&mut self) {}
        }
        let calls = Arc::new(Mutex::new(Vec::new()));
        let pipe = Slow(Arc::clone(&calls));
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || run(pipe, &rx, &|_| true));
        let edit = |title: &str| Request::EditClip {
            id: "a.mp4".into(),
            edit: glint_core::library::ClipEdit::Title(title.into()),
        };
        for title in ["one", "two", "three"] {
            tx.send(Ask::Request(edit(title))).expect("sent");
        }
        finish(&tx);
        let calls = std::mem::take(&mut *calls.lock().expect("lock"));
        assert!(calls.contains(&edit("three")), "{calls:?}");
        drop(tx);
        thread.join().expect("joined");
    }

    /// With the service gone nothing can go: the window does not wait for it.
    #[test]
    fn a_window_does_not_wait_to_close_for_a_service_that_is_gone() {
        struct Gone;
        impl Pipe for Gone {
            fn connect(&mut self) -> std::io::Result<()> {
                Err(std::io::ErrorKind::NotFound.into())
            }
            fn call(&mut self, _: &Request) -> Result<Response, String> {
                Err("gone".into())
            }
            fn start_service(&mut self) {}
        }
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || run(Gone, &rx, &|_| true));
        tx.send(Ask::Request(Request::Profiles)).expect("sent");
        let began = Instant::now();
        finish(&tx);
        assert!(began.elapsed() < FINISH_WAIT / 2, "{:?}", began.elapsed());
        drop(tx);
        thread.join().expect("joined");
    }

    /// A closed window's process may stay for edits the service has not written. Quit
    /// from the tray closes the window and ends the service: the line does not bring it
    /// back. A service that was away as the window closed is still started, for them.
    #[test]
    fn a_service_quit_with_the_window_is_not_started_again() {
        struct Goes {
            there: bool,
            started: Arc<Mutex<u32>>,
        }
        impl Pipe for Goes {
            fn connect(&mut self) -> std::io::Result<()> {
                if self.there {
                    return Ok(());
                }
                Err(std::io::ErrorKind::NotFound.into())
            }
            fn call(&mut self, request: &Request) -> Result<Response, String> {
                // It goes as the edit comes.
                self.there = !matches!(request, Request::EditClip { .. });
                self.there.then_some(Response::Done).ok_or("gone".into())
            }
            fn start_service(&mut self) {
                *self.started.lock().expect("lock") += 1;
            }
        }
        for (there, shown_again, starts) in [(true, false, 0), (true, true, 1), (false, false, 1)] {
            let started = Arc::new(Mutex::new(0));
            let pipe = Goes {
                there,
                started: Arc::clone(&started),
            };
            let (tx, rx) = mpsc::channel();
            tx.send(Ask::Closed(true)).expect("sent");
            if shown_again {
                tx.send(Ask::Closed(false)).expect("sent");
            }
            tx.send(Ask::Request(Request::EditClip {
                id: "a.mp4".into(),
                edit: glint_core::library::ClipEdit::Favorite(true),
            }))
            .expect("sent");
            // Until the second word that it is away.
            let away = Mutex::new(0);
            run(pipe, &rx, &|news| {
                let mut away = away.lock().expect("lock");
                *away += u32::from(matches!(news, News::Connected(false)));
                *away < 2
            });
            assert_eq!(
                *started.lock().expect("lock"),
                starts,
                "{there} {shown_again}"
            );
        }
    }

    /// The window hears which requests wait for a disk, before each is asked.
    #[test]
    fn the_window_hears_that_a_request_waits_for_a_disk() {
        let pipe = Fake {
            attempts: 1,
            calls: Arc::default(),
            started: Arc::default(),
        };
        let (tx, rx) = mpsc::channel();
        let edit = Request::EditClip {
            id: "a.mp4".into(),
            edit: glint_core::library::ClipEdit::Favorite(true),
        };
        for request in [Request::Profiles, edit] {
            tx.send(Ask::Request(request)).expect("sent");
        }
        let seen = Mutex::new(Vec::new());
        run(pipe, &rx, &|news| {
            let mut seen = seen.lock().expect("lock");
            seen.push(match news {
                News::Connected(up) => format!("connected {up}"),
                News::Slow => "slow".to_owned(),
                News::Answer(request, ..) => match request {
                    Request::EditClip { .. } => "edited".to_owned(),
                    Request::Profiles => "profiles".to_owned(),
                    other => format!("{other:?}"),
                },
            });
            seen.len() < 4
        });
        let seen = seen.into_inner().expect("lock");
        assert_eq!(seen, ["connected true", "profiles", "slow", "edited"]);
    }

    /// A service that dies while a disk is waited for is gone at once: its pipe breaks,
    /// and the window is told without counting any seconds.
    #[test]
    fn a_service_that_dies_over_a_slow_request_is_gone_at_once() {
        struct Dying(u32);
        impl Pipe for Dying {
            fn connect(&mut self) -> std::io::Result<()> {
                self.0 += 1;
                if self.0 == 1 {
                    Ok(())
                } else {
                    Err(std::io::ErrorKind::NotFound.into())
                }
            }
            fn call(&mut self, request: &Request) -> Result<Response, String> {
                if is_slow(request) {
                    return Err("the pipe has been ended".into());
                }
                Ok(Response::Done)
            }
            fn start_service(&mut self) {}
        }
        let (tx, rx) = mpsc::channel();
        let edit = Request::EditClip {
            id: "a.mp4".into(),
            edit: glint_core::library::ClipEdit::Favorite(true),
        };
        tx.send(Ask::Request(edit)).expect("sent");
        let seen = Mutex::new(Vec::new());
        run(Dying(0), &rx, &|news| {
            let mut seen = seen.lock().expect("lock");
            seen.push(match news {
                News::Connected(up) => format!("connected {up}"),
                News::Slow => "slow".to_owned(),
                News::Answer(..) => "answer".to_owned(),
            });
            seen.len() < 3
        });
        let seen = seen.into_inner().expect("lock");
        assert_eq!(seen, ["connected true", "slow", "connected false"]);
    }

    /// The pipe's own thread answers for a service that hangs, after half a minute,
    /// that no answer came: that does not bring the service back.
    #[test]
    fn an_answer_that_none_came_is_not_the_service_s() {
        use glint_core::ipc::{Failure, Status};
        let none = Response::Failed(Failure::Io("no answer in time".into()));
        assert!(!from_the_service(&none));
        assert!(from_the_service(&Response::Done));
        assert!(from_the_service(
            &Response::Status(Box::<Status>::default())
        ));
    }

    /// the overlay's preview and a save asked while the service is away are of that
    /// moment: they are let go, never done once the service is back, from a buffer
    /// that began after. An edit waits.
    #[test]
    fn what_is_of_the_moment_is_let_go_while_the_service_is_away() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let pipe = Fake {
            attempts: 0,
            calls: Arc::clone(&calls),
            started: Arc::new(Mutex::new(0)),
        };
        let (tx, rx) = mpsc::channel();
        for request in [Request::PreviewOverlay, Request::Save { seconds: 0 }] {
            tx.send(Ask::Request(request)).expect("sent");
        }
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
        assert!(!calls.contains(&Request::Save { seconds: 0 }), "{calls:?}");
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

    /// A file dialog holds the window's thread for as long as it is open, and what
    /// the line sends meanwhile waits in memory: at most one of each poll.
    #[test]
    fn a_window_that_takes_nothing_is_sent_one_of_each_poll() {
        let pipe = Fake {
            attempts: 1,
            calls: Arc::default(),
            started: Arc::default(),
        };
        let calls = Arc::clone(&pipe.calls);
        let (tx, rx) = mpsc::channel();
        let plan = PreviewPlan {
            every: Duration::from_millis(1),
            size: (640, 360),
        };
        tx.send(Ask::Previews(Some(plan))).expect("sent");
        tx.send(Ask::Levels(true)).expect("sent");
        // The window's queue: what is in it is not taken.
        let (queue, window) = mpsc::channel();
        let thread = std::thread::spawn(move || run(pipe, &rx, &|news| queue.send(news).is_ok()));
        let asked = || {
            let calls = calls.lock().expect("lock");
            let of = |wanted: fn(&Request) -> bool| calls.iter().filter(|r| wanted(r)).count();
            [
                of(|r| matches!(r, Request::Preview { .. })),
                of(|r| matches!(r, Request::Levels)),
                of(|r| matches!(r, Request::Status { .. })),
            ]
        };
        std::thread::sleep(Duration::from_millis(700));
        assert_eq!(asked(), [1, 1, 1]);
        // What the user does goes all the same.
        tx.send(Ask::Request(Request::Library)).expect("sent");
        // The dialog closed: each is taken, and asked for again.
        std::thread::sleep(Duration::from_millis(100));
        assert!(calls.lock().expect("lock").contains(&Request::Library));
        while window.try_recv().is_ok() {}
        std::thread::sleep(Duration::from_millis(700));
        assert_eq!(asked(), [2, 2, 2]);
        drop(tx);
        thread.join().expect("joined");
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
