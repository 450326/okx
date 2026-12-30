//! Simulator-only handshake for ios/duo.sh. Never compiled into an installable IPA.
//! Use one running app for the whole sequence. Seed each field once, never on resize.
use crate::MainWindow;
use slint::ComponentHandle;
use std::{cell::Cell, fs, io, path::PathBuf};

pub(crate) struct Probe {
    dir: PathBuf,
    serial: Cell<u64>,
    trade: Cell<bool>,
}
impl Probe {
    pub fn new(ui: &MainWindow, dir: PathBuf) -> Self {
        ui.set_search("BTC".into());
        Self {
            dir,
            serial: Cell::new(0),
            trade: Cell::new(false),
        }
    }
    pub fn sample(&self, ui: &MainWindow) -> io::Result<()> {
        if !self.trade.get() && self.dir.join("trade").is_file() {
            self.trade.set(true);
            ui.invoke_action("page".into(), "1".into());
            ui.set_limit_order(true);
            ui.set_limit_price("12345".into());
            ui.set_quantity("0.125".into());
        }
        let serial = self.serial.get() + 1;
        self.serial.set(serial);
        let window = ui.window();
        let size = window.size().to_logical(window.scale_factor());
        #[cfg(all(target_os = "ios", target_abi = "sim"))]
        let back = {
            extern "C" {
                fn okx_probe_edge_back(complete: i32) -> i32;
            }
            // Only the simulator probe opens this inert overlay. Exercise a
            // cancelled and a completed edge pan without re-entering the draft.
            ui.set_show_sort(true);
            let short = unsafe { okx_probe_edge_back(0) } == 1 && ui.get_show_sort();
            let full = unsafe { okx_probe_edge_back(1) } == 1 && !ui.get_show_sort();
            ui.set_show_sort(false);
            short && full
        };
        #[cfg(not(all(target_os = "ios", target_abi = "sim")))]
        let back = false;
        let state = serde_json::json!({
            "edgeBack":back,
            "pid": std::process::id(),
            "serial": serial,
            "width":size.width, "height":size.height, "scale":window.scale_factor(),
            "wide":ui.get_wide(), "chart":ui.get_show_chart(),
            "panes": {
                "x":ui.get_pane_x(), "leftWidth":ui.get_left_col(),
                "rightOffset":ui.get_right_x(), "rightWidth":ui.get_right_col(),
            },
            "page":ui.get_page(), "local":ui.get_mode()==0,
            "searchPreserved":ui.get_search()=="BTC",
            "draftPreserved":ui.get_limit_order() && ui.get_quantity()=="0.125" && ui.get_limit_price()=="12345",
        });
        let temp = self.dir.join("frame.tmp");
        fs::write(&temp, state.to_string())?;
        fs::rename(temp, self.dir.join("frame.json"))
    }
}
