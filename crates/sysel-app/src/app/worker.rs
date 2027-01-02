//! The thread that waits for the next backup and runs it.
//!
//! It is the only place where backups start and where they go to Google Drive, so
//! only one thing happens at a time. The tray and the window only leave requests for it.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};
use std::{fs, io};

use jiff::Timestamp;
use jiff::tz::TimeZone;
use sysel_core::config::{Id, Job};
use sysel_core::history::{History, Record, RunResult};
use sysel_core::source::default_ssh;
use sysel_core::{CancelToken, Config, Error, Outcome, Progress, Report, Result, Run};

use super::google::{self, Sent};
use super::plan::{Ending, Memory, Plan, TransferEnd};
use super::status::{Status, Step, TransferState, Working, kept_here, last_good, sentence};

/// How often to look at the clock. Waiting for the exact time would not work, as
/// the computer may sleep, and its clock or the settings may change.
const TICK: Duration = Duration::from_secs(30);

/// Time after the start for the network to come up and the computer to settle.
const SETTLE: Duration = Duration::from_secs(60);

/// The world outside the worker.
pub trait Desktop: Send + Sync + 'static {
    /// Whether a program that should not be disturbed fills the screen.
    fn is_full_screen(&self) -> bool;
    /// Shows the new state.
    fn show(&self, status: &Status);
    /// Tells the user how a backup ended.
    fn notify(&self, notice: &Notice);
    /// Brings a backup up to date on Google Drive.
    fn send(
        &self,
        config: &Config,
        job: &Job,
        cancel: &CancelToken,
        progress: &mut dyn FnMut(Step),
    ) -> std::result::Result<Sent, google::Error>;
}

/// A message about a finished backup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub job: Id,
    pub title: String,
    pub text: String,
    pub failed: bool,
}

/// Settings and data of the app: `config.toml`, `history.jsonl` and `state.json`.
#[derive(Clone, Debug)]
pub struct Files {
    folder: PathBuf,
    /// Where backups wait that are kept only on Google Drive.
    pub waiting: PathBuf,
}

impl Files {
    pub fn in_folder(folder: PathBuf) -> Self {
        Self {
            waiting: folder.join("waiting"),
            folder,
        }
    }

    pub fn config(&self) -> PathBuf {
        self.folder.join("config.toml")
    }

    pub fn history(&self) -> PathBuf {
        self.folder.join("history.jsonl")
    }

    /// The SSH key that Sysel can make for itself.
    pub fn ssh_key(&self) -> PathBuf {
        self.folder.join("ssh_key")
    }

    /// Remembers an upload to Google Drive that was interrupted.
    pub fn upload(&self) -> PathBuf {
        self.folder.join("upload.json")
    }

    fn memory(&self) -> PathBuf {
        self.folder.join("state.json")
    }

    /// Reads the settings. There are none before the first start.
    pub fn load_config(&self) -> Result<Config> {
        if self.config().try_exists().unwrap_or(true) {
            Config::load(&self.config())
        } else {
            Ok(Config::default())
        }
    }
}

/// A handle to the thread. Clones refer to the same one.
#[derive(Clone)]
pub struct Worker(Arc<Shared>);

struct Shared {
    files: Files,
    desktop: Box<dyn Desktop>,
    state: Mutex<State>,
    changed: Condvar,
}

struct State {
    memory: Memory,
    /// Backups that the user has started by hand.
    requests: Vec<Id>,
    /// Backups to upload at once, because the user has started them or their upload.
    hurry: Vec<Id>,
    working: Option<(Working, CancelToken)>,
    /// A backup was chosen, but is not `working` yet.
    starting: bool,
    /// Nothing may start, because the app is about to be replaced.
    held: bool,
    /// How many [`Task`]s there are.
    tasks: usize,
    status: Status,
    /// Set together with `changed`, so that no request is missed.
    wake: bool,
    quit: bool,
}

/// What to do next.
enum Work {
    BackUp(Job),
    /// Bring the newest backup to Google Drive. That is the archive, as the history
    /// calls it.
    Send(Job, PathBuf),
}

/// What is on disk, read again only after a change.
#[derive(Default)]
struct Data {
    config: Config,
    records: Vec<Record>,
    versions: Option<[Version; 2]>,
}

