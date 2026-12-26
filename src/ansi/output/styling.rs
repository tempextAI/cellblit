use super::{
    AnsiWriter, ColorMode, ExtendedStyle, LinkState, TextAttributes, UnderlineInk, UnderlineStyle,
    keep_first_error,
};
use crate::ansi;
use std::io::Write;

impl<W: Write> AnsiWriter<W> {
    /// Set text attributes, only writing changes.
    ///
    /// Uses a stack-allocated array to avoid heap allocation on every call.
    pub fn set_attributes(&mut self, attrs: TextAttributes) {
        let attrs = attrs.flags_only();
        if self.current_attrs == attrs {
            return;
        }
        let had_underline = self.current_attrs.contains(TextAttributes::UNDERLINE);

        // Check what needs to be turned off
        let removed = self.current_attrs - attrs;
        if !removed.is_empty() {
            // Use stack-allocated array instead of Vec to avoid heap allocation
            // Maximum 7 reset codes possible (one per attribute type)
            let mut codes: [&str; 7] = [""; 7];
            let mut count = 0;

            if removed.contains(TextAttributes::BOLD) || removed.contains(TextAttributes::DIM) {
                codes[count] = "22";
                count += 1;
                // SGR 22 clears both flags, including one the next cell retains.
                self.current_attrs -= TextAttributes::BOLD | TextAttributes::DIM;
            }
            if removed.contains(TextAttributes::ITALIC) {
                codes[count] = "23";
                count += 1;
            }
            if removed.contains(TextAttributes::UNDERLINE) {
                codes[count] = "24";
                count += 1;
            }
            if removed.contains(TextAttributes::BLINK) {
                codes[count] = "25";
                count += 1;
            }
            if removed.contains(TextAttributes::INVERSE) {
                codes[count] = "27";
                count += 1;
            }
            if removed.contains(TextAttributes::HIDDEN) {
                codes[count] = "28";
                count += 1;
            }
            if removed.contains(TextAttributes::STRIKETHROUGH) {
                codes[count] = "29";
                count += 1;
            }

            if count > 0 {
                // Manually construct the SGR escape sequence
                self.buffer.extend_from_slice(b"\x1b[");
                for (i, code) in codes[..count].iter().enumerate() {
                    if i > 0 {
                        self.buffer.push(b';');
                    }
                    self.buffer.extend_from_slice(code.as_bytes());
                }
                self.buffer.push(b'm');
            }

            // Update current attributes to reflect removal
            self.current_attrs -= removed;
        }
        // Apply new attributes
        let to_add = attrs - self.current_attrs;
        if !to_add.is_empty() {
            keep_first_error(
                &mut self.pending_error,
                ansi::write_attributes(&mut self.buffer, to_add),
            );
        }

        self.current_attrs = attrs;
        // SGR 24 ends any underline, styled or not; SGR 4 starts a straight one.
        match (had_underline, attrs.contains(TextAttributes::UNDERLINE)) {
            (true, false) => self.current_underline = UnderlineStyle::None,
            (false, true) => self.current_underline = UnderlineStyle::Single,
            _ => {}
        }
    }

