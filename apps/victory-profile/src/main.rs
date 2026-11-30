//! A sampling CPU profiler for a running `victory.exe`, from another process.
//!
//! ```text
//! victory-profile [--pid N] [--seconds 20] [--every-ms 5] [--symbols DIR] [--out FILE]
//! ```
//!
//! Every few milliseconds it finds the target's threads that used CPU since
//! the last look, and for each one: suspends it, reads its registers, walks
//! its stack with DbgHelp (reading the target's memory), resumes it. Nothing
//! is injected into the target and it allocates nothing there; a thread is
//! held for the length of one stack walk.
//!
//! The report: per thread (by name), its share of the samples; then the
//! functions most often on top of a stack ("self") and on a stack at all
//! ("total"), overall and for the busiest thread groups; then the commonest
//! stacks. Functions of `victory.exe` are named from its PDB (`--symbols`
//! adds a folder to look in, for a build whose PDB has since been replaced);
//! the title's code, which has no symbols, shows as `module+offset`.
//!
//! Suspending threads of a running game makes it hitch while the profiler
//! runs: sample for 10 to 30 seconds while the slow scene is on screen.

#[cfg(not(windows))]
fn main() {
    eprintln!("victory-profile runs on Windows only");
}

#[cfg(windows)]
fn main() {
    if let Err(e) = win::main() {
        eprintln!("victory-profile: {e}");
        std::process::exit(1);
    }
}