/// Changes whenever a file does.
type Version = Option<(SystemTime, u64)>;

impl Worker {
    /// Prepares the worker. Nothing happens before [`start`](Self::start).
    pub fn new(files: Files, desktop: impl Desktop) -> Self {
        let memory = Memory::load(&files.memory());
        Self(Arc::new(Shared {
            files,
            desktop: Box::new(desktop),
            state: Mutex::new(State {
                memory,
                requests: Vec::new(),
                hurry: Vec::new(),
                working: None,
                starting: false,
                held: false,
                tasks: 0,
                status: Status::default(),
                wake: false,
                quit: false,
            }),
            changed: Condvar::new(),
        }))
    }

    /// Starts the thread. It ends after [`quit`](Self::quit).
    pub fn start(&self) -> io::Result<JoinHandle<()>> {
        self.start_after(SETTLE)
    }

    fn start_after(&self, settle: Duration) -> io::Result<JoinHandle<()>> {
        let worker = self.clone();
        thread::Builder::new()
            .name("worker".into())
            .spawn(move || worker.work(settle))
    }

    /// The state that was shown last.
    pub fn status(&self) -> Status {
        self.lock().status.clone()
    }

    /// Starts these backups as soon as possible, one after another.
    pub fn run_now(&self, jobs: impl IntoIterator<Item = Id>) {
        self.request(|state| {
            for job in jobs {
                if !state.requests.contains(&job) {
                    state.requests.push(job);
                }
            }
        });
    }

    /// Does again what went wrong last: the upload, or else the backup.
    pub fn try_again(&self, job: Id) {
        let status = self.status();
        let mut transfers = status.transfers.iter();
        if transfers.any(|transfer| transfer.job == job && transfer.state == TransferState::Failed)
        {
            self.send_now(job);
        } else {
            self.run_now([job]);
        }
    }

    /// Uploads the newest backup of `job` as soon as possible, unless it is there.
    pub fn send_now(&self, job: Id) {
        self.request(|state| {
            state.memory.transfer_again(Some(&job));
            if !state.hurry.contains(&job) {
                state.hurry.push(job);
            }
        });
        self.save_memory();
    }

    /// Tries again at once what did not work without Google's permission.
    pub fn signed_in(&self) {
        self.request(|state| {
            let again = state.memory.transfer_again(None);
            state.hurry.extend(again);
        });
        self.save_memory();
    }

    /// Starts all backups.
    pub fn run_all(&self) -> Result<()> {
        let config = self.0.files.load_config()?;
        self.run_now(config.jobs.into_iter().map(|job| job.id));
        Ok(())
    }

    /// Stops the running backup and forgets the ones that the user had started.
    pub fn stop(&self) {
        self.request(|state| {
            state.requests.clear();
            state.hurry.clear();
            if let Some((_, cancel)) = &state.working {
                cancel.cancel();
            }
        });
    }

    /// Stops or continues the schedule. A running backup goes on.
    pub fn pause(&self, paused: bool) {
        self.request(|state| state.memory.paused = paused);
        self.save_memory();
    }

    /// Leaves out what would still run today, or takes that back.
    pub fn skip_today(&self, skip: bool) -> Result<()> {
        let mut data = Data::default();
        data.refresh(&self.0.files)?;
        let (now, zone) = (Timestamp::now(), TimeZone::system());
        self.request(|state| {
            if skip {
                state.memory.skip_today(&data.plan(now, &zone));
            } else {
                state.memory.unskip(now);
            }
        });
        self.save_memory();
        Ok(())
    }

    /// Looks at the settings and the time again now.
    pub fn refresh(&self) {
        self.request(|_| {});
    }

    /// Whether something is going on that must not be interrupted.
    pub fn is_busy(&self) -> bool {
        self.lock().is_busy()
    }

    /// Keeps backups from starting. Returns `None` if something is going on.
    pub fn hold(&self) -> Option<Hold> {
        let mut state = self.lock();
        if state.is_busy() {
            return None;
        }
        state.held = true;
        Some(Hold(self.clone()))
    }

    /// Notes that the window does something that must not be interrupted.
    pub fn begin_task(&self) -> Task {
        self.lock().tasks += 1;
        Task(self.clone())
    }

