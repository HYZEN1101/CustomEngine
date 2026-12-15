use std::{
    fs::{self, File},
    io::Write,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

pub struct Logger {
    file: Option<File>,
    pub path: Option<PathBuf>,
}

impl Logger {
    /// Separate application state, never creates files in the legacy content directory.
    pub fn open() -> Self {
        let directory = if cfg!(windows) {
            std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
        } else {
            std::env::var_os("XDG_STATE_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        }
        .map(|path| path.join("CustomEngine").join("logs"));
        let path = directory.and_then(|dir| {
            fs::create_dir_all(&dir).ok()?;
            Some(dir.join("latest.log"))
        });
        let file = path.as_ref().and_then(|path| File::create(path).ok());
        if file.is_none() {
            eprintln!("Could not create engine log; continuing with console diagnostics.");
        }
        Self {
            path: if file.is_some() { path } else { None },
            file,
        }
    }

    pub fn info(&mut self, message: impl AsRef<str>) {
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let entry = format!("[{seconds}] {}", message.as_ref());
        eprintln!("{entry}");
        if let Some(file) = &mut self.file
            && writeln!(file, "{entry}")
                .and_then(|_| file.flush())
                .is_err()
        {
            self.file = None;
            self.path = None;
        }
    }
}

/// Private committed bytes and working set for this Windows process, not GPU usage.
#[derive(Debug, Clone, Copy)]
pub struct MemorySample {
    pub private_bytes: u64,
    pub working_set_bytes: u64,
}

#[cfg(windows)]
pub fn process_memory() -> Option<MemorySample> {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    // SAFETY: zero is valid for the C counters structure. We pass a writable
    // buffer of the exact EX size and our own process pseudo-handle; no external
    // handles are acquired and no pointers escape this call.
    unsafe {
        let mut counters: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let ok = GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast::<PROCESS_MEMORY_COUNTERS>(),
            counters.cb,
        );
        (ok != 0).then_some(MemorySample {
            private_bytes: counters.PrivateUsage as u64,
            working_set_bytes: counters.WorkingSetSize as u64,
        })
    }
}

#[cfg(not(windows))]
pub fn process_memory() -> Option<MemorySample> {
    None
}
