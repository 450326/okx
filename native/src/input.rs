use crate::{Editing, MainWindow};
use slint::ComponentHandle;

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

pub fn setup(ui: &MainWindow) {
    let keyboard = ui.global::<Editing>();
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
                "quantity" => ui.set_quantity(value.into()),
                "gear" => ui.set_gear(value.into()),
                "tp" => ui.set_tp(value.into()),
                "sl" => ui.set_sl(value.into()),
                "limit-price" => ui.set_limit_price(value.into()),
                "amount" => ui.set_amount(value.into()),
                "edit-tp" => ui.set_edit_tp(value.into()),
                "edit-sl" => ui.set_edit_sl(value.into()),
                _ => {}
            },
            "cancel" => (),
            k => {
                edit(&mut value, k, field == "gear");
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
    use super::edit;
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