    /// Whether the user has not been told about this version yet. From then on,
    /// they have.
    pub fn is_news(&self, version: &str) -> bool {
        {
            let mut state = self.lock();
            if state.memory.announced == version {
                return false;
            }
            version.clone_into(&mut state.memory.announced);
        }
        self.save_memory();
        true
    }

    /// Ends the thread. A backup that is running is stopped and will be due again
    /// after the next start.
    pub fn quit(&self) {
        self.request(|state| {
            state.quit = true;
            if let Some((_, cancel)) = &state.working {
                cancel.cancel();
            }
        });
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn request(&self, change: impl FnOnce(&mut State)) {
        let mut state = self.lock();
        change(&mut state);
        state.wake = true;
        self.0.changed.notify_all();
    }

    fn save_memory(&self) {
        let memory = self.lock().memory.clone();
        if let Err(error) = memory.save(&self.0.files.memory()) {
            eprintln!("Warning: {error}");
        }
    }

    fn work(&self, settle: Duration) {
        let started = Instant::now();
        let mut data = Data::default();
        loop {
            // Requests that arrive from here on lead to another round.
            self.lock().wake = false;
            let settled = started.elapsed() >= settle;
            match data.refresh(&self.0.files) {
                Ok(()) => {
                    if let Some(work) = self.choose(&data, settled) {
                        match work {
                            Work::BackUp(job) => self.run(&data, &job),
                            Work::Send(job, archive) => self.send(&data, &job, &archive),
                        }
                        continue;
                    }
                }
                Err(error) => self.show(Status::broken(&error)),
            }
            let wait = match settle.saturating_sub(started.elapsed()) {
                Duration::ZERO => TICK,
                rest => rest.min(TICK),
            };
            let mut state = self.lock();
            while !state.wake && !state.quit {
                let (next, waited) = self
                    .0
                    .changed
                    .wait_timeout(state, wait)
                    .unwrap_or_else(PoisonError::into_inner);
                state = next;
                if waited.timed_out() {
                    break;
                }
            }
            if state.quit {
                return;
            }
        }
    }

    /// Picks what to do now, and shows the state if there is nothing.
    fn choose(&self, data: &Data, settled: bool) -> Option<Work> {
        let (now, zone) = (Timestamp::now(), TimeZone::system());
        let plan = data.plan(now, &zone);
        let mut state = self.lock();
        let before = state.memory.clone();
        state.memory.follow(&data.config.jobs, now);
        let is_new = state.memory != before;

        let mut chosen = None;
        let stopped = state.quit || state.held;
        while chosen.is_none() && !stopped && !state.requests.is_empty() {
            let id = state.requests.remove(0);
            chosen = data.config.jobs.iter().find(|job| job.id == id).cloned();
            if chosen.is_some() && !state.hurry.contains(&id) {
                state.hurry.push(id);
            }
        }
        let mut chosen = chosen.map(Work::BackUp);
        let mut waiting = None;
        let may_start = settled && !state.memory.paused && !stopped;
        let is_disturbing =
            may_start && data.config.app.wait_for_full_screen && self.0.desktop.is_full_screen();
        if chosen.is_none() && may_start {
            let due = state.memory.due(&plan).cloned();
            if is_disturbing {
                waiting = due;
            } else {
                chosen = due.map(Work::BackUp);
            }
        }
        if chosen.is_none() && !stopped {
            chosen = state.next_transfer(&plan, may_start && !is_disturbing);
        }
        state.starting = chosen.is_some();
        let status = Status::new(&plan, &state.memory, None, waiting.as_ref());
        drop(state);
        if is_new {
            self.save_memory();
        }
        if chosen.is_none() {
            self.show(status);
        }
        chosen
    }

    fn run(&self, data: &Data, job: &Job) {
        let started = Timestamp::now();
        let cancel = CancelToken::new();
        {
            let mut state = self.lock();
            state.starting = false;
            // `quit` finds a running backup only from here on.
            if state.quit {
                return;
            }
            state.begin(job, false, &cancel);
        }
        self.show_progress(data);

        let mut read_bytes = 0;
        let mut report = Step::sender(|step| self.show_step(data, step));
        let ssh = default_ssh();
        let run = Run {
            config: &data.config,
            job,
            ssh: &ssh,
            cancel: &cancel,
        };
        let result = catch_unwind(AssertUnwindSafe(|| {
            run.backup(started, &mut |progress| {
                if let Progress::Copying { bytes, .. } = progress {
                    read_bytes = bytes;
                }
                report(progress);
            })
        }))
        // A fault in one backup must not end the schedule of all of them.
        .unwrap_or_else(|_| Err(Error::Source("Sysel made an internal mistake".into())));

        let mut state = self.lock();
        state.working = None;
        if state.quit && matches!(result, Err(Error::Cancelled)) {
            return;
        }
        drop(state);
        self.finish(data, job, started, &result, read_bytes);
    }

    /// Writes down how a backup ended and tells the user.
    fn finish(
        &self,
        data: &Data,
        job: &Job,
        started: Timestamp,
        result: &Result<Outcome>,
        read_bytes: u64,
    ) {
        let now = Timestamp::now();
        let ending = match result {
            Ok(_) => Ending::Done { read_bytes },
            Err(error) if error.is_temporary() => Ending::TryAgain,
            Err(_) => Ending::GiveUp,
        };
        let logged = History::at(&self.0.files.history()).add(&Record {
            job: job.id.clone(),
            started,
            finished: now,
            result: RunResult::from(result),
        });
        if let Err(error) = logged {
            eprintln!("Warning: {error}");
        }
        let again = self.lock().memory.finished(&job.id, started, now, ending);
        self.save_memory();

        let app = &data.config.app;
        let notice = match result {
            Ok(outcome) if app.notify_success => Notice {
                job: job.id.clone(),
                title: format!("{} is backed up", job.name),
                text: success_text(&outcome.report, job),
                failed: false,
            },
            Err(error) if app.notify_failure && !again && !matches!(error, Error::Cancelled) => {
                let zone = TimeZone::system();
                Notice {
                    job: job.id.clone(),
                    title: format!("{} was not backed up", job.name),
                    text: format!(
                        "{} {}",
                        sentence(&error.to_string()),
                        last_good(&data.plan(now, &zone), Some(&job.id))
                    ),
                    failed: true,
                }
            }
            _ => return,
        };
        self.0.desktop.notify(&notice);
    }

    /// Uploads the newest backup of `job`, which the history calls `archive`.
    fn send(&self, data: &Data, job: &Job, archive: &Path) {
        let cancel = CancelToken::new();
        {
            let mut state = self.lock();
            state.starting = false;
            if state.quit {
                return;
            }
            state.begin(job, true, &cancel);
        }
        self.show_progress(data);
        let result = catch_unwind(AssertUnwindSafe(|| {
            let mut report = |step| self.show_step(data, step);
            self.0.desktop.send(&data.config, job, &cancel, &mut report)
        }))
        .unwrap_or_else(|_| {
            let mistake = "Sysel made an internal mistake";
            Err(Error::Source(mistake.into()).into())
        });

        let mut state = self.lock();
        state.working = None;
        let end = match &result {
            Ok(sent) => TransferEnd::Done {
                cleanup_error: sent.cleanup_error.as_ref().map(ToString::to_string),
            },
            // It goes on after the next start.
            Err(error) if error.is_stop() && state.quit => return,
            Err(error) if error.is_stop() => TransferEnd::Stopped,
            Err(error) => TransferEnd::Failed {
                reason: error.to_string(),
                at: error.is_temporary().then(Timestamp::now),
            },
        };
        let is_news = state.memory.transferred(&job.id, archive, end);
        drop(state);
        self.save_memory();
        if let Err(error) = result
            && is_news
            && data.config.app.notify_failure
        {
            self.0.desktop.notify(&Notice {
                job: job.id.clone(),
                title: format!("{} is not on Google Drive", job.name),
                text: format!("{} {}", sentence(&error.to_string()), kept_here(job)),
                failed: true,
            });
        }
    }

    fn show_step(&self, data: &Data, step: Step) {
        if let Some((working, _)) = &mut self.lock().working {
            working.step = step;
        }
        self.show_progress(data);
    }

    fn show_progress(&self, data: &Data) {
        let (now, zone) = (Timestamp::now(), TimeZone::system());
        let state = self.lock();
        let working = state.working.as_ref().map(|(working, _)| working);
        let status = Status::new(&data.plan(now, &zone), &state.memory, working, None);
        drop(state);
        self.show(status);
    }

    fn show(&self, status: Status) {
        {
            let mut state = self.lock();
            if state.status == status {
                return;
            }
            state.status = status.clone();
        }
        self.0.desktop.show(&status);
    }
}

impl State {
    fn begin(&mut self, job: &Job, sending: bool, cancel: &CancelToken) {
        let working = Working {
            job: job.id.clone(),
            name: job.name.clone(),
            sending,
            step: Step::default(),
        };
        self.working = Some((working, cancel.clone()));
    }

