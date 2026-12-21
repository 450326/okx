use std::{
    fs::{self, OpenOptions},
    io::{self, BufRead, BufReader, Write},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};
#[cfg(windows)]
use std::os::windows::{io::AsRawHandle, process::CommandExt};
#[cfg(windows)]
use windows::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::{JobObjects::*, Threading::CREATE_NO_WINDOW},
};

pub struct Backend {
    pub home: PathBuf,
    dir: PathBuf,
    #[cfg(windows)]
    job: HANDLE,
    child: Option<Child>,
    ready: Option<Receiver<()>>,
    started: Instant,
    pub state: &'static str,
    pub message: String,
}

impl Backend {
    pub fn new(dir: PathBuf, home: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(home.join("logs"))?;
        // Closing the job on shell failure also stops the trading service.
        #[cfg(windows)]
        let job = unsafe { CreateJobObjectW(None, None)? };
        let mut this = Self {
            home,
            dir,
            #[cfg(windows)]
            job,
            child: None,
            ready: None,
            started: Instant::now(),
            state: "stopped",
            message: String::new(),
        };
        #[cfg(windows)]
        {
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            unsafe {
                SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                    std::mem::size_of_val(&info) as u32,
                )?;
            }
        }
        this.start();
        Ok(this)
    }

    fn spawn(&mut self) -> io::Result<()> {
        let mut log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.home.join("logs/backend.log"))?;
        let node = if cfg!(windows) { "node.exe" } else { "node" };
        let mut command = Command::new(self.dir.join(node));
        #[cfg(windows)]
        command.creation_flags(CREATE_NO_WINDOW.0);
        #[cfg(target_os = "linux")]
        crate::stop_on_parent_exit(&mut command);
        let mut child = command
            .arg(self.dir.join("backend.cjs"))
            .current_dir(&self.home)
            .env("OKX_DESKTOP_HOME", &self.home)
            .env("NO_COLOR", "1")
            .env_remove("NODE_OPTIONS")
            .env_remove("NODE_PATH")
            .env_remove("GH_TOKEN")
            .env_remove("GITHUB_TOKEN")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(log.try_clone()?)
            .spawn()?;
        #[cfg(windows)]
        if let Err(error) =
            unsafe { AssignProcessToJobObject(self.job, HANDLE(child.as_raw_handle())) }
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error.into());
        }
        let output = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if line == "OKX_DESKTOP_READY" {
                    let _ = tx.send(());
                } else {
                    let _ = writeln!(log, "{line}");
                }
            }
        });
        self.child = Some(child);
        self.ready = Some(rx);
        self.started = Instant::now();
        Ok(())
    }

    pub fn start(&mut self) {
        if self.child.is_some() {
            return;
        }
        self.message.clear();
        self.state = "starting";
        if let Err(error) = self.spawn() {
            self.state = "error";
            self.message = error.to_string();
        }
    }

    pub fn pause(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.ready = None;
        self.state = "paused";
        self.message.clear();
    }

    pub fn poll(&mut self) -> bool {
        let Some(child) = &mut self.child else {
            return false;
        };
        if !matches!(child.try_wait(), Ok(None)) {
            self.pause();
            self.state = "error";
            self.message = "服务已退出，请检查 3000 端口和后端日志。".into();
        } else if self.ready.as_ref().is_some_and(|rx| rx.try_recv().is_ok()) {
            self.ready = None;
            self.state = "running";
        } else if self.ready.is_some() && self.started.elapsed() > Duration::from_secs(30) {
            self.pause();
            self.state = "error";
            self.message = "启动超时，请查看后端日志。".into();
        } else {
            return false;
        }
        true
    }
}

impl Drop for Backend {
    fn drop(&mut self) {
        self.pause();
        #[cfg(windows)]
        unsafe {
            let _ = CloseHandle(self.job);
        }
    }
}
