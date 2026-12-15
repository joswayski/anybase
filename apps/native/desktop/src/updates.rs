//! Self-updates from the native preview channel (`crates/dbm-update`).
//!
//! Checks run on a background thread shortly after launch and every 30
//! minutes. A found update is prepared while the app keeps running: the
//! signed executable (or, when running from an AppImage, the signed AppImage)
//! is downloaded and verified against the release key into a private
//! folder. "Restart to update" then only puts it in place of the running one
//! and starts it, and quitting with a prepared update installs it so the next
//! launch is the new build. Development builds have no channel number and
//! never check.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::SystemTime;

use dbm_update::{Available, Day, Release};

/// Where to download Anybase by hand when an update can't install itself.
pub const DOWNLOAD_PAGE_URL: &str = "https://anyba.se";

const FIRST_CHECK_AFTER: f64 = 5.0;
const CHECK_EVERY: f64 = 30.0 * 60.0;

pub enum State {
    Idle,
    Checking,
    UpToDate,
    /// Found and still downloading in the background.
    Available(Available),
    /// Downloaded and verified: restarting only swaps it in.
    Ready(Available),
    /// The user chose to update; the app restarts once it is prepared.
    Installing,
    Failed(String),
}

enum Event {
    Checked {
        result: Result<Option<Available>, String>,
        quiet: bool,
    },
    Prepared {
        build: u64,
        result: Result<Stage, String>,
    },
    History {
        result: Result<Vec<Release>, String>,
        /// Opened after an update rather than from the Help menu.
        unread: bool,
    },
}

/// A verified download in its own private folder.
struct Stage {
    directory: PathBuf,
    file: PathBuf,
}

/// The What's new dialog: release highlights grouped by UTC day.
pub enum WhatsNew {
    Closed,
    Loading,
    Shown(Vec<Day>),
    Failed(String),
}

pub struct Updates {
    pub state: State,
    pub whats_new: WhatsNew,
    /// Shows the update failure dialog (the error, Try again, and Download
    /// from anyba.se). Opens on its own when an install fails, so a failure
    /// is never only a tooltip.
    pub failure_open: bool,
    current: Option<u64>,
    /// The newest build whose highlights this install has shown or skipped.
    acknowledged: Option<u64>,
    acknowledged_changed: bool,
    /// The newest build a check found, prepared in the background.
    target: Option<Available>,
    /// The build being downloaded and verified now.
    preparing: Option<u64>,
    /// `target`, downloaded and verified.
    prepared: Option<Stage>,
    /// The user chose to update: restart once `target` is prepared.
    restart_requested: bool,
    /// What [`Updates::install_prepared`] replaced: the installed path and,
    /// on Windows, the renamed previous executable to put back if the new
    /// build can't start.
    swapped: Option<(PathBuf, Option<PathBuf>)>,
    /// When the installed file was last written as this copy launched, so
    /// quitting never overwrites a build another window installed since.
    launched: Option<SystemTime>,
    checking: bool,
    next_check: f64,
    sender: Sender<Event>,
    receiver: Receiver<Event>,
    wake: crate::Wake,
}

impl Updates {
    pub fn new(wake: crate::Wake) -> Self {
        std::thread::spawn(|| {
            remove_previous_executable();
            remove_stale_update_dirs();
        });
        let (sender, receiver) = mpsc::channel();
        Self {
            state: State::Idle,
            whats_new: WhatsNew::Closed,
            failure_open: false,
            current: dbm_update::current_build(),
            acknowledged: None,
            acknowledged_changed: false,
            target: None,
            preparing: None,
            prepared: None,
            restart_requested: false,
            swapped: None,
            launched: installed_modified(),
            checking: false,
            next_check: FIRST_CHECK_AFTER,
            sender,
            receiver,
            wake,
        }
    }

    pub fn enabled(&self) -> bool {
        self.current.is_some()
    }

