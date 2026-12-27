use anyhow::{Context, Result};
use std::{
    fs::{self, File, OpenOptions, TryLockError},
    path::Path,
};

/// Keeps the single-instance lock held for the lifetime of the event loop.
pub(crate) struct Guard {
    _file: File,
}

/// Returns `None` when another instance already owns the data directory.
pub(crate) fn acquire(dir: &Path) -> Result<Option<Guard>> {
    fs::create_dir_all(dir).context("数据目录不可用")?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("native-v1.lock"))
        .context("无法创建单实例锁文件")?;
    match file.try_lock() {
        Ok(()) => Ok(Some(Guard { _file: file })),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e).context("无法获取单实例锁"),
    }
}

pub(crate) fn focus_existing() {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        extern "system" {
            fn FindWindowW(class: *const u16, title: *const u16) -> *mut std::ffi::c_void;
            fn ShowWindow(window: *mut std::ffi::c_void, cmd: i32) -> i32;
            fn SetForegroundWindow(window: *mut std::ffi::c_void) -> i32;
        }
        const SW_RESTORE: i32 = 9;
        let title: Vec<u16> = "OKX AI Agent\0".encode_utf16().collect();
        let window = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
        if !window.is_null() {
            unsafe {
                ShowWindow(window, SW_RESTORE);
                SetForegroundWindow(window);
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        use std::process::{Command, Stdio};
        // Wayland/X11 lack a portable focus API; use the X11 tool when present.
        let _ = Command::new("wmctrl")
            .args(["-a", "OKX AI Agent"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_instance_is_rejected_until_the_first_exits() {
        let dir = std::env::temp_dir().join(format!(
            "okx-instance-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_micros()
        ));
        let first = acquire(&dir)
            .unwrap()
            .expect("first instance acquires lock");
        assert!(acquire(&dir).unwrap().is_none());
        drop(first);
        assert!(acquire(&dir).unwrap().is_some());
        fs::remove_dir_all(dir).unwrap();
    }
}
