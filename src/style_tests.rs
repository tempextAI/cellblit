use super::*;

#[test]
fn test_style_builder() {
    let style = Style::builder()
        .fg(Rgba::RED)
        .bg(Rgba::BLACK)
        .bold()
        .underline()
        .build();

    assert_eq!(style.fg, Some(Rgba::RED));
    assert_eq!(style.bg, Some(Rgba::BLACK));
    assert!(style.attributes.contains(TextAttributes::BOLD));
    assert!(style.attributes.contains(TextAttributes::UNDERLINE));
}

#[test]
fn test_style_merge() {
    let base = Style::fg(Rgba::RED).with_bold();
    let overlay = Style::bg(Rgba::BLUE).with_italic();

    let merged = base.merge(overlay);

    assert_eq!(merged.fg, Some(Rgba::RED));
    assert_eq!(merged.bg, Some(Rgba::BLUE));
    assert!(merged.attributes.contains(TextAttributes::BOLD));
    assert!(merged.attributes.contains(TextAttributes::ITALIC));
}

#[test]
fn test_const_styles() {
    assert!(Style::bold().attributes.contains(TextAttributes::BOLD));
    assert!(Style::italic().attributes.contains(TextAttributes::ITALIC));
    assert!(
        Style::underline()
            .attributes
            .contains(TextAttributes::UNDERLINE)
    );
}

#[test]
fn test_text_attributes_link_id_packing() {
    let attrs = TextAttributes::BOLD.with_link_id(0x12_3456);
    assert!(attrs.contains(TextAttributes::BOLD));
    assert_eq!(attrs.link_id(), Some(0x12_3456));
    assert_eq!(attrs.flags_only(), TextAttributes::BOLD);
}

#[test]
fn test_text_attributes_merge_link_id_preference() {
    let base = TextAttributes::BOLD.with_link_id(1);
    let overlay_no_link = TextAttributes::ITALIC;
    let merged = base.merge(overlay_no_link);
    assert_eq!(merged.link_id(), Some(1));
    assert!(merged.contains(TextAttributes::BOLD));
    assert!(merged.contains(TextAttributes::ITALIC));

    let overlay_with_link = TextAttributes::UNDERLINE.with_link_id(2);
    let merged_with_link = base.merge(overlay_with_link);
    assert_eq!(merged_with_link.link_id(), Some(2));
    assert!(merged_with_link.contains(TextAttributes::BOLD));
    assert!(merged_with_link.contains(TextAttributes::UNDERLINE));
}

#[test]
fn test_text_attributes_link_id_masking() {
    let attrs = TextAttributes::empty().with_link_id(0x1FF_FFFF);
    assert_eq!(attrs.link_id(), Some(TextAttributes::MAX_LINK_ID));
}

#[test]
fn extended_style_from_bits_preserves_indexed_underline() {
    let indexed = ExtendedStyle::underline(UnderlineStyle::Curly)
        .with_overline(true)
        .with_underline_index(42);
    let round_tripped = ExtendedStyle::from_bits(indexed.bits() | 0b1100_0000);
    assert_eq!(round_tripped, indexed);
    assert_eq!(round_tripped.underline_index(), Some(42));
    assert_eq!(round_tripped.underline_rgb(), None);
    assert_eq!(round_tripped.underline_style(), UnderlineStyle::Curly);
    assert!(round_tripped.has_overline());

    let rgb = ExtendedStyle::NONE.with_underline_color(Rgba::from_rgb_u8(1, 2, 3));
    let rgb_round_tripped = ExtendedStyle::from_bits(rgb.bits());
    assert_eq!(rgb_round_tripped.underline_index(), None);
    assert_eq!(rgb_round_tripped.underline_rgb(), Some((1, 2, 3)));
}
