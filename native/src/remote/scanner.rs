//! Camera access is opt-in. Only a locally decoded enrollment payload leaves the scanner.
use anyhow::{bail, Result};
use zeroize::Zeroizing;

pub struct Scanner;
impl Scanner {
    pub fn open() -> Result<Self> {
        platform::open()?;
        Ok(Self)
    }
    pub fn poll(&self) -> Result<Option<Zeroizing<String>>> {
        platform::poll()
    }
}
impl Drop for Scanner {
    fn drop(&mut self) {
        platform::close();
    }
}

#[cfg(any(target_os = "android", target_os = "ios"))]
fn failure(status: i32) -> anyhow::Error {
    anyhow::anyhow!(match status {
        1 => "已取消扫码",
        2 => "相机权限未开启，请在系统设置中允许相机访问，或使用数字码",
        _ => "无法使用相机，请使用数字码配对",
    })
}

#[cfg(target_os = "ios")]
mod platform {
    use super::*;
    extern "C" {
        fn okx_scan_begin();
        fn okx_scan_read(out: *mut u8, capacity: i32) -> i32;
        fn okx_scan_cancel();
    }
    // Slint and all three calls run on the main thread. Objective-C only copies
    // into this frame's buffer synchronously, never retaining its address.
    pub fn open() -> Result<()> {
        unsafe { okx_scan_begin() };
        Ok(())
    }
    pub fn close() {
        unsafe { okx_scan_cancel() }
    }
    pub fn poll() -> Result<Option<Zeroizing<String>>> {
        let mut buf = Zeroizing::new([0u8; 96]);
        let n = unsafe { okx_scan_read(buf.as_mut_ptr(), buf.len() as i32) };
        if n == 0 {
            return Ok(None);
        }
        if n < 0 {
            return Err(failure(-n));
        }
        if n as usize > buf.len() {
            bail!("二维码无效")
        }
        Ok(Some(Zeroizing::new(
            std::str::from_utf8(&buf[..n as usize])?.to_owned(),
        )))
    }
}
#[cfg(target_os = "android")]
mod platform {
    use super::*;
    use jni::{objects::JByteArray, JavaVM};

    pub(crate) fn protect_wallet(secure: bool) {
        let _ = call(if secure {
            "protectWallet"
        } else {
            "unprotectWallet"
        });
    }
    pub(crate) fn take_wallet_pause() -> bool {
        call("takeWalletPause").is_ok_and(|v| !v.is_empty())
    }

    pub(super) fn back() -> bool {
        call("takeBack").is_ok_and(|v| !v.is_empty())
    }
    fn call(method: &str) -> Result<Vec<u8>> {
        let ctx = ndk_context::android_context();
        // NativeActivity owns these handles for the lifetime of the Slint loop.
        let vm = unsafe { JavaVM::from_raw(ctx.vm().cast()) }?;
        let mut env = vm.attach_current_thread()?;
        let activity = crate::activity()?;
        let result: jni::errors::Result<Vec<u8>> = env.with_local_frame(8, |env| {
            if matches!(method, "takeBack" | "takeWalletPause") {
                return Ok(
                    if env
                        .call_method(activity.as_obj(), method, "()Z", &[])?
                        .z()?
                    {
                        vec![1]
                    } else {
                        vec![]
                    },
                );
            }
            if method != "readScanner" {
                env.call_method(activity.as_obj(), method, "()V", &[])?;
                return Ok(vec![]);
            }
            let data = env
                .call_method(activity.as_obj(), method, "()[B", &[])?
                .l()?;
            if data.is_null() {
                return Ok(vec![]);
            }
            env.convert_byte_array(JByteArray::from(data))
        });
        if result.is_err() {
            let _ = env.exception_clear();
        }
        result.map_err(|_| failure(3))
    }
    pub fn open() -> Result<()> {
        call("openScanner")?;
        Ok(())
    }
    pub fn close() {
        let _ = call("closeScanner");
    }
    pub fn poll() -> Result<Option<Zeroizing<String>>> {
        let f = Zeroizing::new(call("readScanner")?);
        if f.is_empty() {
            return Ok(None);
        }
        if f.len() < 4 {
            return Err(failure(i32::from(f[0])));
        }
        let w = u16::from_be_bytes([f[0], f[1]]) as usize;
        let h = u16::from_be_bytes([f[2], f[3]]) as usize;
        if w == 0 || h == 0 || w > 1920 || h > 1920 || f.len() != 4 + w * h {
            bail!("相机画面无效，请使用数字码")
        }
        let mut decoder = quircs::Quirc::default();
        for code in decoder.identify(w, h, &f[4..]).flatten() {
            if let Ok(data) = code.decode() {
                if data.payload.len() > 96 {
                    bail!("请扫描本应用的配对二维码")
                }
                return Ok(Some(Zeroizing::new(
                    String::from_utf8(data.payload).map_err(|_| anyhow::anyhow!("二维码无效"))?,
                )));
            }
        }
        Ok(None)
    }
}
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod platform {
    use super::*;
    pub fn open() -> Result<()> {
        bail!("请在手机端扫码，电脑端可使用数字码")
    }
    pub fn poll() -> Result<Option<Zeroizing<String>>> {
        Ok(None)
    }
    pub fn close() {}
}

#[cfg(target_os = "android")]
pub(crate) fn take_back() -> bool {
    platform::back()
}

#[cfg(target_os = "android")]
pub(crate) use platform::{protect_wallet, take_wallet_pause};
