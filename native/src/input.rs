use crate::{Editing, MainWindow};
use slint::ComponentHandle;

fn position_error(value: &str, limit: &str, margin: bool) -> String {
    if value.trim().is_empty() {
        return String::new();
    }
    let size = match crate::book::number(value) {
        Ok(size) => size,
        Err(e) => return e.to_string(),
    };
    if rust_decimal::Decimal::from_str_exact(limit).is_ok_and(|available| size <= available) {
        String::new()
    } else if margin {
        "保证金金额超出可用范围".into()
    } else {
        "超出可平数量".into()
    }
}

fn edit(text: &mut String, key: &str, integer: bool) {
    match key {
        "clear" => text.clear(),
        "delete" => {
            text.pop();
        }
        "." if integer && !text.is_empty() && text.len() <= 2 => text.push_str("00"),
        "." if !integer && !text.contains('.') => {
            if text.is_empty() {
                text.push('0');
            }
            text.push('.');
        }
        digit if digit.len() == 1 && digit.as_bytes()[0].is_ascii_digit() => {
            if text == "0" {
                text.clear();
            }
            if text.len() < if integer { 4 } else { 22 } {
                text.push_str(digit);
            }
        }
        _ => {}
    }
}

#[cfg(target_os = "ios")]
fn install_edge_back(ui: &MainWindow) {
    thread_local! {
        static WINDOW: std::cell::RefCell<Option<slint::Weak<MainWindow>>> = const { std::cell::RefCell::new(None) };
    }
    extern "C" fn back(navigate: i32) {
        WINDOW.with(|window| {
            if let Some(ui) = window.borrow().as_ref().and_then(|w| w.upgrade()) {
                if navigate != 0 {
                    ui.invoke_navigate_back();
                } else {
                    ui.invoke_suspend_wallet();
                }
            }
        });
    }
    extern "C" {
        fn okx_install_back(handler: extern "C" fn(i32));
    }
    WINDOW.with(|w| *w.borrow_mut() = Some(ui.as_weak()));
    // UIKit delivers gesture callbacks on the Slint UI thread.
    unsafe { okx_install_back(back) };
}

pub fn setup(ui: &MainWindow) {
    ui.on_check_position_input(|value, limit, margin| {
        position_error(&value, &limit, margin).into()
    });
    #[cfg(target_os = "ios")]
    install_edge_back(ui);
    #[cfg(target_os = "android")]
    ui.on_wallet_privacy(crate::remote::scanner::protect_wallet);
    let keyboard = ui.global::<Editing>();
    keyboard.on_pop(|s| {
        let mut text = s.to_string();
        text.pop();
        text.into()
    });
    keyboard.set_use_pad(cfg!(any(target_os = "ios", target_os = "android")));
    let w = ui.as_weak();
    keyboard.on_number(move |field, value| {
        if let Some(ui) = w.upgrade() {
            ui.set_pad_target(field);
            ui.set_draft(value);
        }
    });
    let w = ui.as_weak();
    ui.on_pad_key(move |key| {
        let Some(ui) = w.upgrade() else { return };
        let mut value = ui.get_draft().to_string();
        let field = ui.get_pad_target();
        match key.as_str() {
            "done" => match field.as_str() {
                "listed-qty" => ui.set_listed_qty(value.into()),
                "chain-amount" => ui.set_chain_amount(value.into()),
                "share-amount" => ui.set_share_amount(value.into()),
                "paper-amount" => ui.set_paper_amount(value.into()),
                "watch-price" => ui.set_watch_price(value.into()),
                "tool-amount" => ui.set_tool_amount(value.into()),
                "tool-entry" => ui.set_tool_entry(value.into()),
                "tool-exit" => ui.set_tool_exit(value.into()),
                "tool-gear" => ui.set_tool_gear(value.into()),
                "quantity" => ui.set_quantity(value.into()),
                "gear" => ui.set_gear(value.into()),
                "tp" => ui.set_tp(value.into()),
                "sl" => ui.set_sl(value.into()),
                "limit-price" => ui.set_limit_price(value.into()),
                "ai-quantity" => ui.set_ai_quantity(value.into()),
                "ai-tp" => ui.set_ai_tp(value.into()),
                "ai-sl" => ui.set_ai_sl(value.into()),
                "ai-gear" => ui.set_ai_gear(value.into()),
                "ai-limit" => ui.set_ai_limit(value.into()),
                "ai-interval" => ui.set_ai_interval(value.into()),
                "amount" => ui.set_amount(value.into()),
                "edit-tp" => ui.set_edit_tp(value.into()),
                "edit-sl" => ui.set_edit_sl(value.into()),
                _ => {}
            },
            "cancel" => (),
            k => {
                edit(
                    &mut value,
                    k,
                    matches!(
                        field.as_str(),
                        "gear" | "tool-gear" | "ai-gear" | "ai-limit" | "ai-interval"
                    ),
                );
                ui.set_draft(value.into());
                return;
            }
        }
        ui.set_pad_target("".into());
        ui.set_draft("".into());
    });
}

#[cfg(test)]
mod tests {
    use super::{edit, position_error};
    #[test]
    fn position_field_checks_the_exact_quantity_or_usdt_balance() {
        assert_eq!(
            position_error("0.000000000001", "0.000000000001", false),
            ""
        );
        assert_eq!(position_error("0.21", "0.2", false), "超出可平数量");
        assert_eq!(position_error("9.1", "9", true), "保证金金额超出可用范围");
        assert!(!position_error("1", "", true).is_empty());
        assert!(!position_error("-1", "100", false).is_empty());
    }
    #[test]
    fn pad_keeps_one_decimal_separator_and_integer_leverage() {
        let mut s = String::new();
        for key in [".", "0", "1", ".", "2", "delete"] {
            edit(&mut s, key, false);
        }
        assert_eq!(s, "0.01");
        for key in ["clear", "2", "0", ".", "7"] {
            edit(&mut s, key, true);
        }
        assert_eq!(s, "2000");
    }
}
