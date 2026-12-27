#[cfg(not(target_os = "android"))]
use anyhow::Context;
use anyhow::Result;
use std::path::Path;

#[cfg(windows)]
pub(super) fn apply(path: &Path) -> Result<&'static str> {
    use std::{os::windows::process::CommandExt, process::Command};
    let exe = std::env::current_exe()?;
    let dir = exe.parent().context("无法定位安装目录")?;
    anyhow::ensure!(
        exe.file_name() == Some(std::ffi::OsStr::new("okx-native.exe")),
        "请使用原始程序文件名后再更新"
    );
    // NSIS requires /D= to be the final, unquoted argument, even with spaces.
    let mut target = std::ffi::OsString::from("/D=");
    target.push(dir);
    Command::new(path)
        .arg("/S")
        .arg("/OKXUPDATE")
        .raw_arg(target)
        .current_dir(dir)
        .spawn()
        .context("无法启动安装程序，请检查安装权限")?;
    slint::quit_event_loop()?;
    Ok("正在安装更新")
}

#[cfg(target_os = "linux")]
static RELAUNCH: std::sync::Mutex<Option<(std::path::PathBuf, std::path::PathBuf)>> =
    std::sync::Mutex::new(None);

#[cfg(target_os = "linux")]
pub(super) fn apply(path: &Path) -> Result<&'static str> {
    let exe = std::env::current_exe()?;
    let backup = replace_linux(path, &exe)?;
    let mut pending = RELAUNCH.lock().unwrap_or_else(|e| e.into_inner());
    if let Err(err) = slint::quit_event_loop() {
        std::fs::rename(&backup, &exe).context("无法退出，旧版恢复失败")?;
        return Err(err.into());
    }
    *pending = Some((exe, backup));
    Ok("正在安装更新")
}

/// Starts the replacement only after the current process has closed its database
/// and instance lock, restoring the previous binary if it cannot start.
#[cfg(target_os = "linux")]
pub(super) fn relaunch_after_exit() {
    let pending = RELAUNCH.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some((exe, backup)) = pending {
        if let Err(e) = launch(&exe, &backup) {
            eprintln!("{e:#}");
        }
    }
}

#[cfg(target_os = "linux")]
fn launch(exe: &Path, backup: &Path) -> Result<()> {
    use std::process::Command;
    if let Err(e) = Command::new(exe).spawn() {
        std::fs::rename(backup, exe).context("新版启动失败，旧版恢复失败")?;
        return Err(anyhow::Error::new(e).context("新版启动失败，已恢复旧版"));
    }
    let _ = std::fs::remove_file(backup);
    Ok(())
}