    /// Applies finished work and runs the periodic quiet check. `now` is
    /// seconds since launch; the result is how long until the next check,
    /// when the UI should call `poll` again even if nothing woke it.
    pub fn poll(&mut self, now: f64) -> Option<std::time::Duration> {
        while let Ok(event) = self.receiver.try_recv() {
            match event {
                Event::Checked { result, quiet } => {
                    self.checking = false;
                    // Never clobber an active install with a late check result.
                    if matches!(self.state, State::Installing) {
                        continue;
                    }
                    match (result, quiet) {
                        (Ok(Some(update)), _) => self.offer(update),
                        (Ok(None), false) if self.target.is_none() => {
                            self.state = State::UpToDate;
                        }
                        (Err(error), false) => self.state = State::Failed(error),
                        // A quiet check that finds nothing leaves the control
                        // as it was.
                        _ => {
                            if matches!(self.state, State::Checking) {
                                self.state = self.settled();
                            }
                        }
                    }
                }
                Event::Prepared { build, result } => self.prepared(build, result),
                Event::History { result, unread } => self.history_loaded(result, unread),
            }
        }
        // The dialog only describes a failure; a later check that finds an
        // update closes it.
        if !matches!(self.state, State::Failed(_)) {
            self.failure_open = false;
        }
        if !self.enabled() {
            return None;
        }
        if now >= self.next_check {
            self.next_check = now + CHECK_EVERY;
            self.check(true);
        }
        Some(std::time::Duration::from_secs_f64(
            (self.next_check - now).max(1.0),
        ))
    }

    pub fn check(&mut self, quiet: bool) {
        let Some(current) = self.current else { return };
        if self.checking || matches!(self.state, State::Checking | State::Installing) {
            return;
        }
        self.checking = true;
        if !quiet {
            self.state = State::Checking;
            self.failure_open = false;
        }
        let sender = self.sender.clone();
        let wake = self.wake.clone();
        std::thread::spawn(move || {
            let result = match appimage() {
                Some(_) => dbm_update::check_platform(current, dbm_update::LINUX_APPIMAGE),
                None => dbm_update::check(current),
            };
            let _ = sender.send(Event::Checked { result, quiet });
            wake();
        });
    }

    /// Shows a found build and starts preparing it.
    fn offer(&mut self, update: Available) {
        self.set_target(update.clone());
        self.state = if self.prepared.is_some() {
            State::Ready(update)
        } else {
            State::Available(update)
        };
        self.prepare();
    }

    /// What the control shows once a check settles: the found build, or
    /// nothing.
    fn settled(&self) -> State {
        match (&self.target, &self.prepared) {
            (Some(update), Some(_)) => State::Ready(update.clone()),
            (Some(update), None) => State::Available(update.clone()),
            (None, _) => State::Idle,
        }
    }

    fn set_target(&mut self, update: Available) {
        if self
            .target
            .as_ref()
            .is_some_and(|target| target.build != update.build)
        {
            self.discard_prepared();
        }
        self.target = Some(update);
    }

    fn discard_prepared(&mut self) {
        if let Some(stage) = self.prepared.take() {
            let _ = std::fs::remove_dir_all(stage.directory);
        }
    }

    /// Downloads and verifies `target` in the background, unless it is
    /// already prepared or a download is running (whose result starts the
    /// next one).
    fn prepare(&mut self) {
        let Some(update) = self.target.clone() else {
            return;
        };
        if self.preparing.is_some() || self.prepared.is_some() {
            return;
        }
        self.preparing = Some(update.build);
        let sender = self.sender.clone();
        let wake = self.wake.clone();
        std::thread::spawn(move || {
            let result = prepare_update_stage_dir(update.build).and_then(|directory| {
                match dbm_update::download(&update, &directory) {
                    Ok(file) => Ok(Stage { directory, file }),
                    Err(error) => {
                        let _ = std::fs::remove_dir_all(&directory);
                        Err(error)
                    }
                }
            });
            let _ = sender.send(Event::Prepared {
                build: update.build,
                result,
            });
            wake();
        });
    }

    fn prepared(&mut self, build: u64, result: Result<Stage, String>) {
        self.preparing = None;
        let wanted = self.target.as_ref().is_some_and(|t| t.build == build);
        match result {
            Ok(stage) if wanted => {
                self.prepared = Some(stage);
                if !matches!(self.state, State::Installing | State::Checking) {
                    self.state = self.settled();
                }
            }
            // A newer build was found meanwhile: prepare that one instead.
            Ok(stage) => {
                let _ = std::fs::remove_dir_all(stage.directory);
                self.prepare();
            }
            Err(error) if wanted && self.restart_requested => {
                self.restart_requested = false;
                self.state = State::Failed(error);
                self.failure_open = true;
            }
            // Preparing on its own fails quietly; the next check tries again,
            // and choosing to update shows the error.
            Err(_) if wanted => {}
            Err(_) => self.prepare(),
        }
    }

