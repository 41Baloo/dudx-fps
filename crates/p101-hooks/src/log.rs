use crossbeam_queue::ArrayQueue;
use std::{
    fmt::{self, Arguments, Debug, Display},
    fs::{File, OpenOptions, create_dir_all, rename},
    io::{self, Cursor, Write},
    os::windows::fs::OpenOptionsExt,
    panic,
    path::Path,
    process,
    sync::{
        Mutex, OnceLock, PoisonError,
        atomic::{
            AtomicBool, AtomicU64,
            Ordering::{Acquire, Relaxed, Release},
        },
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tracing::{
    Event, Metadata, Subscriber,
    field::Field,
    span::{Attributes, Id, Record},
};
use windows::Win32::{
    Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE},
    System::SystemInformation::GetLocalTime,
};

/// The log of the session, and the thread that writes the detailed one. The log of a release holds only the
/// start, warnings, errors and the end. Each of its lines is written at once by the thread that has it.
pub struct Log {
    queue: &'static Queue,
    writer: JoinHandle<File>,
}

/// When the log was opened, and a second handle to its file, for lines that cannot wait for the thread
/// of the log, which owns the first. This one is never closed, so unlike the first it lets another
/// client rename the file.
static DIRECT_FILE: OnceLock<(Instant, File)> = OnceLock::new();

impl Log {
    pub const FILE_NAME: &str = "performance_101.log";
    pub const DETAILED: bool = cfg!(any(debug_assertions, test, not(feature = "minimal-log")));
    const KEPT_FILES: usize = 5;
    const MAX_RELEASE_LINES: usize = 100;

    /// Opens the log in this folder. The last one becomes number 1, the older ones move up by one, and
    /// the oldest goes. If another client still writes to the last one, both share it and none moves.
    pub(crate) fn open_file(folder: &Path) -> io::Result<File> {
        const NO_RENAME: u32 = FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0;
        create_dir_all(folder)?;
        let current = folder.join(Self::FILE_NAME);
        if rename(&current, folder.join(Self::rotated_name(0))).is_ok() {
            for age in (0..Self::KEPT_FILES).rev() {
                let [from, to] = [age, age + 1].map(|age| folder.join(Self::rotated_name(age)));
                let _ = rename(from, to);
            }
        }
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        let file = options.clone().share_mode(NO_RENAME).open(&current)?;
        let _ = DIRECT_FILE.set((Instant::now(), options.open(current)?));
        Ok(file)
    }

    /// Returns the file name of an older log: 1 is the last one, 2 that before it, and 0 the last one
    /// until the others have moved up. If another client still writes to it, it cannot get that name.
    fn rotated_name(age: usize) -> String {
        format!("performance_101.{age}.log")
    }

    /// Returns the beginning of a line: the time since the log was opened, and the ID of our process,
    /// because two clients may share the file.
    fn stamp(opened: Instant) -> impl Display {
        let time = opened.elapsed();
        let (seconds, micros, process) = (time.as_secs(), time.subsec_micros(), process::id());
        fmt::from_fn(move |text| write!(text, "+{seconds}.{micros:06}s [{process}]"))
    }

    /// Writes that the process exits. That may have ended a thread that held the lock of the heap, so the
    /// line is made on the stack.
    pub(crate) fn write_process_exit() {
        if let Some((opened, _)) = DIRECT_FILE.get() {
            let mut line = Cursor::new([0; 128]);
            if writeln!(line, "{} process exit", Self::stamp(*opened)).is_ok() {
                Self::write_directly(&line.get_ref()[..line.position() as usize]);
            }
        }
    }

    fn write_directly(line: &[u8]) {
        if let Some((_, file)) = DIRECT_FILE.get() {
            let mut file = file;
            let _ = file.write_all(line);
        }
    }

    /// Writes a line at once.
    pub(crate) fn write_now(text: impl Display) {
        if let Some((opened, _)) = DIRECT_FILE.get() {
            let line = format!("{} {text}\n", Self::stamp(*opened));
            Self::write_directly(line.as_bytes());
        }
    }

    /// Writes a line of a release at once, unless the same one is there already or the log has
    /// [`Self::MAX_RELEASE_LINES`]. So a fault that comes back every second does not fill the disk.
    fn write_once(text: impl Display) {
        static WRITTEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let text = text.to_string();
        let mut written = WRITTEN.lock().unwrap_or_else(PoisonError::into_inner);
        if written.len() < Self::MAX_RELEASE_LINES && !written.contains(&text) {
            Self::write_now(&text);
            written.push(text);
        }
    }

    pub(crate) fn start_writer(mut file: File) -> io::Result<Self> {
        let queue: &'static Queue = Box::leak(Box::new(Queue {
            opened: DIRECT_FILE.get().unwrap().0,
            lines: ArrayQueue::new(8192),
            dropped: AtomicU64::new(0),
            is_closed: AtomicBool::new(false),
        }));
        let writer = thread::Builder::new()
            .name("p101 log".into())
            .spawn(move || {
                let _ = queue.write_lines(&mut file);
                queue.close();
                file
            })?;
        let now = unsafe { GetLocalTime() };
        let date = format!("{:04}-{:02}-{:02}", now.wYear, now.wMonth, now.wDay);
        let time = format!("{:02}:{:02}:{:02}", now.wHour, now.wMinute, now.wSecond);
        queue.push(format_args!("log opened on {date} at {time}"));
        Ok(Self { queue, writer })
    }

    /// Sends the events of `tracing` and the panics of all threads to this log. A panic is written at
    /// once, because it may end the process.
    pub(crate) fn install_global(&self) {
        let queue = self.queue;
        Self::install(|text| queue.push(text), Self::write_now);
    }

    /// Sends the events of `tracing` and the panics of all threads to the log of a release.
    pub(crate) fn install_release() {
        Self::install(|text| Self::write_once(text), Self::write_once);
    }

    fn install(
        write_event: impl Fn(Arguments<'_>) + Send + Sync + 'static,
        write_panic: fn(String),
    ) {
        let _ = tracing::subscriber::set_global_default(EventReader(write_event));
        let previous_hook = panic::take_hook();
        panic::set_hook(Box::new(move |panic| {
            let thread = thread::current();
            let name = thread.name().unwrap_or("without a name");
            write_panic(format!("ERROR thread {name} {panic}").replace('\n', " "));
            previous_hook(panic);
        }));
    }

    /// Waits until the queued lines are written, and adds the last one even to a full log.
    pub(crate) fn close(self, last: String) {
        self.queue.close();
        self.writer.thread().unpark();
        if let Ok(mut file) = self.writer.join() {
            let _ = file.write_all(self.queue.format_line(last).as_bytes());
        }
    }
}

