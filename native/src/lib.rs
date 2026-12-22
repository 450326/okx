pub mod book;
pub mod market;
pub mod session;
pub mod store;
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

#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(app: slint::android::AndroidApp) {
    let dir = app.internal_data_path();
    slint::android::init(app).expect("Android platform");
    run(dir).expect("UI");
}

pub fn run(_dir: Option<std::path::PathBuf>) -> Result<(), slint::PlatformError> {
    MainWindow::new()?.run()
}