    /// The user chose to update to `update`: restart into it as soon as it
    /// is prepared, which it usually already is.
    pub fn install(&mut self, update: Available) {
        if matches!(self.state, State::Installing) {
            return;
        }
        self.mark_reviewed(&update);
        self.set_target(update);
        self.state = State::Installing;
        self.restart_requested = true;
        self.prepare();
    }

    /// Whether the build is staged; the review dialog then offers Restart.
    pub fn is_prepared(&self) -> bool {
        self.prepared.is_some()
    }

    /// The user chose to update and it is prepared: the app saves its open
    /// tabs (`crate::session`) and calls [`Updates::install_prepared`].
    pub fn ready_to_restart(&self) -> bool {
        self.restart_requested && self.prepared.is_some()
    }

    /// Puts the prepared build in place of this copy. On success the app
    /// saves its window, calls [`Updates::relaunch`], and exits. On failure
    /// this copy is unchanged and keeps running with the failure dialog
    /// open (or, if the download was cleared meanwhile, downloads it again
    /// and asks to restart once more).
    pub fn install_prepared(&mut self) -> bool {
        let Some(stage) = self.prepared.take() else {
            return false;
        };
        if !stage.file.is_file() {
            // Another Anybase window cleared old update folders.
            self.prepare();
            return false;
        }
        match installed_path().and_then(|current| replace(&stage.file, &current)) {
            Ok(swapped) => {
                let _ = std::fs::remove_dir_all(&stage.directory);
                self.swapped = Some(swapped);
                true
            }
            Err(error) => {
                self.prepared = Some(stage);
                self.restart_requested = false;
                self.state = State::Failed(error);
                self.failure_open = true;
                false
            }
        }
    }

    /// Starts the build [`Updates::install_prepared`] put in place, with
    /// this launch's arguments and `--after-update`. Returns false when it
    /// couldn't start; on Windows the previous build is put back first.
    pub fn relaunch(&mut self) -> bool {
        let Some((current, previous)) = self.swapped.take() else {
            return false;
        };
        let started = std::process::Command::new(&current)
            .args(
                std::env::args_os()
                    .skip(1)
                    .filter(|arg| arg != "--after-update"),
            )
            .arg("--after-update")
            .spawn();
        match started {
            Ok(_) => true,
            Err(error) => {
                if let Some(previous) = previous {
                    let _ = std::fs::remove_file(&current);
                    let _ = std::fs::rename(&previous, &current);
                }
                self.state = State::Failed(format!("Couldn't install the update: {error}"));
                self.failure_open = true;
                false
            }
        }
    }

    /// Quitting with a prepared build installs it, so the next launch is
    /// already the new version. Silent: on any failure this copy stays as
    /// it was and the next check offers the update again.
    pub fn install_on_quit(&mut self) {
        let Some(stage) = self.prepared.take() else {
            return;
        };
        // Never overwrite a build another Anybase window installed since
        // this one launched; it may be newer.
        let unchanged = self
            .launched
            .is_none_or(|at| installed_modified() == Some(at));
        if unchanged
            && stage.file.is_file()
            && let Ok(current) = installed_path()
        {
            let _ = replace(&stage.file, &current);
        }
        let _ = std::fs::remove_dir_all(&stage.directory);
    }

    /// Starts What's new for this launch from the stored acknowledgement. A
    /// first launch only records the installed build; after an update, the
    /// highlights it has not shown yet open once.
    pub fn start_whats_new(&mut self, acknowledged: Option<u64>) {
        let Some(current) = self.current else { return };
        self.acknowledged = acknowledged;
        match acknowledged {
            None => self.acknowledge(current),
            Some(seen) if seen < current => self.fetch_history(true),
            Some(_) => {}
        }
    }

    /// Every highlighted release up to this build, from the Help menu.
    pub fn open_whats_new(&mut self) {
        if self.current.is_none() || matches!(self.whats_new, WhatsNew::Loading) {
            return;
        }
        self.whats_new = WhatsNew::Loading;
        self.fetch_history(false);
    }

    pub fn close_whats_new(&mut self) {
        self.whats_new = WhatsNew::Closed;
        if let Some(current) = self.current {
            self.acknowledge(current);
        }
    }

    /// A newly acknowledged build to store, once per change.
    pub fn take_acknowledged(&mut self) -> Option<u64> {
        std::mem::take(&mut self.acknowledged_changed)
            .then_some(self.acknowledged)
            .flatten()
    }

