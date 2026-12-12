//! A sampling profile of the whole process for measuring frames (feature `profile`, not in a normal build: no perf
//! here, perf_event_paranoid is 2). `MINICE_FILES_PPROF=OUT` starts sampling `MINICE_FILES_PPROF_WAIT` seconds after
//! start (default 8), samples for `MINICE_FILES_PPROF_SECS` (default 6) at 1 kHz (SIGPROF), then writes folded
//! stacks to OUT ("root;...;leaf count" per line, the input of flamegraph tools and tools/fold-top.py).
use std::io::Write;
use std::time::Duration;

pub fn from_env() {
    let Some(out) = std::env::var_os("MINICE_FILES_PPROF") else { return };
    let secs = |k: &str, d: u64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
    let (wait, run) = (secs("MINICE_FILES_PPROF_WAIT", 8), secs("MINICE_FILES_PPROF_SECS", 6));
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(wait));
        let guard = match pprof::ProfilerGuardBuilder::default().frequency(1000).blocklist(&["libc", "libgcc", "pthread", "vdso"]).build() {
            Ok(g) => g,
            Err(e) => return eprintln!("minice-files: profile: {e}"),
        };
        std::thread::sleep(Duration::from_secs(run));
        let report = match guard.report().build() {
            Ok(r) => r,
            Err(e) => return eprintln!("minice-files: profile: {e}"),
        };
        let mut f = match std::fs::File::create(&out) {
            Ok(f) => std::io::BufWriter::new(f),
            Err(e) => return eprintln!("minice-files: profile: {e}"),
        };
        for (frames, count) in report.data.iter() {
            // frames.frames runs from the leaf to the root; each frame may hold inlined symbols, innermost first
            let names: Vec<String> = frames.frames.iter().rev().flat_map(|f| f.iter().rev().map(|s| s.name())).collect();
            let _ = writeln!(f, "{};{} {count}", frames.thread_name, names.join(";"));
        }
        let _ = f.flush();
        eprintln!("minice-files: profile written ({run} s)");
    });
}
