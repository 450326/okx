use crate::{Command, Result, ACTION};
use std::{path::Path, sync::mpsc};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    core::{w, Interface, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::*,
        UI::WindowsAndMessaging::{GetClientRect, PostMessageW},
    },
};

pub struct View {
    controller: ICoreWebView2Controller,
    web: ICoreWebView2,
}

fn trusted(uri: PWSTR) -> bool {
    CoTaskMemPWSTR::from(uri)
        .to_string()
        .starts_with("https://okx.localhost/")
}

impl View {
    pub unsafe fn open(hwnd: HWND, dir: &Path, home: &Path) -> Result<Self> {
        let profile = HSTRING::from(home.join("WebView2").as_os_str());
        let (tx, rx) = mpsc::channel();
        CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| {
                CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &profile, None, &handler)
                    .map_err(Into::into)
            }),
            Box::new(move |result, environment| {
                result?;
                tx.send(environment).map_err(|_| E_FAIL)?;
                Ok(())
            }),
        )?;
        let env = rx.recv()?.ok_or("WebView2 environment unavailable")?;
        let (tx, rx) = mpsc::channel();
        CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| {
                env.CreateCoreWebView2Controller(hwnd, &handler)
                    .map_err(Into::into)
            }),
            Box::new(move |result, controller| {
                result?;
                tx.send(controller).map_err(|_| E_FAIL)?;
                Ok(())
            }),
        )?;
        let controller = rx.recv()?.ok_or("WebView2 controller unavailable")?;
        let web = controller.CoreWebView2()?;
        web.Settings()?.SetAreDevToolsEnabled(false)?;
        web.Settings()?.SetAreDefaultContextMenusEnabled(false)?;
        web.cast::<ICoreWebView2_3>()?
            .SetVirtualHostNameToFolderMapping(
                w!("okx.localhost"),
                &HSTRING::from(dir.join("frontend").as_os_str()),
                COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY,
            )?;
        let mut token = 0;
        web.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    let mut uri = PWSTR::null();
                    args.Uri(&mut uri)?;
                    if !trusted(uri) {
                        args.SetCancel(true)?;
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;
        web.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    args.SetHandled(true)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        web.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else {
                    return Ok(());
                };
                let mut source = PWSTR::null();
                args.Source(&mut source)?;
                if !trusted(source) {
                    return Ok(());
                }
                let mut text = PWSTR::null();
                args.TryGetWebMessageAsString(&mut text)?;
                let command = match CoTaskMemPWSTR::from(text).to_string().as_str() {
                    "status" => Command::Status,
                    "start" => Command::Start,
                    "pause" => Command::Pause,
                    "restart" => Command::Restart,
                    "ui-ready" => Command::UiReady,
                    "healthy" => Command::Healthy,
                    "verified" => Command::Verified,
                    "failed" => Command::Failed,
                    _ => return Ok(()),
                };
                PostMessageW(Some(hwnd), ACTION, WPARAM(command as usize), LPARAM(0))?;
                Ok(())
            })),
            &mut token,
        )?;
        let view = Self { controller, web };
        view.resize(hwnd)?;
        view.controller.SetIsVisible(true)?;
        view.web.Navigate(w!("https://okx.localhost/index.html"))?;
        Ok(view)
    }

    pub unsafe fn resize(&self, hwnd: HWND) -> Result<()> {
        let mut rect = RECT::default();
        GetClientRect(hwnd, &mut rect)?;
        self.controller.SetBounds(rect)?;
        Ok(())
    }

    pub unsafe fn status(&self, backend: &crate::Backend) -> Result<()> {
        let data = serde_json::json!({"state":backend.state,"message":backend.message,"port":3000});
        self.web
            .PostWebMessageAsJson(&HSTRING::from(data.to_string()))?;
        Ok(())
    }

    pub unsafe fn probe(&self) -> Result<()> {
        self.web
            .ExecuteScript(&HSTRING::from(include_str!("probe.js")), None)?;
        Ok(())
    }
}

impl Drop for View {
    fn drop(&mut self) {
        unsafe {
            let _ = self.controller.Close();
        }
    }
}
