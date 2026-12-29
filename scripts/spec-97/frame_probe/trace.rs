//! Opt-in diagnostic events for an isolated build. No user data or typed characters.
#![allow(missing_docs)]
use std::{
    cell::Cell,
    fs::OpenOptions,
    io::{BufWriter, Write},
    marker::PhantomData,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};
#[link(name = "kernel32")]
unsafe extern "system" {
    fn QueryPerformanceCounter(q: *mut i64) -> i32;
    fn QueryPerformanceFrequency(q: *mut i64) -> i32;
    fn GetCurrentThreadId() -> u32;
}
pub fn tick() -> i64 {
    let mut q = 0;
    unsafe {
        QueryPerformanceCounter(&mut q);
    }
    q
}
static NEXT: AtomicU64 = AtomicU64::new(1);
static STREAM: OnceLock<Mutex<Buffer>> = OnceLock::new();
const LIMIT: usize = 32768;
struct Buffer {
    data: Vec<Event>,
    lost: usize,
    sealed: bool,
}
struct Event {
    tick: i64,
    tid: u32,
    rid: u64,
    frame: u64,
    name: &'static str,
    phase: &'static str,
    values: [i64; 4],
}
thread_local! {
    static RID:Cell<u64>=const {Cell::new(0)};
    static FRAME:Cell<u64>=const {Cell::new(0)};
}
pub fn enabled() -> bool {
    STREAM.get().is_some()
}
pub fn request() -> u64 {
    NEXT.fetch_add(1, Ordering::Relaxed)
}
pub fn current() -> u64 {
    RID.get()
}
pub fn next_frame() {
    if enabled() {
        FRAME.set(request());
        mark("layout.begin");
    }
}
#[must_use]
pub struct Context(u64, PhantomData<Rc<()>>);
pub fn enter(id: u64) -> Context {
    Context(RID.replace(id), PhantomData)
}
impl Drop for Context {
    fn drop(&mut self) {
        RID.set(self.0)
    }
}
fn write(name: &'static str, phase: &'static str, values: [i64; 4]) {
    if let Some(stream) = STREAM.get() {
        let tick = tick();
        let mut trace = stream.lock().unwrap_or_else(|e| e.into_inner());
        if trace.sealed {
            return;
        }
        if trace.data.len() >= LIMIT {
            trace.lost += 1;
            return;
        }
        trace.data.push(Event {
            tick,
            tid: unsafe { GetCurrentThreadId() },
            rid: current(),
            frame: FRAME.get(),
            name,
            phase,
            values,
        });
    }
}
pub fn metric(name: &'static str, a: i64, b: i64, c: i64, d: i64) {
    write(name, "point", [a, b, c, d])
}
pub fn mark(name: &'static str) {
    metric(name, 0, 0, 0, 0)
}
#[must_use]
pub struct Span(&'static str);
pub fn span(name: &'static str) -> Span {
    write(name, "begin", [0; 4]);
    Span(name)
}
impl Drop for Span {
    fn drop(&mut self) {
        write(self.0, "end", [0; 4])
    }
}
#[must_use]
pub struct Session(Option<PathBuf>);
pub fn start() -> Session {
    let root = std::env::var_os("LLMUSAGE_HOME").map(PathBuf::from);
    match root {
        Some(p)
            if p.is_absolute()
                && std::env::var_os("LLMUSAGE_SPEC97_MEASURE").as_deref()
                    == Some(std::ffi::OsStr::new("1")) =>
        {
            start_at(&p)
        }
        _ => Session(None),
    }
}
pub fn start_at(root: &Path) -> Session {
    if STREAM
        .set(Mutex::new(Buffer {
            data: Vec::with_capacity(LIMIT),
            lost: 0,
            sealed: false,
        }))
        .is_err()
    {
        return Session(None);
    }
    mark("process.main");
    Session(Some(root.join("spec97.tsv")))
}
impl Drop for Session {
    fn drop(&mut self) {
        let Some(path) = self.0.take() else { return };
        mark("process.exit");
        let mut b = STREAM
            .get()
            .unwrap()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        b.sealed = true;
        let Ok(file) = OpenOptions::new().write(true).create_new(true).open(path) else {
            return;
        };
        let mut writer = BufWriter::new(file);
        let mut hz = 0;
        unsafe {
            QueryPerformanceFrequency(&mut hz);
        }
        if writeln!(writer, "qpc\t{hz}\t{}\t{}", std::process::id(), b.lost).is_err() {
            return;
        }
        for e in &b.data {
            let [a, c, d, f] = e.values;
            if writeln!(
                writer,
                "{}\t{}\t{}\t{}\t{}\t{}\t{a}\t{c}\t{d}\t{f}",
                e.tick, e.tid, e.rid, e.frame, e.name, e.phase
            )
            .is_err()
            {
                return;
            }
        }
        let _ = writeln!(writer, "complete\t{}", b.data.len());
    }
}
