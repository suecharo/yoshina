//! macOS の key の値を、`yoshina-core` の key に直す。

use yoshina_core::key::{Key, KeyEvent, Modifiers};

// NSEvent の keyCode の値。
const KEY_RETURN: u16 = 0x24;
const KEY_TAB: u16 = 0x30;
const KEY_SPACE: u16 = 0x31;
const KEY_DELETE: u16 = 0x33;
const KEY_ESCAPE: u16 = 0x35;
const KEY_KEYPAD_ENTER: u16 = 0x4C;
const KEY_LEFT_ARROW: u16 = 0x7B;
const KEY_RIGHT_ARROW: u16 = 0x7C;
const KEY_DOWN_ARROW: u16 = 0x7D;
const KEY_UP_ARROW: u16 = 0x7E;

// NSEvent の modifierFlags の値。
const FLAG_SHIFT: u32 = 1 << 17;
const FLAG_CONTROL: u32 = 1 << 18;
const FLAG_OPTION: u32 = 1 << 19;
const FLAG_COMMAND: u32 = 1 << 20;

/// macOS の key の値を、`yoshina-core` の key に直す。
///
/// `key_code` は NSEvent の keyCode、`text` は NSEvent の characters、`modifiers` は NSEvent の modifierFlags である。
pub fn key_event(key_code: u16, text: &str, modifiers: u32) -> KeyEvent {
    let key = match key_code {
        KEY_RETURN | KEY_KEYPAD_ENTER => Key::Enter,
        KEY_SPACE => Key::Space,
        KEY_TAB => Key::Tab,
        KEY_DELETE => Key::Backspace,
        KEY_ESCAPE => Key::Escape,
        KEY_LEFT_ARROW => Key::Left,
        KEY_RIGHT_ARROW => Key::Right,
        KEY_UP_ARROW => Key::Up,
        KEY_DOWN_ARROW => Key::Down,
        _ => {
            let mut chars = text.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) if c.is_ascii_graphic() => Key::Char(c),
                _ => Key::Other,
            }
        }
    };
    KeyEvent {
        key,
        modifiers: Modifiers {
            shift: modifiers & FLAG_SHIFT != 0,
            control: modifiers & FLAG_CONTROL != 0,
            option: modifiers & FLAG_OPTION != 0,
            command: modifiers & FLAG_COMMAND != 0,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    // NSEvent の keyCode の値。US 配列の key である。
    const KEY_A: u16 = 0x00;
    const KEY_1: u16 = 0x12;
    const KEY_FORWARD_DELETE: u16 = 0x75;
    const KEY_KEYPAD_1: u16 = 0x53;

    // 矢印の key に macOS が付ける modifierFlags の値（numericPad と function）。
    const FLAG_ARROW: u32 = (1 << 21) | (1 << 23);
    const FLAG_CAPS_LOCK: u32 = 1 << 16;

    fn plain(key: Key) -> KeyEvent {
        KeyEvent::plain(key)
    }

    #[test]
    fn key_event_special_keys_are_found_by_key_code() {
        assert_eq!(key_event(KEY_RETURN, "\r", 0), plain(Key::Enter));
        assert_eq!(
            key_event(KEY_KEYPAD_ENTER, "\u{3}", 1 << 21),
            plain(Key::Enter)
        );
        assert_eq!(key_event(KEY_SPACE, " ", 0), plain(Key::Space));
        assert_eq!(key_event(KEY_TAB, "\t", 0), plain(Key::Tab));
        // shift を押しながら打った tab は、別の制御文字として届く。
        let back_tab = key_event(KEY_TAB, "\u{19}", FLAG_SHIFT);
        assert_eq!(back_tab.key, Key::Tab);
        assert!(back_tab.modifiers.shift);
        assert_eq!(key_event(KEY_DELETE, "\u{7f}", 0), plain(Key::Backspace));
        assert_eq!(key_event(KEY_ESCAPE, "\u{1b}", 0), plain(Key::Escape));
        assert_eq!(
            key_event(KEY_LEFT_ARROW, "\u{f702}", FLAG_ARROW),
            plain(Key::Left)
        );
        assert_eq!(
            key_event(KEY_RIGHT_ARROW, "\u{f703}", FLAG_ARROW),
            plain(Key::Right)
        );
        assert_eq!(
            key_event(KEY_UP_ARROW, "\u{f700}", FLAG_ARROW),
            plain(Key::Up)
        );
        assert_eq!(
            key_event(KEY_DOWN_ARROW, "\u{f701}", FLAG_ARROW),
            plain(Key::Down)
        );
    }

    #[test]
    fn key_event_printable_ascii_becomes_a_character() {
        assert_eq!(key_event(KEY_A, "a", 0), plain(Key::Char('a')));
        assert_eq!(key_event(KEY_1, "1", 0), plain(Key::Char('1')));
        assert_eq!(key_event(KEY_KEYPAD_1, "1", 1 << 21), plain(Key::Char('1')));
        let shifted = key_event(KEY_A, "A", FLAG_SHIFT);
        assert_eq!(shifted.key, Key::Char('A'));
        assert!(shifted.modifiers.shift);
        assert_eq!(key_event(KEY_1, "!", FLAG_SHIFT).key, Key::Char('!'));
        // caps lock では、大文字の文字だけが届く。
        assert_eq!(key_event(KEY_A, "A", FLAG_CAPS_LOCK), plain(Key::Char('A')));
    }

    #[test]
    fn key_event_other_keys_are_other() {
        assert_eq!(
            key_event(KEY_FORWARD_DELETE, "\u{f728}", 1 << 23),
            plain(Key::Other)
        );
        assert_eq!(key_event(KEY_A, "", 0), plain(Key::Other));
        assert_eq!(key_event(KEY_A, "ab", 0), plain(Key::Other));
        assert_eq!(key_event(KEY_A, "å", FLAG_OPTION).key, Key::Other);
        assert_eq!(key_event(KEY_A, "あ", 0), plain(Key::Other));
        // ctrl を押しながら打った英字は、制御文字として届く。
        assert_eq!(key_event(KEY_A, "\u{1}", FLAG_CONTROL).key, Key::Other);
    }

    #[test]
    fn key_event_modifier_flags_are_read_one_by_one() {
        let none = key_event(KEY_A, "a", FLAG_CAPS_LOCK | FLAG_ARROW).modifiers;
        assert_eq!(none, Modifiers::default());
        let all = key_event(
            KEY_A,
            "a",
            FLAG_SHIFT | FLAG_CONTROL | FLAG_OPTION | FLAG_COMMAND,
        );
        assert_eq!(
            all.modifiers,
            Modifiers {
                shift: true,
                control: true,
                option: true,
                command: true,
            }
        );
        assert!(key_event(KEY_A, "a", FLAG_COMMAND).modifiers.command);
        assert!(!key_event(KEY_A, "a", FLAG_COMMAND).modifiers.shift);
    }

    proptest! {
        #[test]
        fn key_event_character_is_always_printable_ascii(
            key_code in any::<u16>(), text in "\\PC{0,3}", modifiers in any::<u32>()
        ) {
            if let Key::Char(c) = key_event(key_code, &text, modifiers).key {
                prop_assert!(c.is_ascii_graphic());
                prop_assert_eq!(text, c.to_string());
            }
        }
    }
}
