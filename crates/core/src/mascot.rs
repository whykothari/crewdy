//! The letter mascot of each bot: the first letter of its name, in one of 16 colors.

use crate::state::Bot;
use crewdy_protocol::Mascot;

/// The names are file names in frontend/src/brand/mascot. The hex values are from the mascot manifest.
pub const COLORS: [(&str, &str); 16] = [
    ("charcoal", "#322F2B"),
    ("moss", "#51592C"),
    ("terracotta", "#C05025"),
    ("lilac", "#B499CC"),
    ("oat", "#DEC19E"),
    ("espresso", "#574338"),
    ("slate", "#50667C"),
    ("cobalt", "#4767BC"),
    ("ice-blue", "#9BBFD7"),
    ("deep-teal", "#327871"),
    ("sage", "#8AA88B"),
    ("ochre", "#C69C46"),
    ("peach", "#E7A58E"),
    ("rose", "#BB7888"),
    ("berry", "#934862"),
    ("plum", "#765A91"),
];
/// The set has no digits or symbols.
const OTHER_LETTER: char = 'W';

/// The person's color, or one that comes from the bot's ID, so new bots look different at once.
pub fn of(bot: &Bot) -> Mascot {
    let hash = bot.id.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3));
    let own = COLORS[((hash >> 32) % COLORS.len() as u64) as usize];
    let (color, hex) = COLORS.into_iter().find(|(name, _)| bot.color.as_deref() == Some(*name)).unwrap_or(own);
    let first = bot.name.chars().next().map(|c| c.to_ascii_uppercase()).filter(char::is_ascii_uppercase);
    Mascot { letter: first.unwrap_or(OTHER_LETTER).into(), color: color.into(), hex: hex.into() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn a_rename_changes_the_letter_and_keeps_the_color() {
        let mut bot = Bot::new("bot-1a", "Rex", "stub");
        let first = of(&bot);
        assert_eq!(first.letter, "R");
        bot.name = "nova".into();
        assert_eq!((of(&bot).letter.as_str(), of(&bot).color), ("N", first.color));
        bot.color = Some("plum".into());
        assert_eq!(of(&bot).hex, "#765A91");
        bot.name = "7up".into();
        assert_eq!(of(&bot).letter, "W");
    }

    #[test]
    fn each_mascot_has_its_image() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../frontend/src/brand/mascot");
        for letter in 'A'..='Z' {
            for (color, _) in COLORS {
                assert!(folder.join(format!("{letter}/{color}.webp")).exists(), "{letter} {color}");
            }
        }
    }
}