#[cfg(windows)]
mod win {
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::fmt::Write as _;
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddrModeFlat, CONTEXT, CONTEXT_FULL_AMD64, GetThreadContext, STACKFRAME64, SYMBOL_INFOW,
        SYMOPT_DEFERRED_LOADS, SYMOPT_UNDNAME, StackWalk64, SymCleanup, SymFromAddrW,
        SymFunctionTableAccess64, SymGetModuleBase64, SymInitializeW, SymRefreshModuleList, SymSetOptions,
    };
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
        TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows_sys::Win32::System::SystemInformation::IMAGE_FILE_MACHINE_AMD64;
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcessId, GetThreadDescription, GetThreadTimes, OpenProcess, OpenThread,
        PROCESS_QUERY_INFORMATION, PROCESS_VM_READ, ResumeThread, SuspendThread, THREAD_GET_CONTEXT,
        THREAD_QUERY_INFORMATION, THREAD_QUERY_LIMITED_INFORMATION, THREAD_SUSPEND_RESUME,
    };

    /// Frames kept per stack.
    const DEPTH: usize = 48;
    /// Rows per table.
    const ROWS: usize = 40;

    /// `CONTEXT` with the 16-byte alignment `GetThreadContext` needs.
    #[repr(C, align(16))]
    struct Context(CONTEXT);

    struct Options {
        pid: Option<u32>,
        seconds: u64,
        every_ms: u64,
        symbols: Option<String>,
        out: Option<String>,
    }

    fn options() -> Result<Options, String> {
        let mut o = Options { pid: None, seconds: 20, every_ms: 5, symbols: None, out: None };
        let mut args = std::env::args().skip(1);
        while let Some(a) = args.next() {
            let mut value = || args.next().ok_or_else(|| format!("{a} needs a value"));
            match a.as_str() {
                "--pid" => o.pid = Some(value()?.parse().map_err(|e| format!("--pid: {e}"))?),
                "--seconds" => o.seconds = value()?.parse().map_err(|e| format!("--seconds: {e}"))?,
                "--every-ms" => o.every_ms = value()?.parse().map_err(|e| format!("--every-ms: {e}"))?,
                "--symbols" => o.symbols = Some(value()?),
                "--out" => o.out = Some(value()?),
                "-h" | "--help" => {
                    println!("victory-profile [--pid N] [--seconds 20] [--every-ms 5] [--symbols DIR] [--out FILE]");
                    std::process::exit(0);
                }
                other => return Err(format!("unknown argument {other}")),
            }
        }
        Ok(o)
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// The first process named `victory.exe` that is not this one.
    fn find_victory() -> Option<u32> {
        // SAFETY: snapshot walk with a sized entry.
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return None;
            }
            let mut e: PROCESSENTRY32W = std::mem::zeroed();
            e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
            let me = GetCurrentProcessId();
            let mut found = None;
            let mut ok = Process32FirstW(snap, &mut e) != 0;
            while ok {
                let end = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                let name = String::from_utf16_lossy(&e.szExeFile[..end]);
                if name.eq_ignore_ascii_case("victory.exe") && e.th32ProcessID != me {
                    found = Some(e.th32ProcessID);
                    break;
                }
                ok = Process32NextW(snap, &mut e) != 0;
            }
            CloseHandle(snap);
            found
        }
    }

    fn thread_ids(pid: u32) -> Vec<u32> {
        let mut ids = Vec::new();
        // SAFETY: snapshot walk with a sized entry.
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
            if snap == INVALID_HANDLE_VALUE {
                return ids;
            }
            let mut e: THREADENTRY32 = std::mem::zeroed();
            e.dwSize = size_of::<THREADENTRY32>() as u32;
            let mut ok = Thread32First(snap, &mut e) != 0;
            while ok {
                if e.th32OwnerProcessID == pid {
                    ids.push(e.th32ThreadID);
                }
                ok = Thread32Next(snap, &mut e) != 0;
            }
            CloseHandle(snap);
        }
        ids
    }

    struct Thread {
        handle: HANDLE,
        name: String,
        cpu: u64,
        samples: u64,
    }

    fn thread_name(h: HANDLE) -> String {
        // SAFETY: the description is ours to free with LocalFree.
        unsafe {
            let mut p: *mut u16 = std::ptr::null_mut();
            if GetThreadDescription(h, &mut p) >= 0 && !p.is_null() {
                let mut n = 0;
                while *p.add(n) != 0 {
                    n += 1;
                }
                let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
                windows_sys::Win32::Foundation::LocalFree(p.cast());
                return s;
            }
        }
        String::new()
    }

    fn cpu_time(h: HANDLE) -> u64 {
        let ft = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
        // SAFETY: four out-parameters.
        unsafe {
            let (mut c, mut e, mut k, mut u) = std::mem::zeroed::<(FILETIME, FILETIME, FILETIME, FILETIME)>();
            if GetThreadTimes(h, &mut c, &mut e, &mut k, &mut u) == 0 {
                return 0;
            }
            ft(k) + ft(u)
        }
    }

    /// Group name for a thread: its name without a trailing number
    /// (`victory-list-3` -> `victory-list-#`), or `(unnamed: title)`.
    fn group(name: &str) -> String {
        if name.is_empty() {
            return "(unnamed: title or driver)".into();
        }
        let t = name.trim_end_matches(|c: char| c.is_ascii_digit());
        if t.len() < name.len() { format!("{t}#") } else { name.to_owned() }
    }

    /// One stack of a suspended thread, innermost first.
    fn walk(process: HANDLE, thread: HANDLE, out: &mut Vec<u64>) -> bool {
        out.clear();
        // SAFETY: the thread is suspended; DbgHelp reads the target's memory.
        unsafe {
            let mut ctx: Context = std::mem::zeroed();
            ctx.0.ContextFlags = CONTEXT_FULL_AMD64;
            if GetThreadContext(thread, &mut ctx.0) == 0 {
                return false;
            }
            let mut f = STACKFRAME64::default();
            f.AddrPC.Offset = ctx.0.Rip;
            f.AddrPC.Mode = AddrModeFlat;
            f.AddrFrame.Offset = ctx.0.Rbp;
            f.AddrFrame.Mode = AddrModeFlat;
            f.AddrStack.Offset = ctx.0.Rsp;
            f.AddrStack.Mode = AddrModeFlat;
            for _ in 0..DEPTH {
                let ok = StackWalk64(
                    u32::from(IMAGE_FILE_MACHINE_AMD64),
                    process,
                    thread,
                    &mut f,
                    (&raw mut ctx.0).cast::<c_void>(),
                    None,
                    Some(SymFunctionTableAccess64),
                    Some(SymGetModuleBase64),
                    None,
                );
                if ok == 0 || f.AddrPC.Offset == 0 {
                    break;
                }
                out.push(f.AddrPC.Offset);
            }
        }
        !out.is_empty()
    }

    struct Symbols {
        process: HANDLE,
        names: HashMap<u64, String>,
        modules: HashMap<u64, String>,
    }

    impl Symbols {
        /// A function's name for `pc`: `module!function` or `module+0xoffset`.
        fn name(&mut self, pc: u64) -> String {
            if let Some(n) = self.names.get(&pc) {
                return n.clone();
            }
            // SAFETY: SYMBOL_INFOW followed by room for the name.
            let n = unsafe {
                #[repr(C, align(8))]
                struct Buf([u8; size_of::<SYMBOL_INFOW>() + 512 * 2]);
                let mut buf: Buf = std::mem::zeroed();
                let info = buf.0.as_mut_ptr().cast::<SYMBOL_INFOW>();
                (*info).SizeOfStruct = size_of::<SYMBOL_INFOW>() as u32;
                (*info).MaxNameLen = 511;
                let mut disp = 0u64;
                let base = SymGetModuleBase64(self.process, pc);
                let module = self.module(base);
                if SymFromAddrW(self.process, pc, &mut disp, info) != 0 && disp < 1 << 20 {
                    let len = (*info).NameLen.min(511) as usize;
                    let name = std::slice::from_raw_parts((&raw const (*info).Name).cast::<u16>(), len);
                    format!("{module}!{}", tidy(&String::from_utf16_lossy(name)))
                } else if base != 0 {
                    format!("{module}+{:#x}", pc - base)
                } else {
                    format!("{pc:#x}")
                }
            };
            self.names.insert(pc, n.clone());
            n
        }

        fn module(&mut self, base: u64) -> String {
            if base == 0 {
                return "?".into();
            }
            if let Some(m) = self.modules.get(&base) {
                return m.clone();
            }
            // SAFETY: module info into a sized struct.
            let name = unsafe {
                use windows_sys::Win32::System::Diagnostics::Debug::{IMAGEHLP_MODULEW64, SymGetModuleInfoW64};
                let mut m: IMAGEHLP_MODULEW64 = std::mem::zeroed();
                m.SizeOfStruct = size_of::<IMAGEHLP_MODULEW64>() as u32;
                if SymGetModuleInfoW64(self.process, base, &mut m) != 0 {
                    let end = m.ModuleName.iter().position(|&c| c == 0).unwrap_or(m.ModuleName.len());
                    String::from_utf16_lossy(&m.ModuleName[..end])
                } else {
                    format!("{base:#x}")
                }
            };
            self.modules.insert(base, name.clone());
            name
        }
    }

    /// Shortens Rust symbol names: drops the hash suffix and generic noise.
    fn tidy(s: &str) -> String {
        let s = match s.rfind("::h") {
            Some(i) if s[i + 3..].len() == 16 && s[i + 3..].chars().all(|c| c.is_ascii_hexdigit()) => &s[..i],
            _ => s,
        };
        s.replace("victory_gpu::", "gpu::").replace("victory_hle::", "hle::").replace("victory_loader::", "loader::")
    }

    pub fn main() -> Result<(), String> {
        let o = options()?;
        let pid = o.pid.or_else(find_victory).ok_or("no running victory.exe (pass --pid)")?;
        // SAFETY: plain handle opening; closed at the end.
        let process = unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid) };
        if process.is_null() {
            return Err(format!("cannot open process {pid}: {}", std::io::Error::last_os_error()));
        }
        // Symbols: the exe's folder and the PDB path it names, plus `--symbols`.
        let search = o.symbols.clone().unwrap_or_default();
        // SAFETY: DbgHelp on the target process, from this one thread only.
        unsafe {
            SymSetOptions(SYMOPT_UNDNAME | SYMOPT_DEFERRED_LOADS);
            let s = wide(&search);
            if SymInitializeW(process, if search.is_empty() { std::ptr::null() } else { s.as_ptr() }, 1) == 0 {
                return Err(format!("SymInitialize: {}", std::io::Error::last_os_error()));
            }
        }
        eprintln!("profiling victory.exe pid {pid} for {} s, a look every {} ms ...", o.seconds, o.every_ms);

        let mut threads: HashMap<u32, Thread> = HashMap::new();
        let mut stacks: HashMap<Vec<u64>, (u64, String)> = HashMap::new();
        let mut stack = Vec::with_capacity(DEPTH);
        let (mut looks, mut samples, mut held_us) = (0u64, 0u64, 0u128);
        let start = Instant::now();
        let end = start + Duration::from_secs(o.seconds);
        let mut last_refresh = Instant::now() - Duration::from_secs(10);
        while Instant::now() < end {
            if last_refresh.elapsed() >= Duration::from_secs(2) {
                for id in thread_ids(pid) {
                    threads.entry(id).or_insert_with(|| {
                        // SAFETY: plain handle opening.
                        let h = unsafe {
                            OpenThread(
                                THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION | THREAD_QUERY_LIMITED_INFORMATION,
                                0,
                                id,
                            )
                        };
                        let cpu = if h.is_null() { 0 } else { cpu_time(h) };
                        Thread { handle: h, name: if h.is_null() { String::new() } else { thread_name(h) }, cpu, samples: 0 }
                    });
                }
                // SAFETY: refresh DbgHelp's module list (late DLLs).
                unsafe { SymRefreshModuleList(process) };
                last_refresh = Instant::now();
            }
            looks += 1;
            for t in threads.values_mut() {
                if t.handle.is_null() {
                    continue;
                }
                let now = cpu_time(t.handle);
                let ran = now > t.cpu;
                t.cpu = now;
                if !ran {
                    continue;
                }
                let held = Instant::now();
                // SAFETY: suspend, walk, resume; the resume always follows.
                let walked = unsafe {
                    if SuspendThread(t.handle) == u32::MAX {
                        continue;
                    }
                    let w = walk(process, t.handle, &mut stack);
                    ResumeThread(t.handle);
                    w
                };
                held_us += held.elapsed().as_micros();
                if walked {
                    t.samples += 1;
                    samples += 1;
                    let e = stacks.entry(stack.clone()).or_insert((0, group(&t.name)));
                    e.0 += 1;
                }
            }
            std::thread::sleep(Duration::from_millis(o.every_ms));
        }
        let secs = start.elapsed().as_secs_f64();

        // Name everything.
        let mut sym = Symbols { process, names: HashMap::new(), modules: HashMap::new() };
        let mut by_thread: HashMap<String, u64> = HashMap::new();
        for t in threads.values() {
            *by_thread.entry(group(&t.name)).or_default() += t.samples;
        }
        let mut self_all: HashMap<String, u64> = HashMap::new();
        let mut total_all: HashMap<String, u64> = HashMap::new();
        let mut self_by: HashMap<String, HashMap<String, u64>> = HashMap::new();
        let mut total_by: HashMap<String, HashMap<String, u64>> = HashMap::new();
        let mut named_stacks: Vec<(u64, String, Vec<String>)> = Vec::new();
        for (pcs, (n, g)) in &stacks {
            let names: Vec<String> = pcs.iter().map(|&pc| sym.name(pc)).collect();
            if let Some(top) = names.first() {
                *self_all.entry(top.clone()).or_default() += n;
                *self_by.entry(g.clone()).or_default().entry(top.clone()).or_default() += n;
            }
            let mut seen = std::collections::HashSet::new();
            for f in &names {
                if seen.insert(f) {
                    *total_all.entry(f.clone()).or_default() += n;
                    *total_by.entry(g.clone()).or_default().entry(f.clone()).or_default() += n;
                }
            }
            named_stacks.push((*n, g.clone(), names));
        }

        let pct = |n: u64| 100.0 * n as f64 / samples.max(1) as f64;
        let table = |r: &mut String, title: &str, m: &HashMap<String, u64>, of: u64| {
            let _ = writeln!(r, "\n== {title} ==");
            let mut v: Vec<_> = m.iter().collect();
            v.sort_unstable_by(|a, b| b.1.cmp(a.1));
            for (name, n) in v.into_iter().take(ROWS) {
                let _ = writeln!(r, "{:>6.1}%  {:>6}  {name}", 100.0 * *n as f64 / of.max(1) as f64, n);
            }
        };
        let mut r = String::new();
        let _ = writeln!(
            r,
            "victory-profile: pid {pid}, {secs:.1} s, {looks} looks, {samples} samples of running threads, \
             threads held {:.1} ms in all",
            held_us as f64 / 1000.0
        );
        let _ = writeln!(r, "(a sample: one look at a thread that used CPU since the look before; % of all samples)");
        table(&mut r, "samples by thread group", &by_thread, samples);
        table(&mut r, "self: functions on top of the stack, all threads", &self_all, samples);
        table(&mut r, "total: functions anywhere on the stack, all threads", &total_all, samples);
        let mut groups: Vec<_> = by_thread.iter().collect();
        groups.sort_unstable_by(|a, b| b.1.cmp(a.1));
        for (g, n) in groups.into_iter().take(6) {
            if *n == 0 {
                continue;
            }
            if let Some(m) = self_by.get(g) {
                table(&mut r, &format!("self in {g} ({:.1}% of samples)", pct(*n)), m, *n);
            }
            if let Some(m) = total_by.get(g) {
                table(&mut r, &format!("total in {g}"), m, *n);
            }
        }
        named_stacks.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        let _ = writeln!(r, "\n== commonest stacks (innermost first, 14 frames) ==");
        for (n, g, names) in named_stacks.iter().take(25) {
            let _ = writeln!(r, "\n{:.1}%  {n}  [{g}]", pct(*n));
            for f in names.iter().take(14) {
                let _ = writeln!(r, "    {f}");
            }
        }
        // SAFETY: our handles.
        unsafe {
            SymCleanup(process);
            for t in threads.values() {
                if !t.handle.is_null() {
                    CloseHandle(t.handle);
                }
            }
            CloseHandle(process);
        }
        match &o.out {
            Some(path) => {
                std::fs::write(path, &r).map_err(|e| format!("{path}: {e}"))?;
                eprintln!("report written to {path}");
            }
            None => print!("{r}"),
        }
        Ok(())
    }
}
