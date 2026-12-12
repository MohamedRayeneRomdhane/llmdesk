use alacritty_terminal::term::TermMode;
use egui::{Key, Modifiers};

/// Encodes a key press as terminal input. Returns `None` for keys that arrive as text instead.
pub fn encode(key: Key, mods: Modifiers, mode: TermMode) -> Option<Vec<u8>> {
    // xterm modifier parameter: 1 + shift + 2*alt + 4*ctrl.
    let modifier = 1 + mods.shift as u8 + 2 * mods.alt as u8 + 4 * mods.ctrl as u8;

    let cursor = |c: char| {
        if modifier > 1 {
            format!("\x1b[1;{modifier}{c}")
        } else if mode.contains(TermMode::APP_CURSOR) {
            format!("\x1bO{c}")
        } else {
            format!("\x1b[{c}")
        }
    };
    let tilde = |n: u8| if modifier > 1 { format!("\x1b[{n};{modifier}~") } else { format!("\x1b[{n}~") };
    let fkey = |c: char| if modifier > 1 { format!("\x1b[1;{modifier}{c}") } else { format!("\x1bO{c}") };

    let seq = match key {
        // Agent prompts read Esc+Enter as "new line", which plain terminals cannot express.
        Key::Enter if mods.shift || mods.alt => "\x1b\r".into(),
        Key::Enter => "\r".into(),
        Key::Tab if mods.shift => "\x1b[Z".into(),
        Key::Tab => "\t".into(),
        Key::Escape => "\x1b".into(),
        Key::Backspace if mods.ctrl => "\x17".into(),
        Key::Backspace if mods.alt => "\x1b\x7f".into(),
        Key::Backspace => "\x7f".into(),
        Key::ArrowUp => cursor('A'),
        Key::ArrowDown => cursor('B'),
        Key::ArrowRight => cursor('C'),
        Key::ArrowLeft => cursor('D'),
        Key::Home => cursor('H'),
        Key::End => cursor('F'),
        Key::Insert => tilde(2),
        Key::Delete => tilde(3),
        Key::PageUp => tilde(5),
        Key::PageDown => tilde(6),
        Key::F1 => fkey('P'),
        Key::F2 => fkey('Q'),
        Key::F3 => fkey('R'),
        Key::F4 => fkey('S'),
        Key::F5 => tilde(15),
        Key::F6 => tilde(17),
        Key::F7 => tilde(18),
        Key::F8 => tilde(19),
        Key::F9 => tilde(20),
        Key::F10 => tilde(21),
        Key::F11 => tilde(23),
        Key::F12 => tilde(24),
        // Ctrl+Alt is AltGr on many layouts, so it must fall through and arrive as text.
        _ if mods.ctrl && !mods.alt => return control(key).map(|b| vec![b]),
        _ if mods.alt && !mods.ctrl => {
            let c = printable(key)?;
            let c = if mods.shift { c.to_ascii_uppercase() } else { c };
            format!("\x1b{c}")
        }
        _ => return None,
    };
    Some(seq.into_bytes())
}

/// True when `encode` already sent this text as an Alt combination.
pub fn text_is_handled(mods: Modifiers) -> bool {
    mods.alt && !mods.ctrl
}

fn control(key: Key) -> Option<u8> {
    match key {
        Key::Space => Some(0),
        Key::OpenBracket => Some(0x1b),
        Key::Backslash => Some(0x1c),
        Key::CloseBracket => Some(0x1d),
        Key::Minus => Some(0x1f),
        _ => {
            let c = printable(key)?;
            c.is_ascii_lowercase().then(|| c as u8 - b'a' + 1)
        }
    }
}

fn printable(key: Key) -> Option<char> {
    let mut chars = key.symbol_or_name().chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_graphic() => Some(c.to_ascii_lowercase()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enc(key: Key, mods: Modifiers) -> Option<Vec<u8>> {
        encode(key, mods, TermMode::NONE)
    }

    #[test]
    fn control_letters() {
        assert_eq!(enc(Key::A, Modifiers::CTRL), Some(vec![1]));
        assert_eq!(enc(Key::R, Modifiers::CTRL), Some(vec![18]));
    }

    #[test]
    fn altgr_is_left_to_text_events() {
        assert_eq!(enc(Key::E, Modifiers::CTRL | Modifiers::ALT), None);
        assert!(!text_is_handled(Modifiers::CTRL | Modifiers::ALT));
    }

    #[test]
    fn plain_letters_are_left_to_text_events() {
        assert_eq!(enc(Key::A, Modifiers::NONE), None);
    }

    #[test]
    fn arrows_follow_cursor_mode() {
        assert_eq!(enc(Key::ArrowUp, Modifiers::NONE).unwrap(), b"\x1b[A");
        assert_eq!(encode(Key::ArrowUp, Modifiers::NONE, TermMode::APP_CURSOR).unwrap(), b"\x1bOA");
        assert_eq!(enc(Key::ArrowLeft, Modifiers::CTRL).unwrap(), b"\x1b[1;5D");
    }

    #[test]
    fn shift_enter_inserts_a_new_line() {
        assert_eq!(enc(Key::Enter, Modifiers::SHIFT).unwrap(), b"\x1b\r");
    }
}