    /// The review just showed these highlights, so the restarted build does
    /// not open them again.
    fn mark_reviewed(&mut self, update: &Available) {
        if update.highlights.is_some() {
            self.acknowledge(update.build);
        }
    }

    fn acknowledge(&mut self, build: u64) {
        if self.acknowledged.is_none_or(|seen| seen < build) {
            self.acknowledged = Some(build);
            self.acknowledged_changed = true;
        }
    }

    fn fetch_history(&mut self, unread: bool) {
        let sender = self.sender.clone();
        let wake = self.wake.clone();
        std::thread::spawn(move || {
            let _ = sender.send(Event::History {
                result: dbm_update::history(),
                unread,
            });
            wake();
        });
    }

    fn history_loaded(&mut self, result: Result<Vec<Release>, String>, unread: bool) {
        let Some(current) = self.current else { return };
        if unread {
            // A failed quiet fetch tries again next launch.
            let Ok(releases) = result else { return };
            let days = dbm_update::days(&releases, self.acknowledged.unwrap_or(current), current);
            if days.is_empty() {
                self.acknowledge(current);
            } else if matches!(self.whats_new, WhatsNew::Closed) {
                self.whats_new = WhatsNew::Shown(days);
            }
            return;
        }
        if matches!(self.whats_new, WhatsNew::Loading) {
            self.whats_new = match result {
                Ok(releases) => WhatsNew::Shown(dbm_update::days(&releases, 0, current)),
                Err(error) => WhatsNew::Failed(error),
            };
        }
    }

    /// The desktop `UpdateControl`'s wording.
    pub fn label(&self) -> String {
        match &self.state {
            State::Idle => String::new(),
            State::Checking => "Checking…".into(),
            State::UpToDate => "Up to date".into(),
            State::Available(update) => format!("Update to v{}", update.version),
            State::Ready(_) => "Restart to update".into(),
            State::Installing => "Installing…".into(),
            State::Failed(_) => "Retry update".into(),
        }
    }

    pub fn version_label(&self) -> String {
        format!(
            "Version {}",
            dbm_update::current_version().unwrap_or_default()
        )
    }
}

/// Where Windows keeps the replaced executable until the next launch; a
/// running .exe can be renamed but not overwritten.
fn previous_executable(current: &Path) -> PathBuf {
    current.with_extension("previous.exe")
}

fn remove_previous_executable() {
    if cfg!(windows)
        && let Ok(current) = std::env::current_exe()
    {
        let _ = std::fs::remove_file(previous_executable(&current));
    }
}

/// The AppImage this process runs from. Its executable lives in a read-only
/// mount, so updates replace the image itself.
fn appimage() -> Option<PathBuf> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .filter(|path| path.is_file())
}

fn update_cache_root() -> Option<PathBuf> {
    directories::ProjectDirs::from("io", "github", "dbm")
        .map(|dirs| dirs.cache_dir().join("updates"))
}