/// The lines that wait for the thread of the log.
struct Queue {
    opened: Instant,
    lines: ArrayQueue<String>,
    dropped: AtomicU64,
    is_closed: AtomicBool,
}

impl Queue {
    const MAX_FILE_BYTES: usize = if cfg!(test) { 64 << 10 } else { 64 << 20 };

    /// Adds a line, or drops it if the queue is full or closed.
    fn push(&self, text: impl Display) {
        if self.is_closed.load(Acquire) {
            return;
        }
        if self.lines.push(self.format_line(text)).is_err() {
            self.dropped.fetch_add(1, Relaxed);
        }
    }

    fn format_line(&self, text: impl Display) -> String {
        format!("{} {text}\n", Log::stamp(self.opened))
    }

    fn close(&self) {
        self.is_closed.store(true, Release);
    }

    /// Writes the lines until the log is full, or until the queue is closed and empty.
    fn write_lines(&self, file: &mut impl Write) -> io::Result<()> {
        let mut bytes = 0;
        loop {
            let is_last = self.is_closed.load(Acquire);
            let dropped = self.dropped.swap(0, Relaxed);
            while let Some(line) = self.lines.pop() {
                file.write_all(line.as_bytes())?;
                bytes += line.len();
                if bytes > Self::MAX_FILE_BYTES {
                    let full = self.format_line("WARN log: full at 64 MB, later lines are lost");
                    return file.write_all(full.as_bytes());
                }
            }
            if dropped > 0 {
                let lost = format_args!("WARN log: {dropped}x line lost, the queue was full");
                file.write_all(self.format_line(lost).as_bytes())?;
            }
            if is_last {
                return Ok(());
            }
            thread::park_timeout(Duration::from_millis(20));
        }
    }
}

/// Gives a function the level and the message of each event, the only field that ours have. Ignores spans,
/// which we do not use.
struct EventReader<W>(W);

impl<W: Fn(Arguments<'_>) + 'static> Subscriber for EventReader<W> {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn event(&self, event: &Event<'_>) {
        let level = event.metadata().level();
        event.record(&mut |_: &Field, text: &dyn Debug| {
            (self.0)(format_args!("{level} {text:?}"));
        });
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{read_to_string, write};
    use tempfile::tempdir;

    fn open(folder: &Path) -> Log {
        Log::start_writer(Log::open_file(folder).unwrap()).unwrap()
    }

    #[test]
    fn last_line_follows_a_full_log() {
        let folder = tempdir().unwrap();
        let log = open(folder.path());
        log.queue.push("x".repeat(Queue::MAX_FILE_BYTES));
        log.close("the reasons".into());
        let text = read_to_string(folder.path().join(Log::FILE_NAME)).unwrap();
        let (_, end) = text.split_once("x\n").unwrap();
        let lines: Vec<_> = end.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("] WARN log: full") && lines[1].ends_with("] the reasons"));
    }

    #[test]
    fn two_logs_share_and_rotate_files() {
        let folder = tempdir().unwrap();
        let read = |name: &str| read_to_string(folder.path().join(name)).unwrap();
        write(folder.path().join(Log::FILE_NAME), "older").unwrap();
        let first = open(folder.path());
        let other = open(folder.path());
        first.close("the first game".into());
        other.close("the second game".into());
        assert_eq!(read(&Log::rotated_name(1)), "older");
        let shared = read(Log::FILE_NAME);
        assert!(shared.contains("the first game") && shared.contains("the second game"));
        for age in 1..=Log::KEPT_FILES {
            open(folder.path()).close(String::new());
            assert_eq!(read(&Log::rotated_name(age)), shared);
        }
        let files = folder.path().read_dir().unwrap();
        assert_eq!(files.count(), 1 + Log::KEPT_FILES);
    }
}
