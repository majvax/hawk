//! Keyboard layouts, as text in XKB's format: reading the desktop's, and
//! writing one that has just the characters to type.

use std::fmt::Write;

/// XKB's keycodes are the kernel's and this.
const OFFSET: u16 = 8;

/// For a desktop that says no layout of its own: whatever its XKB_DEFAULT_*
/// or its defaults say.
pub const DEFAULT: &str = "xkb_keymap {
xkb_keycodes { include \"evdev+aliases(qwerty)\" };
xkb_types { include \"complete\" };
xkb_compatibility { include \"complete\" };
xkb_symbols { include \"pc+us+inet(evdev)\" };
};
";

/// Keys that type on any keyboard. Programs that look at the key as well as
/// at what it types see nothing special in these.
const TYPING: [std::ops::RangeInclusive<u16>; 4] = [2..=11, 16..=25, 30..=38, 44..=50];

/// A layout made of the characters typed so far. It only changes for one it
/// doesn't have: programs read each new layout from the start.
#[derive(Default)]
pub struct Typist {
    characters: Vec<char>,
}

impl Typist {
    fn keys() -> impl Iterator<Item = u16> {
        TYPING.into_iter().flatten()
    }

    /// The new layout, if typing these needs one.
    pub fn learn(&mut self, text: &str) -> Option<String> {
        let mut new: Vec<char> = Vec::new();
        for character in text.chars() {
            if !self.characters.contains(&character) && !new.contains(&character) {
                new.push(character);
            }
        }
        if new.is_empty() {
            return None;
        }
        if self.characters.len() + new.len() > Self::keys().count() {
            self.characters.clear();
            new = text.chars().fold(Vec::new(), |mut all, character| {
                if !all.contains(&character) {
                    all.push(character);
                }
                all
            });
        }
        self.characters.append(&mut new);
        Some(self.layout())
    }

    pub fn key(&self, character: char) -> Option<u16> {
        Self::keys().nth(self.characters.iter().position(|known| *known == character)?)
    }

    fn layout(&self) -> String {
        let (mut codes, mut symbols) = (String::new(), String::new());
        for (key, character) in Self::keys().zip(&self.characters) {
            let _ = writeln!(codes, "<K{key}> = {};", key + OFFSET);
            let _ = writeln!(symbols, "key <K{key}> {{ [ U{:04X} ] }};", u32::from(*character));
        }
        format!(
            "xkb_keymap {{
xkb_keycodes \"hawk\" {{ minimum = 8; maximum = 255;
{codes}}};
xkb_types \"hawk\" {{ include \"complete\" }};
xkb_compatibility \"hawk\" {{ include \"complete\" }};
xkb_symbols \"hawk\" {{
{symbols}}};
}};
"
        )
    }
}

/// XKB's name for a character of ASCII.
fn symbol(character: char) -> Option<String> {
    const NAMES: [(char, &str); 33] = [
        (' ', "space"),
        ('!', "exclam"),
        ('"', "quotedbl"),
        ('#', "numbersign"),
        ('$', "dollar"),
        ('%', "percent"),
        ('&', "ampersand"),
        ('\'', "apostrophe"),
        ('(', "parenleft"),
        (')', "parenright"),
        ('*', "asterisk"),
        ('+', "plus"),
        (',', "comma"),
        ('-', "minus"),
        ('.', "period"),
        ('/', "slash"),
        (':', "colon"),
        (';', "semicolon"),
        ('<', "less"),
        ('=', "equal"),
        ('>', "greater"),
        ('?', "question"),
        ('@', "at"),
        ('[', "bracketleft"),
        ('\\', "backslash"),
        (']', "bracketright"),
        ('^', "asciicircum"),
        ('_', "underscore"),
        ('`', "grave"),
        ('{', "braceleft"),
        ('|', "bar"),
        ('}', "braceright"),
        ('~', "asciitilde"),
    ];
    if character.is_ascii_alphanumeric() {
        return Some(character.to_string());
    }
    NAMES.iter().find(|(known, _)| *known == character).map(|(_, name)| (*name).to_owned())
}