#[cfg(target_os = "linux")]
fn replace_linux(path: &Path, exe: &Path) -> Result<std::path::PathBuf> {
    use std::{
        fs::{self, OpenOptions},
        io::Read,
        os::unix::fs::OpenOptionsExt,
        process::{Command, Stdio},
    };
    let dir = exe.parent().context("无法定位安装目录")?;
    let stage = dir.join(format!(".okx-new-{}", std::process::id()));
    let backup = dir.join(format!(".okx-old-{}", std::process::id()));
    let output = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o755)
        .open(&stage)
        .context("安装目录不可写，请移到有写入权限的目录")?;
    let result = (|| -> Result<()> {
        // Only stream the named executable into a new file, never extract archive paths.
        let status = Command::new("/usr/bin/tar")
            .args(["-xOJf"])
            .arg(path)
            .args(["--", "okx-native"])
            .env_remove("TAR_OPTIONS")
            .env_remove("XZ_OPT")
            .env_remove("XZ_DEFAULTS")
            .stdout(Stdio::from(output))
            .status()
            .context("无法解压更新，请安装 tar 和 xz")?;
        anyhow::ensure!(
            status.success() && fs::metadata(&stage)?.len() > 0,
            "无法解压更新，请安装 tar 和 xz"
        );
        let mut magic = [0u8; 4];
        fs::File::open(&stage)
            .and_then(|mut f| f.read_exact(&mut magic))
            .context("无法读取更新文件")?;
        anyhow::ensure!(&magic == b"\x7fELF", "更新文件无法执行，已保留旧版");
        fs::hard_link(exe, &backup)?;
        if let Err(e) = fs::rename(&stage, exe) {
            let _ = fs::remove_file(&backup);
            return Err(e.into());
        }
        Ok(())
    })();
    let _ = fs::remove_file(&stage);
    result.map(|()| backup)
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn linux_update_relaunches_after_exit_and_restores_on_failed_launch() {
    use std::{fs, os::unix::fs::PermissionsExt, process::Command};
    let root = std::env::temp_dir().join(format!(
        "okx-upgrade-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_micros()
    ));
    fs::create_dir(&root).unwrap();
    let app = root.join("installed");
    let next = root.join("okx-native");
    let archive = root.join("linux.tar.xz");
    let pack = || {
        assert!(Command::new("/usr/bin/tar")
            .current_dir(&root)
            .args(["-cJf", "linux.tar.xz", "okx-native"])
            .status()
            .unwrap()
            .success())
    };
    fs::write(&app, b"old").unwrap();
    fs::write(&next, b"invalid binary").unwrap();
    pack();
    assert!(replace_linux(&archive, &app).is_err());
    assert_eq!(fs::read(&app).unwrap(), b"old");
    fs::copy("/usr/bin/true", &next).unwrap();
    pack();
    let backup = replace_linux(&archive, &app).unwrap();
    assert_eq!(fs::read(&app).unwrap(), fs::read(&next).unwrap());
    assert_eq!(fs::read(&backup).unwrap(), b"old");
    // Launching is deferred until exit; a failed launch puts the old binary back.
    fs::set_permissions(&app, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(launch(&app, &backup).is_err());
    assert_eq!(fs::read(&app).unwrap(), b"old");
    fs::write(&app, fs::read(&next).unwrap()).unwrap();
    fs::set_permissions(&app, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(&backup, b"old").unwrap();
    launch(&app, &backup).unwrap();
    assert!(!backup.exists());
    fs::remove_dir_all(root).unwrap();
}

#[cfg(target_os = "android")]
pub(super) fn apply(path: &Path) -> Result<&'static str> {
    use jni::{
        objects::{JObject, JValue},
        JavaVM,
    };
    let ctx = ndk_context::android_context();
    let vm = unsafe { JavaVM::from_raw(ctx.vm().cast()) }?;
    let mut env = vm.attach_current_thread()?;
    let activity = crate::activity()?;
    let res: jni::errors::Result<i32> = env.with_local_frame(8, |env| {
        let s = env.new_string(path.to_string_lossy())?;
        env.call_method(
            activity.as_obj(),
            "installUpdate",
            "(Ljava/lang/String;)I",
            &[JValue::Object(&JObject::from(s))],
        )?
        .i()
    });
    if res.is_err() {
        let _ = env.exception_clear();
    }
    match res {
        Ok(0) => Ok("请在系统安装界面确认更新"),
        Ok(1) => Ok("请允许安装此来源的应用，再返回点安装"),
        Ok(2) => anyhow::bail!("签名不一致，无法覆盖安装。请保留原应用并备份数据"),
        _ => anyhow::bail!("无法启动安装程序，请检查安装权限"),
    }
}
#[cfg(target_os = "ios")]
pub(super) fn apply(path: &Path) -> Result<&'static str> {
    extern "C" {
        fn okx_share_update(path: *const std::os::raw::c_char) -> i32;
    }
    let path = std::ffi::CString::new(path.to_str().context("无法读取更新文件")?)?;
    anyhow::ensure!(
        unsafe { okx_share_update(path.as_ptr()) } == 1,
        "无法打开分享面板，请重试"
    );
    Ok("请保存 IPA 或交给自签工具完成安装")
}
#[cfg(not(any(windows, target_os = "linux", target_os = "android", target_os = "ios")))]
pub(super) fn apply(_: &Path) -> Result<&'static str> {
    anyhow::bail!("暂时没有适合此设备的安装包")
}
