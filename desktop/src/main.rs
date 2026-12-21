#![windows_subsystem = "windows"]
mod backend;
mod tray;
mod view;

use backend::Backend;
use std::{env, fs, path::PathBuf, time::Instant};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::*,
        System::{Com::*, LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
        UI::{HiDpi::*, Shell::ShellExecuteW, WindowsAndMessaging::*},
    },
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const CLASS: PCWSTR = w!("OKX.Trading.Rust");
const TRAY: u32 = WM_APP + 1;
const ACTION: u32 = WM_APP + 2;
static TASKBAR: std::sync::OnceLock<u32> = std::sync::OnceLock::new();

#[repr(usize)]
#[derive(Clone, Copy)]
enum Command {
    Show = 1,
    Menu,
    Hide,
    RestoreTray,
    Start,
    Pause,
    Restart,
    Status,
    Exit,
    Log,
    Updates,
    Resize,
    UiReady,
    Healthy,
    Verified,
    Failed,
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let cmd = match msg {
        WM_SIZE => Command::Resize,
        WM_CLOSE => Command::Hide,
        id if id != 0 && Some(&id) == TASKBAR.get() => Command::RestoreTray,
        WM_DESTROY => {
            PostQuitMessage(0);
            return LRESULT(0);
        }
        TRAY if l.0 as u32 == WM_LBUTTONUP => Command::Show,
        TRAY if l.0 as u32 == WM_RBUTTONUP => Command::Menu,
        _ => return DefWindowProcW(hwnd, msg, w, l),
    };
    let _ = PostMessageW(Some(hwnd), ACTION, WPARAM(cmd as usize), LPARAM(0));
    LRESULT(0)
}

unsafe fn show(hwnd: HWND) {
    let _ = ShowWindow(
        hwnd,
        if IsIconic(hwnd).as_bool() {
            SW_RESTORE
        } else {
            SW_SHOW
        },
    );
    let _ = SetForegroundWindow(hwnd);
}