/// What a key types in the layout's first group: alone, then with Shift and
/// so on.
fn typed(definition: &str) -> Vec<&str> {
    let mut rest = definition;
    while let Some(start) = rest.find('[') {
        let Some(length) = rest[start..].find(']') else { break };
        let (inside, after) = (&rest[start + 1..start + length], &rest[start + length + 1..]);
        // `symbols[Group1]= [ a, A ]`: the first pair is only an index.
        if !after.trim_start().starts_with('=') {
            return inside.split(',').map(str::trim).collect();
        }
        rest = after;
    }
    Vec::new()
}

/// Each key of a layout, by name, and what it types.
fn definitions(layout: &str) -> impl Iterator<Item = (&str, Vec<&str>)> {
    layout.split("key <").skip(1).filter_map(|key| {
        let (name, rest) = key.split_once('>')?;
        let definition = rest.trim_start().strip_prefix('{')?;
        Some((name, typed(definition.split_once('}')?.0)))
    })
}

/// The key that types `character` in this layout, and whether with Shift.
pub fn find(layout: &str, character: char) -> Option<(u16, bool)> {
    let wanted = symbol(character)?;
    let (name, level) = definitions(layout)
        .filter_map(|(name, types)| Some((name, types.iter().take(2).position(|typed| *typed == wanted)?)))
        .min_by_key(|(_, level)| *level)?;
    // The keycodes come first, before anything else that names a key.
    let code = layout.split_once(&format!("<{name}>"))?.1.trim_start().strip_prefix('=')?.split_once(';')?.0.trim();
    Some((code.parse::<u16>().ok()?.checked_sub(OFFSET)?, level == 1))
}

/// Whether the right Alt key is AltGr in this layout.
pub fn has_alt_gr(layout: &str) -> bool {
    definitions(layout).any(|(name, types)| name == "RALT" && types.first() == Some(&"ISO_Level3_Shift"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parts of what a French desktop says.
    const FRENCH: &str = "xkb_keymap {
xkb_keycodes \"(unnamed)\" {
	minimum = 8;
	<AE01>               = 10;
	<AD01>               = 24;
	<AC01>               = 38;
	<RALT>               = 108;
	alias <AC12>         = <BKSL>;
};
xkb_symbols \"pc_fr\" {
	name[1]=\"French\";
	key <AE01>               {	[       ampersand,               1,     onesuperior ] };
	key <AD01>               {
		type= \"FOUR_LEVEL_SEMIALPHABETIC\",
		symbols[1]= [               a,               A,              ae ]
	};
	key <AC01>               {
		symbols[Group1]= [ q, Q ]
	};
	key <RALT>               {
		type= \"ONE_LEVEL\",
		symbols[1]= [ ISO_Level3_Shift ]
	};
	modifier_map Mod5 { <RALT> };
};
};";

    #[test]
    fn finds_the_key_of_a_character() {
        assert_eq!(find(FRENCH, 'a'), Some((16, false)));
        assert_eq!(find(FRENCH, 'Q'), Some((30, true)));
        assert_eq!(find(FRENCH, '&'), Some((2, false)));
        assert_eq!(find(FRENCH, '1'), Some((2, true)));
        assert_eq!(find(FRENCH, 'z'), None);
        assert_eq!(find(FRENCH, 'é'), None);
        assert!(has_alt_gr(FRENCH));
        assert!(!has_alt_gr(DEFAULT));
    }

    #[test]
    fn a_layout_only_changes_for_a_new_character() {
        let mut typist = Typist::default();
        let layout = typist.learn("né🙂n").unwrap();
        assert!(layout.contains("<K2> = 10;") && layout.contains("key <K4> { [ U1F642 ] };"));
        assert_eq!((typist.key('n'), typist.key('é'), typist.key('🙂'), typist.key('x')), (Some(2), Some(3), Some(4), None));
        assert_eq!(typist.learn("én"), None);
        // Too many for one keyboard: it starts over.
        for start in (0..3).map(|line| 0x3b1 + line * 12) {
            let text: String = (start..start + 12).filter_map(char::from_u32).collect();
            typist.learn(&text).unwrap();
            assert!(text.chars().all(|character| typist.key(character).is_some()));
        }
        assert_eq!(typist.key('n'), None);
    }
}
