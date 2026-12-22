pub mod book;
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