    /// The next upload. Without `all`, only one that the user has asked for.
    fn next_transfer(&mut self, plan: &Plan<'_>, all: bool) -> Option<Work> {
        let hurry = std::mem::take(&mut self.hurry);
        let memory = &self.memory;
        let mut due = plan.config.jobs.iter().filter(|job| {
            let next = memory.next_transfer(plan, job);
            (all || hurry.contains(&job.id)) && next.is_some_and(|next| next <= plan.now)
        });
        let job = due.next()?;
        // The others that are in a hurry are still due after this one.
        self.hurry = due.map(|job| job.id.clone()).collect();
        self.hurry.retain(|id| hurry.contains(id));
        let (archive, _) = memory.transfer(plan, job)?;
        Some(Work::Send(job.clone(), archive.to_owned()))
    }

    fn is_busy(&self) -> bool {
        self.working.is_some()
            || self.starting
            || self.held
            || self.tasks > 0
            || !self.requests.is_empty()
            || !self.hurry.is_empty()
    }
}

/// What a message about a good backup says, including what is missing from it.
fn success_text(report: &Report, job: &Job) -> String {
    let saved = format!("{} files, saved and checked.", report.files);
    let text = match report.skipped_total {
        0 => saved,
        1 => format!("{saved} 1 more could not be read."),
        missing => format!("{saved} {missing} more could not be read."),
    };
    match job.google_drive {
        Some(_) => format!("{text} The upload to Google Drive is next."),
        None => text,
    }
}

/// Keeps backups from starting until it is dropped.
pub struct Hold(Worker);

impl Drop for Hold {
    fn drop(&mut self) {
        self.0.request(|state| state.held = false);
    }
}

/// Something that the window does. It ends when this is dropped.
pub struct Task(Worker);

impl Drop for Task {
    fn drop(&mut self) {
        self.0.lock().tasks -= 1;
    }
}

impl Data {
    fn refresh(&mut self, files: &Files) -> Result<()> {
        let version = |path: &Path| -> Version {
            let metadata = fs::metadata(path).ok()?;
            Some((metadata.modified().ok()?, metadata.len()))
        };
        let versions = [version(&files.config()), version(&files.history())];
        if self.versions != Some(versions) {
            self.versions = None; // Stays so if anything below fails.
            self.config = files.load_config()?;
            self.records = History::at(&files.history()).read()?;
            self.versions = Some(versions);
        }
        Ok(())
    }

