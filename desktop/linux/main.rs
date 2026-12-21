#[path = "../src/backend.rs"]
mod backend;

use backend::Backend;
use std::{
    env,
    ffi::{c_char, c_int, c_void, CStr, CString},
    fs::{self, File},
    io,
    os::unix::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
};

extern "C" {
    fn okx_window(service: *mut c_void, dir: *const c_char, home: *const c_char,
                  probe: *const c_char, conflict: bool) -> c_int;
    fn okx_watch_parent(pid: u32) -> c_int;
    fn umask(mask: u32) -> u32;
}

fn stop_on_parent_exit(command: &mut Command) {
    let parent = std::process::id();
    // The hook uses only prctl/getppid after fork, before exec.
    unsafe {
        command.pre_exec(move || {
            if okx_watch_parent(parent) == 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        });
    }
}

// All calls come synchronously from the GTK main thread during okx_window.
// Only fixed state names cross back into JavaScript, never log or error text.
#[no_mangle]
unsafe extern "C" fn okx_command(service: *mut Backend, command: *const c_char) -> *const c_char {
    let backend = &mut *service;
    match CStr::from_ptr(command).to_bytes() {
        b"status" => (),
        b"tick" => {
            if !backend.poll() {
                return std::ptr::null();
            }
        }
        b"pause" => backend.pause(),
        b"start" => backend.start(),
        b"restart" => {
            backend.pause();
            backend.start();
        }
        _ => return std::ptr::null(),
    }
    match backend.state {
        "running" => c"running",
        "starting" => c"starting",
        "paused" => c"paused",
        "error" => {
            eprintln!("OKX Trading: {}", backend.message);
            c"error"
        }
        _ => c"stopped",
    }.as_ptr()
}

fn c_path(path: &Path) -> io::Result<CString> {
    Ok(CString::new(path.as_os_str().as_bytes())?)
}

fn run(home: &Path, test: bool, conflict: bool) -> Result<(), Box<dyn std::error::Error>> {
    fs::create_dir_all(home)?;
    let lock = File::options().create(true).write(true).truncate(false).open(home.join("app.lock"))?;
    lock.try_lock().map_err(|_| "OKX Trading is already running or the data directory is locked")?;
    let exe = env::current_exe()?;
    let dir = exe.parent().ok_or("Missing runtime directory")?;
    let mut service = Backend::new(dir.to_owned(), home.to_owned())?;
    let probe = CString::new(include_str!("../src/probe.js"))?;
    let result = unsafe {
        okx_window(std::ptr::from_mut(&mut service).cast(), c_path(dir)?.as_ptr(), c_path(home)?.as_ptr(),
                   if test { probe.as_ptr() } else { std::ptr::null() }, conflict)
    };
    if result != 0 {
        return Err("Linux desktop startup or verification failed".into());
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    unsafe { umask(0o077); }
    let conflict = env::args_os().any(|s| s == "--smoke-conflict");
    if conflict || env::args_os().any(|s| s == "--smoke-test") {
        let path = env::temp_dir().join(format!("okx-linux-smoke-{}", std::process::id()));
        fs::create_dir(&path)?;
        let result = run(&path, true, conflict);
        if result.is_err() {
            if let Ok(log) = fs::read_to_string(path.join("logs/backend.log")) {
                for line in log.lines().rev().take(10) { eprintln!("{line}"); }
            }
        }
        fs::remove_dir_all(&path)?;
        return result;
    }
    let root = env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute())
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")))
        .ok_or("HOME or XDG_DATA_HOME required")?;
    run(&root.join("okx-trading"), false, false)
}
