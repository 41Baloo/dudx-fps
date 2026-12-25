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

pub struct Log {
    queue: &'static Queue,
    writer: JoinHandle<File>,
}

/// When the log was opened, and a handle to its file that lets another client rename it.
static DIRECT_FILE: OnceLock<(Instant, File)> = OnceLock::new();

impl Log {
    pub const FILE_NAME: &str = "performance_101.log";
    pub const DETAILED: bool = cfg!(any(debug_assertions, not(feature = "minimal-log")));
    const KEPT_FILES: usize = 5;
    const MAX_RELEASE_LINES: usize = 100;

    /// If another client still writes to the last log, both share it.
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

    /// 1 is the last log, 2 that before it, and 0 the last one until the others have moved up.
    fn rotated_name(age: usize) -> String {
        format!("performance_101.{age}.log")
    }

    fn stamp(opened: Instant) -> impl Display {
        let time = opened.elapsed();
        let (seconds, micros, process) = (time.as_secs(), time.subsec_micros(), process::id());
        fmt::from_fn(move |text| write!(text, "+{seconds}.{micros:06}s [{process}]"))
    }

    /// A thread that the exit ended may hold the heap's lock, so the line is made on the stack.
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

    pub(crate) fn write_now(text: impl Display) {
        if let Some((opened, _)) = DIRECT_FILE.get() {
            let line = format!("{} {text}\n", Self::stamp(*opened));
            Self::write_directly(line.as_bytes());
        }
    }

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

    pub(crate) fn install_global(&self) {
        let queue = self.queue;
        Self::install(|text| queue.push(text), Self::write_now);
    }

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

    pub(crate) fn close(self, last: String) {
        self.queue.close();
        self.writer.thread().unpark();
        if let Ok(mut file) = self.writer.join() {
            let _ = file.write_all(self.queue.format_line(last).as_bytes());
        }
    }
}

struct Queue {
    opened: Instant,
    lines: ArrayQueue<String>,
    dropped: AtomicU64,
    is_closed: AtomicBool,
}

impl Queue {
    const MAX_FILE_BYTES: usize = 64 << 20;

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