    fn plan<'a>(&'a self, now: Timestamp, zone: &'a TimeZone) -> Plan<'a> {
        Plan {
            config: &self.config,
            records: &self.records,
            now,
            zone,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{self, Receiver, Sender};

    use super::*;
    use crate::app::status::Mood;

    /// Passes everything on to the test.
    struct Fake {
        full_screen: Arc<AtomicBool>,
        shown: Sender<Status>,
        notices: Sender<Notice>,
        google: Arc<Mutex<MadeUp>>,
    }

    /// What Google answers, one after another, and how often it was asked.
    #[derive(Default)]
    struct MadeUp {
        errors: Vec<google::Error>,
        sent: usize,
    }

    impl Desktop for Fake {
        fn is_full_screen(&self) -> bool {
            self.full_screen.load(Ordering::Relaxed)
        }

        fn show(&self, status: &Status) {
            let _ = self.shown.send(status.clone());
        }

        fn notify(&self, notice: &Notice) {
            let _ = self.notices.send(notice.clone());
        }

        fn send(
            &self,
            _: &Config,
            _: &Job,
            _: &CancelToken,
            progress: &mut dyn FnMut(Step),
        ) -> std::result::Result<Sent, google::Error> {
            progress(Step::Uploading { bytes: 1, total: 2 });
            let mut google = self.google.lock().unwrap();
            google.sent += 1;
            google.errors.pop().map_or(Ok(Sent::default()), Err)
        }
    }

    struct Fixture {
        folder: tempfile::TempDir,
        worker: Worker,
        thread: Option<JoinHandle<()>>,
        full_screen: Arc<AtomicBool>,
        shown: Receiver<Status>,
        notices: Receiver<Notice>,
        google: Arc<Mutex<MadeUp>>,
    }

    impl Fixture {
        /// `hour` is the time of the daily run.
        fn new(source: &str, time: &str) -> Self {
            let folder = tempfile::tempdir().unwrap();
            let path = |name: &str| folder.path().join(name).display().to_string();
            fs::create_dir(folder.path().join("files")).unwrap();
            fs::write(folder.path().join("files/a.txt"), "hello").unwrap();
            let config = format!(
                "version = 1\n\
                 schedule = {{ time = \"{time}\" }}\n\
                 [[jobs]]\nid = \"docs\"\nname = \"Documents\"\nencrypt = false\n\
                 destination = '{}'\nsource = {{ kind = \"local\", folder = '{}' }}\n",
                path("backups"),
                path(source),
            );
            fs::write(folder.path().join("config.toml"), config).unwrap();

            let full_screen = Arc::new(AtomicBool::new(false));
            let (shown_to, shown) = mpsc::channel();
            let (notices_to, notices) = mpsc::channel();
            let desktop = Fake {
                full_screen: Arc::clone(&full_screen),
                shown: shown_to,
                notices: notices_to,
                google: Arc::default(),
            };
            let google = Arc::clone(&desktop.google);
            let worker = Worker::new(Files::in_folder(folder.path().to_owned()), desktop);
            Self {
                folder,
                worker,
                thread: None,
                full_screen,
                shown,
                notices,
                google,
            }
        }

        /// Encrypts the backup, so that it can go to Google Drive, and sends it there.
        fn with_google_drive(self) -> Self {
            let path = self.folder.path().join("config.toml");
            let mut config = Config::load(&path).unwrap();
            let key = sysel_core::crypto::RecoveryKey::generate();
            config.public_key = Some(key.public_key());
            config.jobs[0].encrypt = true;
            config.jobs[0].google_drive = Some(sysel_core::config::GoogleDrive::Copy);
            config.save(&path).unwrap();
            self
        }

        /// Makes a run due since yesterday.
        fn missed_a_run(self) -> Self {
            let long_ago = Timestamp::now() - jiff::SignedDuration::from_hours(72);
            let config = Config::load(&self.folder.path().join("config.toml")).unwrap();
            self.worker.lock().memory.follow(&config.jobs, long_ago);
            self
        }

        fn start(mut self) -> Self {
            self.thread = Some(self.worker.start_after(Duration::ZERO).unwrap());
            self
        }

        #[track_caller]
        fn wait_for(&self, what: impl Fn(&Status) -> bool) -> Status {
            let end = Instant::now() + Duration::from_secs(20);
            let mut last = None;
            while let Ok(status) = self
                .shown
                .recv_timeout(end.saturating_duration_since(Instant::now()))
            {
                if what(&status) {
                    return status;
                }
                last = Some(status);
            }
            panic!("it never happened, the last status was {last:?}");
        }

        fn records(&self) -> Vec<Record> {
            let path = self.folder.path().join("history.jsonl");
            History::at(&path).read().unwrap()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            self.worker.quit();
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    fn rests(status: &Status) -> bool {
        status.working.is_none()
    }

    #[test]
    fn a_missed_backup_runs_by_itself_and_only_once() {
        let fixture = Fixture::new("files", "00:00").missed_a_run().start();
        fixture.wait_for(|status| status.mood == Mood::Working);
        let status = fixture.wait_for(rests);
        assert_eq!(status.mood, Mood::Asleep, "{status:?}");
        assert!(
            status.detail.contains("next one tomorrow at 00:00"),
            "{status:?}"
        );
        assert!(matches!(
            fixture.records()[..],
            [Record {
                result: RunResult::Done { files: 1, .. },
                ..
            }]
        ));
    }

    #[test]
    fn a_backup_started_by_hand_ignores_a_pause_and_a_game() {
        let fixture = Fixture::new("files", "00:00").start();
        fixture.full_screen.store(true, Ordering::Relaxed);
        fixture.worker.pause(true);
        fixture.wait_for(|status| status.mood == Mood::Paused);
        fixture.worker.run_all().unwrap();
        fixture.wait_for(|status| status.mood == Mood::Working);
        fixture.wait_for(rests);
        assert_eq!(fixture.records().len(), 1);
    }

    #[test]
    fn a_due_backup_waits_for_a_game_and_for_a_pause_to_end() {
        let fixture = Fixture::new("files", "00:00").missed_a_run();
        fixture.full_screen.store(true, Ordering::Relaxed);
        let fixture = fixture.start();
        let status = fixture.wait_for(|status| status.mood == Mood::Paused);
        assert!(status.title.contains("full-screen"), "{status:?}");
        fixture.worker.pause(true);
        fixture.full_screen.store(false, Ordering::Relaxed);
        fixture.wait_for(|status| status.paused);
        assert!(fixture.records().is_empty());
        fixture.worker.pause(false);
        fixture.wait_for(|status| status.mood == Mood::Asleep);
        assert_eq!(fixture.records().len(), 1);
    }

    #[test]
    fn a_finished_backup_goes_to_google_drive_once() {
        let fixture = Fixture::new("files", "00:00").with_google_drive();
        let fixture = fixture.missed_a_run().start();
        fixture.wait_for(|status| status.title == "Uploading Documents to Google Drive");
        let status = fixture.wait_for(rests);
        assert_eq!(status.mood, Mood::Asleep, "{status:?}");
        assert_eq!(status.transfers[0].state, TransferState::Done);
        fixture.worker.send_now("docs".parse().unwrap());
        thread::sleep(Duration::from_millis(300));
        assert_eq!(fixture.google.lock().unwrap().sent, 1);
        assert_eq!(fixture.records().len(), 1);
    }

    #[test]
    fn a_failed_upload_is_repeated_without_another_backup() {
        let fixture = Fixture::new("files", "00:00").with_google_drive();
        let expired = || google::Error::Expired;
        fixture.google.lock().unwrap().errors = vec![expired(), expired()];
        let fixture = fixture.missed_a_run().start();
        let status = fixture.wait_for(|status| status.mood == Mood::Problem);
        assert_eq!(status.title, "Documents is not on Google Drive");
        let notice = fixture
            .notices
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        assert!(
            notice.failed && notice.text.contains("Sign in again"),
            "{notice:?}"
        );

        fixture.worker.try_again("docs".parse().unwrap());
        fixture.wait_for(|status| status.mood == Mood::Working);
        fixture.wait_for(|status| status.mood == Mood::Problem);
        // The user has just signed in to get it there, so nothing holds it up.
        fixture.worker.pause(true);
        fixture.worker.signed_in();
        fixture.wait_for(|status| {
            let mut transfers = status.transfers.iter();
            transfers.any(|transfer| transfer.state == TransferState::Done)
        });
        assert_eq!(fixture.google.lock().unwrap().sent, 3);
        assert_eq!(fixture.records().len(), 1);
    }

    #[test]
    fn an_upload_waits_for_a_pause_unless_the_user_started_it() {
        let fixture = Fixture::new("files", "00:00").with_google_drive();
        fixture.worker.pause(true);
        let fixture = fixture.start();
        fixture.wait_for(|status| status.paused);
        // As if the command line had made the backup.
        let config = Config::load(&fixture.folder.path().join("config.toml")).unwrap();
        let run = Run {
            config: &config,
            job: &config.jobs[0],
            ssh: Path::new("ssh"),
            cancel: &CancelToken::new(),
        };
        let started = Timestamp::now();
        let result = run.backup(started, &mut |_| {});
        let history = History::at(&fixture.folder.path().join("history.jsonl"));
        let record = Record {
            job: config.jobs[0].id.clone(),
            started,
            finished: started,
            result: RunResult::from(&result),
        };
        history.add(&record).unwrap();
        fixture.worker.refresh();
        fixture.wait_for(|status| !status.transfers.is_empty());
        thread::sleep(Duration::from_millis(300));
        assert_eq!(fixture.google.lock().unwrap().sent, 0);
        fixture.worker.send_now(config.jobs[0].id.clone());
        fixture.wait_for(|status| {
            let mut transfers = status.transfers.iter();
            transfers.any(|transfer| transfer.state == TransferState::Done)
        });
    }

    #[test]
    fn an_update_and_a_backup_never_overlap() {
        let fixture = Fixture::new("files", "00:00").missed_a_run();
        let hold = fixture.worker.hold().unwrap();
        assert!(fixture.worker.hold().is_none());
        let fixture = fixture.start();
        fixture.wait_for(rests);
        fixture.worker.run_all().unwrap();
        thread::sleep(Duration::from_millis(300));
        assert!(fixture.records().is_empty());

        drop(hold);
        fixture.wait_for(|status| status.mood == Mood::Working);
        assert!(fixture.worker.hold().is_none());
        fixture.wait_for(|status| rests(status) && !fixture.worker.is_busy());

        let task = fixture.worker.begin_task();
        assert!(fixture.worker.hold().is_none());
        drop(task);
        assert!(fixture.worker.hold().is_some());
    }

    #[test]
    fn a_new_version_is_announced_once() {
        let fixture = Fixture::new("files", "00:00");
        assert!(fixture.worker.is_news("0.2.0"));
        assert!(!fixture.worker.is_news("0.2.0"));
        assert!(fixture.worker.is_news("0.3.0"));
        let memory = Memory::load(&fixture.folder.path().join("state.json"));
        assert_eq!(memory.announced, "0.3.0");
    }

    #[test]
    fn a_message_about_a_good_backup_says_what_is_missing() {
        let mut report = Report {
            files: 10,
            ..Report::default()
        };
        let fixture = Fixture::new("files", "00:00");
        let config = Config::load(&fixture.folder.path().join("config.toml")).unwrap();
        let job = &config.jobs[0];
        assert_eq!(success_text(&report, job), "10 files, saved and checked.");
        report.skipped_total = 5;
        assert!(success_text(&report, job).ends_with("5 more could not be read."));
    }

    #[test]
    fn a_failure_is_shown_noted_and_reported() {
        let fixture = Fixture::new("missing", "00:00").start();
        fixture.worker.run_all().unwrap();
        let status = fixture.wait_for(|status| status.mood == Mood::Problem);
        assert_eq!(status.title, "Documents was not backed up");
        let notice = fixture
            .notices
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        assert!(notice.failed);
        assert!(notice.text.ends_with("There is no good backup yet."));
    }

    #[test]
    fn broken_settings_are_a_problem_until_they_are_repaired() {
        let fixture = Fixture::new("files", "00:00");
        let path = fixture.folder.path().join("config.toml");
        let good = fs::read(&path).unwrap();
        fs::write(&path, "version = 9").unwrap();
        let fixture = fixture.start();
        fixture.wait_for(|status| status.mood == Mood::Problem);
        fs::write(&path, good).unwrap();
        fixture.worker.refresh();
        fixture.wait_for(|status| status.mood == Mood::Asleep);
    }

    #[test]
    fn stopping_is_not_a_failure_but_quitting_leaves_the_run_due() {
        let big = |fixture: &Fixture| {
            let file = fs::File::create(fixture.folder.path().join("files/big")).unwrap();
            file.set_len(2_000_000_000).unwrap();
        };
        let fixture = Fixture::new("files", "00:00").missed_a_run();
        big(&fixture);
        let fixture = fixture.start();
        fixture.wait_for(|status| status.percent.is_some() || status.mood == Mood::Working);
        fixture.worker.stop();
        assert_eq!(fixture.wait_for(rests).mood, Mood::Asleep);
        assert_eq!(fixture.records()[0].result, RunResult::Stopped);
        assert!(fixture.notices.try_recv().is_err());

        let mut fixture = Fixture::new("files", "00:00").missed_a_run();
        big(&fixture);
        fixture = fixture.start();
        fixture.wait_for(|status| status.mood == Mood::Working);
        fixture.worker.quit();
        fixture.thread.take().unwrap().join().unwrap();
        assert!(fixture.records().is_empty());
        let left = fs::read_dir(fixture.folder.path().join("backups")).unwrap();
        let left: Vec<_> = left.map(|entry| entry.unwrap().file_name()).collect();
        assert!(
            !left
                .iter()
                .any(|name| name.to_string_lossy().ends_with(".partial")),
            "{left:?}"
        );
    }
}