    /// Set a cell's attributes and extended style, writing only what changes.
    ///
    /// The underline is decided once per cell from both sources: a visible
    /// [`ExtendedStyle`] underline style wins, otherwise
    /// [`TextAttributes::UNDERLINE`] gives a straight underline. Without
    /// [`styled_underlines`](Self::styled_underlines) every underline is
    /// written as a straight one and no underline colour is written. The
    /// overline (SGR `53`/`55`) is a plain ECMA-48 parameter and is written
    /// either way.
    pub fn set_cell_style(&mut self, attrs: TextAttributes, ext: ExtendedStyle) {
        let flags = attrs.flags_only();
        // Fast path: unchanged plain style with no active or requested extended attributes.
        if flags == self.current_attrs
            && ext.is_empty()
            && self.current_underline_rgb.is_none()
            && !self.current_overline
            && (self.current_underline == UnderlineStyle::None
                || (self.current_underline == UnderlineStyle::Single
                    && flags.contains(TextAttributes::UNDERLINE)))
        {
            return;
        }
        let styled = ext.underline_style();
        let wanted = if styled.is_visible() {
            if self.styled_underlines {
                styled
            } else {
                UnderlineStyle::Single
            }
        } else if flags.contains(TextAttributes::UNDERLINE) {
            UnderlineStyle::Single
        } else {
            UnderlineStyle::None
        };
        let base = if wanted.is_visible() {
            flags | TextAttributes::UNDERLINE
        } else {
            flags - TextAttributes::UNDERLINE
        };
        if wanted.is_visible()
            && wanted != UnderlineStyle::Single
            && !self.current_attrs.contains(TextAttributes::UNDERLINE)
        {
            // SGR 4:n turns the underline on by itself, so a plain SGR 4
            // first would only be overwritten.
            self.set_attributes(flags - TextAttributes::UNDERLINE);
            self.current_attrs |= TextAttributes::UNDERLINE;
            self.current_underline = UnderlineStyle::None;
        } else {
            self.set_attributes(base);
        }
        if wanted.is_visible() && self.current_underline != wanted {
            if wanted == UnderlineStyle::Single {
                self.buffer.extend_from_slice(b"\x1b[4m");
            } else {
                self.buffer.extend_from_slice(b"\x1b[4:");
                self.push_decimal(u32::from(wanted.sgr_parameter()));
                self.buffer.push(b'm');
            }
            self.current_underline = wanted;
        }

        let wanted_rgb = if self.styled_underlines && self.color_mode != ColorMode::NoColor {
            ext.underline_index().map_or_else(
                || {
                    ext.underline_rgb()
                        .map(|(r, g, b)| UnderlineInk::Rgb(r, g, b))
                },
                |index| Some(UnderlineInk::Indexed(index)),
            )
        } else {
            None
        };
        if wanted_rgb != self.current_underline_rgb {
            match wanted_rgb {
                // A palette index stays an index, so the terminal's theme
                // decides the colour on every tier.
                Some(UnderlineInk::Indexed(index)) => {
                    self.buffer.extend_from_slice(b"\x1b[58;5;");
                    self.push_decimal(u32::from(index));
                    self.buffer.push(b'm');
                }
                Some(UnderlineInk::Rgb(r, g, b)) if self.color_mode == ColorMode::TrueColor => {
                    self.buffer.extend_from_slice(b"\x1b[58;2;");
                    self.push_decimal(u32::from(r));
                    self.buffer.push(b';');
                    self.push_decimal(u32::from(g));
                    self.buffer.push(b';');
                    self.push_decimal(u32::from(b));
                    self.buffer.push(b'm');
                }
                // SGR 58 has no 16-colour form; the indexed form is the
                // closest a 16- or 256-colour terminal can act on.
                Some(UnderlineInk::Rgb(r, g, b)) => {
                    self.buffer.extend_from_slice(b"\x1b[58;5;");
                    let index = crate::color::Rgba::from_rgb_u8(r, g, b).to_256_color();
                    self.push_decimal(u32::from(index));
                    self.buffer.push(b'm');
                }
                None => self.buffer.extend_from_slice(b"\x1b[59m"),
            }
            self.current_underline_rgb = wanted_rgb;
        }

        let wanted_overline = ext.has_overline();
        if wanted_overline != self.current_overline {
            if wanted_overline {
                self.buffer.extend_from_slice(b"\x1b[53m");
            } else {
                self.buffer.extend_from_slice(b"\x1b[55m");
            }
            self.current_overline = wanted_overline;
        }
    }

    /// Append a decimal number to the output buffer.
    pub(super) fn push_decimal(&mut self, value: u32) {
        let mut digits = [0u8; 10];
        let mut len = 0;
        let mut rest = value;
        loop {
            digits[len] = b'0' + (rest % 10) as u8;
            len += 1;
            rest /= 10;
            if rest == 0 {
                break;
            }
        }
        for index in (0..len).rev() {
            self.buffer.push(digits[index]);
        }
    }

    /// Forget the extended style the terminal shows, as SGR 0 does.
    pub(super) fn clear_extended_state(&mut self) {
        self.current_underline = UnderlineStyle::None;
        self.current_underline_rgb = None;
        self.current_overline = false;
    }

    /// Set hyperlink if different from current.
    ///
    /// A link ID whose URL is missing or barred by the [`LinkPolicy`](crate::link::LinkPolicy) is not a
    /// link: there is nothing to open, so the region closes instead and the
    /// text renders plain. When the policy is not enabled this method emits
    /// nothing at all, in either direction.
    #[inline]
    pub fn set_link(&mut self, link_id: Option<u32>, url: Option<&str>) {
        if link_id.is_none() && self.link_state == LinkState::Closed {
            return;
        }
        let target = match (link_id, url) {
            (Some(id), Some(url)) if self.link_policy.allows(url) => Some((id, url)),
            _ => None,
        };

        match (self.link_state, target) {
            // Already in the requested state.
            (LinkState::Open(open), Some((id, _))) if open == id => {}
            (LinkState::Closed, None) => {}
            (_, Some((id, url))) => {
                // An open sequence also replaces any link the terminal still
                // holds, so no separate close is needed from Unknown.
                keep_first_error(
                    &mut self.pending_error,
                    ansi::write_hyperlink_start(&mut self.buffer, id, url),
                );
                self.link_state = LinkState::Open(id);
            }
            (_, None) => {
                if self.link_policy.is_enabled() {
                    self.write_str(ansi::HYPERLINK_END);
                }
                self.link_state = LinkState::Closed;
            }
        }
    }

    /// Begin an OSC 8 hyperlink region.
    ///
    /// The URL is escaped to prevent control-character injection. A URL the
    /// [`LinkPolicy`](crate::link::LinkPolicy) bars is dropped: any open region closes and the text that
    /// follows renders without a link.
    pub fn begin_hyperlink(&mut self, url: &str) {
        // Use id=0 for this convenience API; nested links should be managed via link IDs.
        self.set_link(Some(0), Some(url));
    }

    /// End the current OSC 8 hyperlink region.
    pub fn end_hyperlink(&mut self) {
        self.set_link(None, None);
    }

    /// Write `text` as a clickable OSC 8 hyperlink.
    pub fn write_hyperlink(&mut self, url: &str, text: &str) {
        self.begin_hyperlink(url);
        self.write_str(text);
        self.end_hyperlink();
    }
}