unsafe fn run(home: PathBuf, smoke: bool) -> Result<()> {
    let start = Instant::now();
    if !smoke {
        // Keep this process-wide handle alive until Windows tears down the process.
        let _mutex = CreateMutexW(None, false, w!("Local\\OKX.Trading.Rust"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(hwnd) = FindWindowW(CLASS, None) {
                show(hwnd);
            }
            return Ok(());
        }
    }
    let dir = env::current_exe()?
        .parent()
        .ok_or("Missing application directory")?
        .to_owned();
    let mut backend = Backend::new(dir.clone(), home.clone())?;
    let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    let instance = GetModuleHandleW(None)?.into();
    let icon = tray::icon(include_bytes!("../assets/tray-running@2x.png"))?;
    let class = WNDCLASSW {
        lpszClassName: CLASS,
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        hIcon: icon,
        hCursor: LoadCursorW(None, IDC_ARROW)?,
        ..Default::default()
    };
    if RegisterClassW(&class) == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE::default(),
        CLASS,
        w!("OKX Trading"),
        WS_OVERLAPPEDWINDOW,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        1280,
        860,
        None,
        None,
        Some(instance),
        None,
    )?;
    let _ = TASKBAR.set(RegisterWindowMessageW(w!("TaskbarCreated")));
    let mut tray = if smoke {
        None
    } else {
        Some(tray::Tray::new(hwnd, icon)?)
    };
    let view = view::View::open(hwnd, &dir, &home)?;
    if !smoke {
        show(hwnd);
    }
    let mut ui_ms = None;
    let mut service_ms = None;
    let mut probing = false;
    let mut login_ms = None;
    let mut changed = true;
    let mut msg = MSG::default();
    loop {
        if changed {
            if let Some(ref mut tray) = tray {
                tray.update(backend.state);
            }
            view.status(&backend)?;
            if backend.state == "running" && service_ms.is_none() {
                service_ms = Some(start.elapsed().as_millis());
            }
            let interval = if backend.state == "starting" || smoke {
                50
            } else {
                1000
            };
            SetTimer(Some(hwnd), 1, interval, None);
            changed = false;
        }
        if smoke {
            if backend.state == "error" {
                return Err(backend.message.clone().into());
            }
            if start.elapsed().as_secs() > 30 {
                return Err("WebView2 startup timed out".into());
            }
            if !probing && ui_ms.is_some() && service_ms.is_some() {
                view.probe()?;
                probing = true;
            }
        }
        let read = GetMessageW(&mut msg, None, 0, 0).0;
        if read < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        if read == 0 {
            break;
        }
        if msg.hwnd == hwnd && msg.message == WM_TIMER && msg.wParam.0 == 1 {
            changed = backend.poll();
        } else if msg.hwnd == hwnd && msg.message == ACTION {
            let is = |action: Command| msg.wParam.0 == action as usize;
            if is(Command::Exit) {
                break;
            }
            if is(Command::Show) {
                show(hwnd);
            } else if is(Command::RestoreTray) {
                if let Some(ref tray) = tray {
                    tray.register();
                }
            } else if is(Command::Hide) {
                if tray.as_ref().is_some_and(|tray| tray.ensure_visible()) {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                } else if MessageBoxW(
                    Some(hwnd),
                    w!("托盘不可用，是否退出并停止后端？"),
                    w!("OKX Trading"),
                    MB_YESNO | MB_ICONWARNING,
                ) == IDYES
                {
                    break;
                }
            } else if is(Command::Menu) {
                if let Some(ref tray) = tray {
                    tray.menu(backend.state == "running")?;
                }
            } else if is(Command::Resize) {
                view.resize(hwnd)?;
            } else if is(Command::UiReady) {
                ui_ms = Some(start.elapsed().as_millis());
            } else if is(Command::Healthy) && smoke && probing {
                login_ms = Some(start.elapsed().as_millis());
            } else if is(Command::Failed) && smoke {
                return Err("Desktop health or backend controls failed".into());
            } else if is(Command::Verified) && smoke && login_ms.is_some() {
                fs::write(
                    home.join("startup.json"),
                    serde_json::json!({
                        "ui_ms":ui_ms, "service_detected_ms":service_ms,
                        "login_and_health_ms":login_ms, "pause_start_restart":true
                    })
                    .to_string(),
                )?;
                break;
            } else if is(Command::Log) || is(Command::Updates) {
                let path = if is(Command::Log) {
                    HSTRING::from(home.join("logs/backend.log").as_os_str())
                } else {
                    HSTRING::from("https://github.com/450326/okx/releases/latest")
                };
                ShellExecuteW(Some(hwnd), w!("open"), &path, None, None, SW_SHOWNORMAL);
            } else if is(Command::Status) {
                view.status(&backend)?;
            } else if is(Command::Pause) || is(Command::Start) || is(Command::Restart) {
                if !is(Command::Start) {
                    backend.pause();
                }
                if !is(Command::Pause) {
                    backend.start();
                }
                changed = true;
            }
        } else {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    drop(view);
    drop(tray);
    DestroyWindow(hwnd)?;
    CoUninitialize();
    Ok(())
}

fn main() {
    let smoke = env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--smoke-test"));
    let home = if smoke {
        let path = env::temp_dir().join(format!("okx-smoke-{}", std::process::id()));
        if fs::create_dir(&path).is_err() {
            std::process::exit(2);
        }
        path
    } else {
        PathBuf::from(env::var_os("APPDATA").expect("APPDATA")).join("OKX Trading")
    };
    if let Err(error) = unsafe { run(home.clone(), smoke) } {
        if smoke {
            let _ = fs::write(home.join("error.txt"), error.to_string());
        } else {
            let text = format!("启动失败，请检查 WebView2 运行时和应用文件。\n{error}");
            unsafe {
                MessageBoxW(None, &HSTRING::from(text), w!("OKX Trading"), MB_ICONERROR);
            }
        }
        std::process::exit(1);
    }
}
