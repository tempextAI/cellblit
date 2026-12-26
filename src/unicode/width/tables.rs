use super::{UnicodeWidthChar, is_combining_mark};

pub(super) const fn is_regional_indicator(character: char) -> bool {
    matches!(character, '\u{1F1E6}'..='\u{1F1FF}')
}

pub(super) const fn is_devanagari_consonant(character: char) -> bool {
    matches!(character, '\u{0915}'..='\u{0939}' | '\u{0958}'..='\u{095F}')
}

/// The five skin-tone modifiers (Emoji_Modifier).
pub(super) const fn is_emoji_modifier(character: char) -> bool {
    matches!(character, '\u{1F3FB}'..='\u{1F3FF}')
}

pub(super) fn is_emoji_modifier_base(character: char) -> bool {
    let index = EMOJI_MODIFIER_BASE.partition_point(|&(_, end)| end < character);
    EMOJI_MODIFIER_BASE
        .get(index)
        .is_some_and(|&(start, _)| start <= character)
}

/// Unicode 17 Emoji_Modifier_Base ranges from `emoji-data.txt`, merged where
/// adjacent. No dependency exposes this property. Sorted for binary search.
pub(super) const EMOJI_MODIFIER_BASE: [(char, char); 40] = [
    ('\u{261D}', '\u{261D}'),
    ('\u{26F9}', '\u{26F9}'),
    ('\u{270A}', '\u{270D}'),
    ('\u{1F385}', '\u{1F385}'),
    ('\u{1F3C2}', '\u{1F3C4}'),
    ('\u{1F3C7}', '\u{1F3C7}'),
    ('\u{1F3CA}', '\u{1F3CC}'),
    ('\u{1F442}', '\u{1F443}'),
    ('\u{1F446}', '\u{1F450}'),
    ('\u{1F466}', '\u{1F478}'),
    ('\u{1F47C}', '\u{1F47C}'),
    ('\u{1F481}', '\u{1F483}'),
    ('\u{1F485}', '\u{1F487}'),
    ('\u{1F48F}', '\u{1F48F}'),
    ('\u{1F491}', '\u{1F491}'),
    ('\u{1F4AA}', '\u{1F4AA}'),
    ('\u{1F574}', '\u{1F575}'),
    ('\u{1F57A}', '\u{1F57A}'),
    ('\u{1F590}', '\u{1F590}'),
    ('\u{1F595}', '\u{1F596}'),
    ('\u{1F645}', '\u{1F647}'),
    ('\u{1F64B}', '\u{1F64F}'),
    ('\u{1F6A3}', '\u{1F6A3}'),
    ('\u{1F6B4}', '\u{1F6B6}'),
    ('\u{1F6C0}', '\u{1F6C0}'),
    ('\u{1F6CC}', '\u{1F6CC}'),
    ('\u{1F90C}', '\u{1F90C}'),
    ('\u{1F90F}', '\u{1F90F}'),
    ('\u{1F918}', '\u{1F91F}'),
    ('\u{1F926}', '\u{1F926}'),
    ('\u{1F930}', '\u{1F939}'),
    ('\u{1F93C}', '\u{1F93E}'),
    ('\u{1F977}', '\u{1F977}'),
    ('\u{1F9B5}', '\u{1F9B6}'),
    ('\u{1F9B8}', '\u{1F9B9}'),
    ('\u{1F9BB}', '\u{1F9BB}'),
    ('\u{1F9CD}', '\u{1F9CF}'),
    ('\u{1F9D1}', '\u{1F9DD}'),
    ('\u{1FAC3}', '\u{1FAC5}'),
    ('\u{1FAF0}', '\u{1FAF8}'),
];

/// Spacing marks (General_Category Mc) in the Grapheme Extend table of
/// unicode-segmentation 1.13.2. unicode-width gives them width 0, so a
/// nonzero width alone does not find every Mc. Sorted for binary search.
pub(super) const EXTEND_MC: [char; 61] = [
    '\u{09BE}',
    '\u{09D7}',
    '\u{0B3E}',
    '\u{0B57}',
    '\u{0BBE}',
    '\u{0BD7}',
    '\u{0CC0}',
    '\u{0CC2}',
    '\u{0CC7}',
    '\u{0CC8}',
    '\u{0CCA}',
    '\u{0CCB}',
    '\u{0CD5}',
    '\u{0CD6}',
    '\u{0D3E}',
    '\u{0D57}',
    '\u{0DCF}',
    '\u{0DDF}',
    '\u{1715}',
    '\u{1734}',
    '\u{1B35}',
    '\u{1B3B}',
    '\u{1B3D}',
    '\u{1B43}',
    '\u{1B44}',
    '\u{1BAA}',
    '\u{1BF2}',
    '\u{1BF3}',
    '\u{302E}',
    '\u{302F}',
    '\u{A953}',
    '\u{A9C0}',
    '\u{111C0}',
    '\u{11235}',
    '\u{1133E}',
    '\u{1134D}',
    '\u{11357}',
    '\u{113B8}',
    '\u{113C2}',
    '\u{113C5}',
    '\u{113C7}',
    '\u{113C8}',
    '\u{113C9}',
    '\u{113CF}',
    '\u{114B0}',
    '\u{114BD}',
    '\u{115AF}',
    '\u{116B6}',
    '\u{11930}',
    '\u{1193D}',
    '\u{11F41}',
    '\u{16FF0}',
    '\u{16FF1}',
    '\u{1D165}',
    '\u{1D166}',
    '\u{1D16D}',
    '\u{1D16E}',
    '\u{1D16F}',
    '\u{1D170}',
    '\u{1D171}',
    '\u{1D172}',
];

// Unicode 17 Grapheme_Cluster_Break ranges from unicode-segmentation 1.13.2.
pub(super) const GCB_V: [(char, char); 4] = [
    ('\u{1160}', '\u{11A7}'),
    ('\u{D7B0}', '\u{D7C6}'),
    ('\u{16D63}', '\u{16D63}'),
    ('\u{16D67}', '\u{16D6A}'),
];
pub(super) const GCB_T: [(char, char); 2] = [('\u{11A8}', '\u{11FF}'), ('\u{D7CB}', '\u{D7FB}')];
pub(super) const GCB_PREPEND: [(char, char); 15] = [
    ('\u{0600}', '\u{0605}'),
    ('\u{06DD}', '\u{06DD}'),
    ('\u{070F}', '\u{070F}'),
    ('\u{0890}', '\u{0891}'),
    ('\u{08E2}', '\u{08E2}'),
    ('\u{0D4E}', '\u{0D4E}'),
    ('\u{110BD}', '\u{110BD}'),
    ('\u{110CD}', '\u{110CD}'),
    ('\u{111C2}', '\u{111C3}'),
    ('\u{113D1}', '\u{113D1}'),
    ('\u{1193F}', '\u{1193F}'),
    ('\u{11941}', '\u{11941}'),
    ('\u{11A84}', '\u{11A89}'),
    ('\u{11D46}', '\u{11D46}'),
    ('\u{11F02}', '\u{11F02}'),
];

pub(super) fn is_mc(character: char) -> bool {
    is_combining_mark(character)
        && (UnicodeWidthChar::width(character) > Some(0)
            || EXTEND_MC.binary_search(&character).is_ok())
}

pub(super) fn in_ranges(character: char, ranges: &[(char, char)]) -> bool {
    ranges
        .iter()
        .any(|&(start, end)| (start..=end).contains(&character))
}
