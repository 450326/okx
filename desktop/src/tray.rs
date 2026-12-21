use crate::{Command, Result, ACTION, TRAY};
use windows::{
    core::{w, HSTRING},
    Win32::{
        Foundation::*,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};

pub unsafe fn icon(bytes: &[u8]) -> Result<HICON> {
    Ok(CreateIconFromResourceEx(
        bytes,
        true,
        0x30000,
        32,
        32,
        LR_DEFAULTCOLOR,
    )?)
}

pub struct Tray {
    data: NOTIFYICONDATAW,
    running: HICON,
    paused: HICON,
    error: HICON,
}

impl Tray {
    pub unsafe fn new(hwnd: HWND, running: HICON) -> Result<Self> {
        let tray = Self {
            data: NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: 1,
                uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
                uCallbackMessage: TRAY,
                hIcon: running,
                ..Default::default()
            },
            running,
            paused: icon(include_bytes!("../assets/tray-paused@2x.png"))?,
            error: icon(include_bytes!("../assets/tray-error@2x.png"))?,
        };
        tray.register();
        Ok(tray)
    }

    pub unsafe fn register(&self) -> bool {
        Shell_NotifyIconW(NIM_ADD, &self.data).as_bool()
    }
    pub unsafe fn ensure_visible(&self) -> bool {
        Shell_NotifyIconW(NIM_MODIFY, &self.data).as_bool() || self.register()
    }

    pub unsafe fn update(&mut self, state: &str) {
        let (icon, label) = match state {
            "running" => (self.running, "运行中"),
            "starting" => (self.paused, "启动中"),
            "paused" => (self.paused, "已暂停"),
            _ => (self.error, "启动失败"),
        };
        self.data.hIcon = icon;
        self.data.szTip.fill(0);
        for (slot, c) in self
            .data
            .szTip
            .iter_mut()
            .zip(format!("OKX Trading · {label}").encode_utf16())
        {
            *slot = c;
        }
        self.ensure_visible();
    }

    pub unsafe fn menu(&self, running: bool) -> Result<()> {
        let hwnd = self.data.hWnd;
        let menu = CreatePopupMenu()?;
        let mut point = POINT::default();
        GetCursorPos(&mut point)?;
        AppendMenuW(menu, MF_STRING, Command::Show as usize, w!("显示主窗口"))?;
        if running {
            AppendMenuW(menu, MF_STRING, Command::Pause as usize, w!("暂停后端"))?;
        } else {
            AppendMenuW(menu, MF_STRING, Command::Start as usize, w!("启动后端"))?;
        }
        AppendMenuW(menu, MF_STRING, Command::Restart as usize, w!("重启后端"))?;
        AppendMenuW(menu, MF_STRING, Command::Log as usize, w!("打开后端日志"))?;
        AppendMenuW(
            menu,
            MF_STRING,
            Command::Updates as usize,
            &HSTRING::from(format!("查看新版（当前 v{}）", env!("CARGO_PKG_VERSION"))),
        )?;
        AppendMenuW(menu, MF_SEPARATOR, 0, None)?;
        AppendMenuW(menu, MF_STRING, Command::Exit as usize, w!("退出"))?;
        let _ = SetForegroundWindow(hwnd);
        let id = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            None,
            hwnd,
            None,
        );
        DestroyMenu(menu)?;
        if id.0 != 0 {
            PostMessageW(Some(hwnd), ACTION, WPARAM(id.0 as usize), LPARAM(0))?;
        }
        Ok(())
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data);
            let _ = DestroyIcon(self.paused);
            let _ = DestroyIcon(self.error);
        }
    }
}
