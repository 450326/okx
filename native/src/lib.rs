mod ai;
pub mod book;
mod center;
mod chain;
mod chart;
pub mod derivatives;
mod desk;
#[cfg(any(test, all(target_os = "ios", target_abi = "sim")))]
mod duo_probe;
mod indicators;
mod input;
#[cfg(any(target_os = "windows", target_os = "linux"))]
mod instance;
pub mod language;
pub mod market;
pub mod news;
mod remote;
mod screener;
pub mod session;
pub mod store;
mod updates;
pub fn time_label(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0)
        .map(|v| {
            v.with_timezone(&chrono::Local)
                .format("%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}
slint::include_modules!();

// android-activity 0.6 registers the Application (not the Activity) with
// ndk-context. All UI actions belong to the current android_main invocation.
#[cfg(target_os = "android")]
thread_local! {
    static ACTIVITY: std::cell::RefCell<Option<jni::objects::GlobalRef>> = const { std::cell::RefCell::new(None) };
}
#[cfg(target_os = "android")]
fn activity() -> anyhow::Result<jni::objects::GlobalRef> {
    ACTIVITY
        .with_borrow(Clone::clone)
        .ok_or_else(|| anyhow::anyhow!("当前 Android 页面不可用"))
}
#[cfg(target_os = "android")]
fn log_error(message: &str) {
    use std::ffi::{c_char, CString};
    #[link(name = "log")]
    extern "C" {
        fn __android_log_print(prio: i32, tag: *const c_char, fmt: *const c_char, ...) -> i32;
    }
    if let (Ok(tag), Ok(fmt), Ok(msg)) = (
        CString::new("okx-native"),
        CString::new("%s"),
        CString::new(message),
    ) {
        // SAFETY: the strings stay alive for the duration of the log call.
        unsafe {
            __android_log_print(6, tag.as_ptr(), fmt.as_ptr(), msg.as_ptr());
        }
    }
}
#[cfg(target_os = "android")]
fn bind_activity(app: &slint::android::AndroidApp) -> jni::errors::Result<()> {
    // app owns the borrowed global handle. Keep a separate reference only for
    // the lifetime of this event loop, never across activity recreation.
    let vm = unsafe { jni::JavaVM::from_raw(ndk_context::android_context().vm().cast()) }?;
    let env = vm.attach_current_thread()?;
    let borrowed = unsafe { jni::objects::JObject::from_raw(app.activity_as_ptr().cast()) };
    ACTIVITY.set(Some(env.new_global_ref(&borrowed)?));
    Ok(())
}
#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(app: slint::android::AndroidApp) {
    let dir = app.internal_data_path();
    if let Err(error) = bind_activity(&app) {
        log_error(&format!("Android UI activity unavailable: {error}"));
        return;
    }
    if let Err(error) = slint::android::init(app) {
        log_error(&format!("Android platform init failed: {error}"));
        ACTIVITY.set(None);
        return;
    }
    if let Err(error) = run(dir) {
        log_error(&format!("UI exited with error: {error}"));
    }
    ACTIVITY.set(None);
}

pub fn run(dir: Option<std::path::PathBuf>) -> Result<(), slint::PlatformError> {
    use std::{cell::RefCell, rc::Rc};
    let home = match dir {
        Some(v) => Ok(v),
        None => store::data_dir(),
    };
    // Desktop can launch twice; mobile systems already run one app process.
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    let (lock, home) = match home {
        Ok(home) => match instance::acquire(&home) {
            Ok(Some(lock)) => (Some(lock), Ok(home)),
            Ok(None) => {
                instance::focus_existing();
                return Ok(());
            }
            Err(e) => (None, Err(e)),
        },
        Err(e) => (None, Err(e)),
    };
    let ui = MainWindow::new()?;
    ui.set_desktop(cfg!(any(target_os = "windows", target_os = "linux")));
    if ui.get_desktop() {
        ui.window().set_maximized(true);
    }
    input::setup(&ui);
    ui.global::<Locale>()
        .on_translate(|s, id| language::translate(&s, id).into());
    ui.set_license(include_str!("../ui/fonts/OFL.txt").into());
    let setup = || -> anyhow::Result<desk::Desk> {
        let dir = home?;
        desk::Desk::new(store::Store::open(&dir)?, &ui)
    };
    let state = match setup() {
        Ok(d) => Rc::new(RefCell::new(d)),
        Err(e) => {
            ui.set_status("本地数据库无法打开，请检查存储空间或恢复备份".into());
            ui.set_flash(e.to_string().into());
            return ui.run();
        }
    };
    let weak = ui.as_weak();
    let st = state.clone();
    ui.on_action(move |key, arg| {
        if let (Some(w), Ok(mut d)) = (weak.upgrade(), st.try_borrow_mut()) {
            #[cfg(target_os = "android")]
            if remote::scanner::take_suspend() {
                d.suspend_ui(&w);
                if key != "rc-cut" {
                    return;
                }
            }
            if let Err(e) = d.action(&w, &key, &arg) {
                d.note(&w, e);
            }
        }
    });
    let weak = ui.as_weak();
    let st = state.clone();
    ui.on_zoom(move |step| {
        if let Some(w) = weak.upgrade() {
            st.borrow_mut().adjust(&w, step, 0.);
        }
    });
    let weak = ui.as_weak();
    let st = state.clone();
    ui.on_pan(move |step| {
        if let Some(w) = weak.upgrade() {
            st.borrow_mut().adjust(&w, 0, step);
        }
    });
    #[cfg(all(target_os = "ios", target_abi = "sim"))]
    let duo =
        std::env::var_os("OKX_DUO_TEST_DIR").map(|dir| duo_probe::Probe::new(&ui, dir.into()));
    let timer = slint::Timer::default();
    let weak = ui.as_weak();
    timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_millis(350),
        move || {
            if let Some(w) = weak.upgrade() {
                #[cfg(all(target_os = "ios", target_abi = "sim"))]
                if let Some(probe) = &duo {
                    probe.sample(&w).expect("write Duo test frame");
                }
                #[cfg(target_os = "android")]
                if remote::scanner::take_suspend() {
                    w.invoke_suspend_wallet();
                } else if remote::scanner::take_back() {
                    w.invoke_navigate_back();
                }
                let mut d = state.borrow_mut();
                if let Err(e) = d.pump(&w) {
                    d.note(&w, e);
                }
            }
        },
    );
    let result = ui.run();
    drop(timer);
    drop(ui);
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    drop(lock);
    updates::relaunch_after_exit();
    result
}