fn prepare_update_stage_dir(build: u64) -> Result<PathBuf, String> {
    let root = update_cache_root().unwrap_or_else(std::env::temp_dir);
    std::fs::create_dir_all(&root)
        .map_err(|error| format!("Couldn't prepare the update folder: {error}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700));
    }
    let directory = root.join(format!("dbm-update-{build}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&directory)
        .map_err(|error| format!("Couldn't prepare the update folder: {error}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700));
    }
    Ok(directory)
}

fn remove_stale_update_dirs() {
    let cutoff = std::time::Duration::from_secs(60 * 60);
    let mut roots = Vec::with_capacity(2);
    if let Some(cache) = update_cache_root() {
        roots.push(cache);
    }
    roots.push(std::env::temp_dir());
    for root in roots {
        let Ok(entries) = std::fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if !name
                .to_str()
                .is_some_and(|name| name.starts_with("dbm-update-"))
            {
                continue;
            }
            // Leave recently modified staging folders alone so a second
            // launched instance cannot delete an in-progress download.
            let is_recent = entry
                .metadata()
                .ok()
                .and_then(|meta| meta.modified().ok())
                .and_then(|modified| modified.elapsed().ok())
                .is_some_and(|age| age < cutoff);
            if !is_recent {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
}

/// The file an update replaces: the AppImage this process runs from, or its
/// executable.
fn installed_path() -> Result<PathBuf, String> {
    match appimage() {
        Some(image) => Ok(image),
        None => {
            std::env::current_exe().map_err(|error| format!("Couldn't install the update: {error}"))
        }
    }
}

fn installed_modified() -> Option<SystemTime> {
    std::fs::metadata(installed_path().ok()?)
        .ok()?
        .modified()
        .ok()
}

/// Puts the verified `download` in place of `current`, the running
/// executable or AppImage, and returns `current` with, on Windows, the
/// renamed previous executable. On failure `current` is left as it was.
fn replace(download: &Path, current: &Path) -> Result<(PathBuf, Option<PathBuf>), String> {
    let failed = |error: std::io::Error| format!("Couldn't install the update: {error}");
    if cfg!(windows) {
        // A running .exe can be renamed but not overwritten.
        let previous = previous_executable(current);
        let _ = std::fs::remove_file(&previous);
        std::fs::rename(current, &previous).map_err(failed)?;
        let copy_result = std::fs::copy(download, current).map(|_| {
            if let Ok(file) = std::fs::File::open(current) {
                let _ = file.sync_all();
            }
        });
        if let Err(error) = copy_result {
            let _ = std::fs::remove_file(current);
            let _ = std::fs::rename(&previous, current);
            return Err(failed(error));
        }
        return Ok((current.to_path_buf(), Some(previous)));
    }
    // Copy beside the executable first so the final rename is atomic on
    // one filesystem; the running process keeps its open inode.
    let staged = current.with_extension("new");
    let stage_result = (|| -> std::io::Result<()> {
        std::fs::copy(download, &staged)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))?;
        }
        if let Ok(file) = std::fs::File::open(&staged) {
            let _ = file.sync_all();
        }
        std::fs::rename(&staged, current)
    })();
    if let Err(error) = stage_result {
        let _ = std::fs::remove_file(&staged);
        return Err(failed(error));
    }
    Ok((current.to_path_buf(), None))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_labels_distinguish_versions_from_status() {
        let mut updates = Updates::new(std::sync::Arc::new(|| {}));
        assert!(updates.label().is_empty());
        assert!(updates.version_label().starts_with("Version "));
        updates.state = State::UpToDate;
        assert_eq!(updates.label(), "Up to date");
        updates.state = State::Available(available(None));
        assert_eq!(updates.label(), "Update to v2026.10.08.1");
    }

    fn available(highlights: Option<Vec<dbm_update::Highlight>>) -> Available {
        Available {
            build: 2026100801,
            version: "2026.10.08.1".into(),
            notes: String::new(),
            url: String::new(),
            signature: String::new(),
            highlights,
            released: None,
            commit: None,
            patch: None,
        }
    }

    fn release(build: u64, title: &str) -> Release {
        Release {
            build,
            version: build.to_string(),
            commit: String::new(),
            published_at: "2026-10-18T12:00:00Z".into(),
            highlights: vec![dbm_update::Highlight {
                title: title.into(),
                body: String::new(),
                platforms: Vec::new(),
            }],
        }
    }

    /// A staged download in a fresh folder, as preparing leaves it.
    fn stage() -> Stage {
        let directory =
            std::env::temp_dir().join(format!("dbm-update-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let file = directory.join("dbm");
        std::fs::write(&file, b"new build").unwrap();
        Stage { directory, file }
    }

    /// Updates for build 30 with a download for `available()` running, so
    /// tests feed its result instead of fetching.
    fn preparing() -> Updates {
        let mut updates = Updates::new(std::sync::Arc::new(|| {}));
        updates.current = Some(30);
        updates.preparing = Some(available(None).build);
        updates
    }

    #[test]
    fn a_found_update_is_prepared_before_the_user_chooses_to_restart() {
        let mut updates = preparing();
        let found = Event::Checked {
            result: Ok(Some(available(None))),
            quiet: true,
        };
        updates.sender.send(found).unwrap();
        updates.poll(0.0);
        assert_eq!(updates.label(), "Update to v2026.10.08.1");
        let staged = stage();
        let directory = staged.directory.clone();
        updates
            .sender
            .send(Event::Prepared {
                build: 2026100801,
                result: Ok(staged),
            })
            .unwrap();
        updates.poll(1.0);
        assert_eq!(updates.label(), "Restart to update");
        // Prepared alone never restarts; choosing to update does, at once.
        assert!(!updates.ready_to_restart());
        let State::Ready(update) = &updates.state else {
            panic!("expected a prepared update")
        };
        updates.install(update.clone());
        assert!(updates.ready_to_restart());
        assert!(updates.preparing.is_none(), "nothing downloads again");
        // A later check for the same build keeps the download.
        updates.restart_requested = false;
        updates.state = State::Ready(available(None));
        updates.offer(available(None));
        assert!(updates.is_prepared() && directory.is_dir());
        // A newer build replaces it, and its folder goes.
        updates.preparing = Some(2026100802);
        updates.offer(Available {
            build: 2026100802,
            version: "2026.10.08.2".into(),
            ..available(None)
        });
        assert!(!updates.is_prepared() && !directory.exists());
        assert_eq!(updates.label(), "Update to v2026.10.08.2");
    }

    #[test]
    fn preparing_fails_quietly_until_the_user_chooses_to_update() {
        let mut updates = preparing();
        updates.offer(available(None));
        let failed = || Event::Prepared {
            build: 2026100801,
            result: Err("signature mismatch".into()),
        };
        updates.sender.send(failed()).unwrap();
        updates.poll(0.0);
        assert!(matches!(updates.state, State::Available(_)));
        assert!(!updates.failure_open);
        // Choosing to update downloads again, and that failure is shown.
        updates.preparing = Some(2026100801);
        updates.install(available(None));
        assert!(matches!(updates.state, State::Installing));
        updates.sender.send(failed()).unwrap();
        updates.poll(1.0);
        assert!(matches!(&updates.state, State::Failed(m) if m == "signature mismatch"));
        assert!(updates.failure_open);
        // Trying again closes it; a failed quiet check never opens it.
        updates.check(false);
        assert!(!updates.failure_open);
        updates.state = State::Idle;
        updates
            .sender
            .send(Event::Checked {
                result: Err("offline".into()),
                quiet: true,
            })
            .unwrap();
        updates.poll(2.0);
        assert!(!updates.failure_open);
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_swap_leaves_the_installed_build_in_place() {
        let staged = stage();
        let current = staged.directory.join("installed");
        std::fs::write(&current, b"old build").unwrap();
        let missing = staged.directory.join("gone");
        assert!(replace(&missing, &current).is_err());
        assert_eq!(std::fs::read(&current).unwrap(), b"old build");
        assert!(!current.with_extension("new").exists());
        replace(&staged.file, &current).unwrap();
        assert_eq!(std::fs::read(&current).unwrap(), b"new build");
        std::fs::remove_dir_all(staged.directory).unwrap();
    }

    #[test]
    fn whats_new_opens_once_for_unseen_highlights() {
        let mut updates = Updates::new(std::sync::Arc::new(|| {}));
        updates.current = Some(30);
        // First launch: record the installed build without fetching.
        updates.start_whats_new(None);
        assert_eq!(updates.take_acknowledged(), Some(30));
        assert_eq!(updates.take_acknowledged(), None);

        // After an update from build 10, only releases since then open.
        updates.acknowledged = Some(10);
        let releases = vec![
            release(10, "Seen"),
            release(20, "New"),
            release(40, "Later"),
        ];
        updates.history_loaded(Ok(releases.clone()), true);
        let WhatsNew::Shown(days) = &updates.whats_new else {
            panic!("expected unread highlights")
        };
        let builds: Vec<u64> = days[0].releases.iter().map(|r| r.build).collect();
        assert_eq!(builds, [20]);
        updates.close_whats_new();
        assert_eq!(updates.take_acknowledged(), Some(30));

        // Nothing unseen: stay closed and acknowledge quietly.
        updates.acknowledged = Some(20);
        updates.history_loaded(Ok(releases), true);
        assert!(matches!(updates.whats_new, WhatsNew::Closed));
        assert_eq!(updates.take_acknowledged(), Some(30));
    }

    #[test]
    fn installing_from_the_review_marks_its_highlights_read() {
        let mut updates = Updates::new(std::sync::Arc::new(|| {}));
        updates.acknowledged = Some(1);
        // Plain notes alone are not highlights the build would reopen.
        updates.mark_reviewed(&available(None));
        assert_eq!(updates.take_acknowledged(), None);
        updates.mark_reviewed(&available(Some(Vec::new())));
        assert_eq!(updates.take_acknowledged(), Some(2026100801));
        // An older build never lowers the acknowledgement.
        updates.acknowledge(5);
        assert_eq!(updates.take_acknowledged(), None);
    }
}
