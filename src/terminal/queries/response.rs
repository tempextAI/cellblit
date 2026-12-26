use super::MAX_RESPONSE_LENGTH;

/// Response from a terminal capability query.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TerminalResponse {
    /// Primary device attributes (DA1) response.
    /// Response format: `ESC [ ? Ps ; Ps ; ... c`
    DeviceAttributes {
        /// Whether this is from DA1 (true) or DA2 (false).
        primary: bool,
        /// Parameter values from the response.
        params: Vec<u32>,
    },

    /// Terminal version (XTVERSION) response.
    /// Response format: `ESC P > | name version ST`
    XtVersion {
        /// Terminal name (e.g., "kitty", "foot", "alacritty").
        name: String,
        /// Version string.
        version: String,
    },

    /// Pixel size response.
    /// Response format: `ESC [ 4 ; height ; width t`
    PixelSize {
        /// Width in pixels.
        width: u16,
        /// Height in pixels.
        height: u16,
    },

    /// Text area size response in character cells (`CSI 18 t`).
    /// Response format: `ESC [ 8 ; height ; width t`
    TextAreaSize {
        /// Width in character columns.
        width: u16,
        /// Height in character rows.
        height: u16,
    },

    /// Kitty keyboard protocol response.
    /// Response format: `ESC [ ? flags u`
    KittyKeyboard {
        /// Keyboard protocol flags.
        flags: u32,
    },

    /// DECRPM private mode report: `ESC [ ? mode ; value $ y` (GH #61).
    ///
    /// Status values follow DEC private mode reports: 0 = not recognized,
    /// 1 = set, 2 = reset, 3 = permanently set, 4 = permanently reset.
    Decrpm {
        /// DEC private mode number (for example, 2027 for grapheme clusters).
        mode: u16,
        /// Mode report status (0..=4).
        value: u8,
    },

    /// Reply to the direct-transmission graphics probe with image ID 31.
    KittyGraphics {
        /// Whether the terminal accepted the probe image.
        supported: bool,
    },

    /// Reply to a Kitty graphics command or probe with an image ID other than
    /// the startup probe ID `31` (for example `a=q,t=f` file-medium probing).
    KittyGraphicsResponse {
        /// Numeric Kitty image ID (`i=<id>`).
        id: u32,
        /// Whether the reply message is `OK`.
        ok: bool,
        /// Printable ASCII status payload returned by the terminal.
        message: String,
    },

    /// Cursor position report: `ESC [ row ; column R`.
    CursorPosition {
        /// One-based terminal row.
        row: u16,
        /// One-based terminal column.
        column: u16,
    },

    /// Positive XTGETTCAP report for OSC 52 (`Ms`).
    Osc52Support,

    /// Positive XTGETTCAP report for 24-bit color (`RGB` or `Tc`, GH #65).
    TrueColorSupport,

    /// The terminal reads Program Status Protocol reports: it answered
    /// `ESC ] 7501 ; ? ST` with `?`. Pairs after the `?`, such as the
    /// revision 0.4 `states=` and `kinds=` lists, are ignored.
    ProgramStatusSupport,

    /// GenTerm widget-pane visibility report over OSC 7501.
    ///
    /// Response format: `ESC ] 7501 ; visible=0 ST` (pane hidden) or
    /// `ESC ] 7501 ; visible=1 ST` (pane visible), with either ST (`ESC \`)
    /// or BEL (`\x07`) as the string terminator.
    PaneVisibility {
        /// True when the widget pane is visible (`visible=1`), false when
        /// hidden (`visible=0`).
        visible: bool,
    },

    /// OSC 10 (foreground) or OSC 11 (background) color report.
    /// Response format: `ESC ] 10 ; rgb:RRRR/GGGG/BBBB ST` (or BEL terminated).
    ///
    /// These are the replies that leaked into the shell in upstream #1034
    /// (`10;rgb:ffff/ffff/ffff` appearing at the zsh prompt), and the replies
    /// PR #1213 requires be honored even when they arrive late.
    Color {
        /// OSC number: 10 for foreground, 11 for background.
        index: u16,
        /// Red channel, as reported (16 bits per channel).
        red: u16,
        /// Green channel, as reported.
        green: u16,
        /// Blue channel, as reported.
        blue: u16,
    },

    /// OSC 4 indexed palette color report.
    /// Response format: `ESC ] 4 ; index ; rgb:RRRR/GGGG/BBBB ST`.
    PaletteColor {
        /// Palette index in the terminal's 0..=255 table.
        index: u8,
        /// Red channel, scaled to 16 bits.
        red: u16,
        /// Green channel, scaled to 16 bits.
        green: u16,
        /// Blue channel, scaled to 16 bits.
        blue: u16,
    },

    /// Graphics limits report (XTSMGRAPHICS): `ESC [ ? Pi ; Ps ; Pv ... S`.
    ///
    /// This is the answer to `query_constants::XTSMGRAPHICS_COLOR_REGISTERS`
    /// or `query_constants::XTSMGRAPHICS_SIXEL_GEOMETRY`. A terminal that
    /// implements no graphics extension answers nothing at all, so the absence
    /// of this reply is not a report of "no limits".
    GraphicsAttributes {
        /// Item reported: 1 color registers, 2 sixel geometry, 3 `ReGIS`
        /// geometry.
        item: u16,
        /// Status: 0 success, 1 unknown item, 2 bad value, 3 request failed.
        /// Only status 0 carries usable values.
        status: u16,
        /// Reported values: one count for color registers, width then height
        /// in pixels for a geometry item.
        values: Vec<u32>,
    },

    /// Color-scheme change notification: `ESC [ ? 997 ; 1 n` (dark) or
    /// `ESC [ ? 997 ; 2 n` (light). Sent unprompted by the terminal.
    ColorSchemeChange {
        /// True when the terminal switched to a dark scheme.
        dark: bool,
    },

    /// A reply that ran past `MAX_RESPONSE_LENGTH` without ending.
    ///
    /// The bytes are discarded rather than reported, for the reason the whole
    /// module exists: they came from the terminal, so they are not user input,
    /// and handing them on would put them in front of the application as
    /// keystrokes or in front of the shell as a command (upstream #1034).
    /// Reporting the discard rather than staying silent lets a caller tell
    /// "the terminal answered with something unusable" apart from "the
    /// terminal did not answer".
    SequenceTooLong,

    /// Unknown or unparseable response.
    Unknown(Vec<u8>),
}

impl TerminalResponse {
    /// Parse a terminal response from raw bytes.
    #[must_use]
    pub fn parse(input: &[u8]) -> Option<Self> {
        if input.len() < 3 {
            return None;
        }

        // Check for ESC prefix
        if input[0] != 0x1b {
            return None;
        }

        // Cap the length once, here, before any parser runs. This is the only
        // way in, so every parser below inherits the limit, and the caller
        // cannot make an oversized reply be copied whole into `Unknown` — this
        // entry point is public, so a 100 MB OSC would otherwise be cloned
        // just to be reported as unrecognized.
        if input.len() > MAX_RESPONSE_LENGTH {
            return Some(TerminalResponse::SequenceTooLong);
        }

        // Try different parsers
        if let Some(resp) = Self::parse_kitty_graphics(input) {
            return Some(resp);
        }
        if let Some(resp) = Self::parse_xtgettcap(input) {
            return Some(resp);
        }
        if let Some(resp) = Self::parse_program_status(input) {
            return Some(resp);
        }
        if let Some(resp) = Self::parse_pane_visibility(input) {
            return Some(resp);
        }
        if let Some(resp) = Self::parse_osc_palette_color(input) {
            return Some(resp);
        }
        if let Some(resp) = Self::parse_osc_color(input) {
            return Some(resp);
        }
        if let Some(resp) = Self::parse_color_scheme(input) {
            return Some(resp);
        }
        if let Some(resp) = Self::parse_graphics_attributes(input) {
            return Some(resp);
        }
        if let Some(resp) = Self::parse_da1(input) {
            return Some(resp);
        }
        if let Some(resp) = Self::parse_da2(input) {
            return Some(resp);
        }
        if let Some(resp) = Self::parse_xtversion(input) {
            return Some(resp);
        }
        if let Some(resp) = Self::parse_pixel_size(input) {
            return Some(resp);
        }
        if let Some(resp) = Self::parse_text_area_size(input) {
            return Some(resp);
        }
        if let Some(resp) = Self::parse_kitty_keyboard(input) {
            return Some(resp);
        }
        if let Some(resp) = Self::parse_decrpm(input) {
            return Some(resp);
        }
        if let Some(resp) = Self::parse_cursor_position(input) {
            return Some(resp);
        }

        Some(TerminalResponse::Unknown(input.to_vec()))
    }

    fn parse_kitty_graphics(input: &[u8]) -> Option<Self> {
        let body = input.strip_prefix(b"\x1b_Gi=")?;
        let stripped = body
            .strip_suffix(b"\x1b\\")
            .or_else(|| body.strip_suffix(b"\x9c"))?;
        let sep = stripped.iter().position(|&byte| byte == b';')?;
        let header = &stripped[..sep];
        let message = &stripped[sep + 1..];
        let id_bytes = header.split(|&byte| byte == b',').next()?;
        if id_bytes.is_empty() || !id_bytes.iter().all(u8::is_ascii_digit) {
            return None;
        }
        let id: u32 = std::str::from_utf8(id_bytes).ok()?.parse().ok()?;
        if message.is_empty() || !message.iter().all(|byte| (0x20..=0x7e).contains(byte)) {
            return None;
        }
        let ok = message == b"OK";
        if id == 31 && header == b"31" {
            Some(Self::KittyGraphics { supported: ok })
        } else {
            Some(Self::KittyGraphicsResponse {
                id,
                ok,
                message: String::from_utf8(message.to_vec()).ok()?,
            })
        }
    }

    /// Parse the Program Status Protocol feature reply: `ESC ] 7501 ; ? ST`.
    /// Revision 0.4 may add `:`-separated pairs after the `?`; they are
    /// ignored. The specification removes whitespace around keys and
    /// values, so `ESC ] 7501 ; ? : states=… ST` is support too, while
    /// anything else before the first `:`, such as `??`, is not.
    fn parse_program_status(input: &[u8]) -> Option<Self> {
        let body = input.strip_prefix(b"\x1b]7501;")?;
        let end = body
            .iter()
            .position(|&byte| byte == 0x07 || byte == 0x9c || byte == 0x1b)?;
        let terminated = match body[end] {
            0x1b => body.get(end + 1) == Some(&b'\\'),
            _ => true,
        };
        let content = &body[..end];
        let head = content
            .iter()
            .position(|&byte| byte == b':')
            .map_or(content, |colon| &content[..colon]);
        (terminated && head.trim_ascii() == b"?").then_some(Self::ProgramStatusSupport)
    }

    /// Parse GenTerm's OSC 7501 widget-pane visibility report:
    /// `ESC ] 7501 ; visible=0 ST` or `ESC ] 7501 ; visible=1 ST` (also
    /// accepting BEL termination).
    fn parse_pane_visibility(input: &[u8]) -> Option<Self> {
        if !input.starts_with(b"\x1b]") {
            return None;
        }
        let body_end = osc_body_end(input)?;
        let terminator = input.get(body_end..)?;
        if terminator != b"\x1b\\" && terminator != b"\x07" && terminator != b"\x9c" {
            return None;
        }
        let payload = input.get(2..body_end)?.strip_prefix(b"7501;")?;
        match payload {
            b"visible=0" => Some(Self::PaneVisibility { visible: false }),
            b"visible=1" => Some(Self::PaneVisibility { visible: true }),
            _ => None,
        }
    }

    fn parse_xtgettcap(input: &[u8]) -> Option<Self> {
        let body = input.strip_prefix(b"\x1bP1+r")?;
        let body = body
            .strip_suffix(b"\x1b\\")
            .or_else(|| body.strip_suffix(b"\x9c"))?;
        let (name, value) = match body.iter().position(|byte| *byte == b'=') {
            Some(separator) => {
                let (name, value_with_sep) = body.split_at(separator);
                (name, Some(value_with_sep.get(1..)?))
            }
            None => (body, None),
        };
        if name.eq_ignore_ascii_case(b"4d73") {
            let value = value?;
            if value.is_empty() || value.len() % 2 != 0 || !value.iter().all(u8::is_ascii_hexdigit)
            {
                return None;
            }
            return Some(Self::Osc52Support);
        }
        if name.eq_ignore_ascii_case(b"524742") || name.eq_ignore_ascii_case(b"5463") {
            if let Some(value) = value
                && (value.len() % 2 != 0 || !value.iter().all(u8::is_ascii_hexdigit))
            {
                return None;
            }
            return Some(Self::TrueColorSupport);
        }
        None
    }

    /// Parse DA1 response: `ESC [ ? Ps ; Ps ; ... c`
    fn parse_da1(input: &[u8]) -> Option<Self> {
        // Look for ESC [ ? ... c
        if input.len() < 4 || input[1] != b'[' || input[2] != b'?' {
            return None;
        }

        // Find the 'c' terminator
        let end = input.iter().position(|&b| b == b'c')?;
        if end < 3 {
            return None;
        }

        // Parse parameters between ESC[? and c. Strict: every non-empty
        // field must parse as u32. A single malformed field rejects the
        // whole reply rather than producing a partially-trusted DA
        // response (e.g. an `abc` mid-list would otherwise drop silently
        // and leave the surviving params looking like a complete DA).
        let params_str = std::str::from_utf8(&input[3..end]).ok()?;
        let params: Vec<u32> = if params_str.is_empty() {
            Vec::new()
        } else {
            params_str
                .split(';')
                .map(str::parse::<u32>)
                .collect::<Result<Vec<_>, _>>()
                .ok()?
        };

        Some(TerminalResponse::DeviceAttributes {
            primary: true,
            params,
        })
    }

    /// Parse DA2 response: `ESC [ > Pp ; Pv ; Pc c`
    fn parse_da2(input: &[u8]) -> Option<Self> {
        // Look for ESC [ > ... c
        if input.len() < 4 || input[1] != b'[' || input[2] != b'>' {
            return None;
        }

        // Find the 'c' terminator
        let end = input.iter().position(|&b| b == b'c')?;
        if end < 3 {
            return None;
        }

        // Parse parameters between ESC[> and c. Strict (same rationale as
        // DA1): every non-empty field must parse, or the whole reply is
        // rejected as Unknown.
        let params_str = std::str::from_utf8(&input[3..end]).ok()?;
        let params: Vec<u32> = if params_str.is_empty() {
            Vec::new()
        } else {
            params_str
                .split(';')
                .map(str::parse::<u32>)
                .collect::<Result<Vec<_>, _>>()
                .ok()?
        };

        Some(TerminalResponse::DeviceAttributes {
            primary: false,
            params,
        })
    }

    /// Parse XTVERSION response: `ESC P > | text ST`
    /// ST (String Terminator) is `ESC \` or `\x9c`
    fn parse_xtversion(input: &[u8]) -> Option<Self> {
        // Look for DCS (ESC P or 0x90). The length cap lives in `parse`, the
        // only caller, so that every parser is held to the same limit.
        if input.len() < 5 {
            return None;
        }

        let start = if input[0] == 0x1b && input[1] == b'P' {
            2
        } else if input[0] == 0x90 {
            1
        } else {
            return None;
        };

        // Check for >| prefix
        if input.get(start) != Some(&b'>') || input.get(start + 1) != Some(&b'|') {
            return None;
        }

        // Find ST (String Terminator): ESC \ or 0x9c
        let content_start = start + 2;
        let st_pos = input[content_start..]
            .windows(2)
            .position(|w| w == b"\x1b\\")
            .map(|p| content_start + p)
            .or_else(|| {
                input[content_start..]
                    .iter()
                    .position(|&b| b == 0x9c)
                    .map(|p| content_start + p)
            })?;

        let content = std::str::from_utf8(&input[content_start..st_pos]).ok()?;

        // Parse "name version" or "name(version)" format (e.g. "xterm.js(5.5.0)", "kitty(0.26.5)").
        let (name, version) = content.split_once(' ').map_or_else(
            || {
                content
                    .strip_suffix(')')
                    .and_then(|without_close| without_close.split_once('('))
                    .filter(|(n, _)| !n.is_empty())
                    .map_or_else(
                        || (content.to_string(), String::new()),
                        |(n, v)| (n.to_string(), v.to_string()),
                    )
            },
            |(n, v)| (n.to_string(), v.to_string()),
        );

        Some(TerminalResponse::XtVersion { name, version })
    }

    /// Parse pixel size response: `ESC [ 4 ; height ; width t`
    fn parse_pixel_size(input: &[u8]) -> Option<Self> {
        // Look for ESC [ 4 ; ... t
        if input.len() < 6 || input[1] != b'[' || input[2] != b'4' || input[3] != b';' {
            return None;
        }

        // Find the 't' terminator
        let end = input.iter().position(|&b| b == b't')?;
        if end < 5 {
            return None;
        }

        // Parse "height;width" from ESC[4;height;width t. Strict: exactly
        // two fields. XTWINOPS replies carry the action in the leading `4`,
        // so a reply with extra trailing fields is from a different query
        // (e.g. a different XTWINOPS action that happens to share the
        // terminator) and must not be partially trusted as a pixel-size
        // reply.
        let params_str = std::str::from_utf8(&input[4..end]).ok()?;
        let mut parts = params_str.split(';');
        let height: u16 = parts.next()?.parse().ok()?;
        let width: u16 = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }

        Some(TerminalResponse::PixelSize { width, height })
    }

    /// Parse text area size response in cells: `ESC [ 8 ; height ; width t`.
    fn parse_text_area_size(input: &[u8]) -> Option<Self> {
        let params = input.strip_prefix(b"\x1b[8;")?.strip_suffix(b"t")?;
        let params = std::str::from_utf8(params).ok()?;
        let (height, width) = params.split_once(';')?;
        if width.contains(';') {
            return None;
        }
        let height: u16 = height.parse().ok()?;
        let width: u16 = width.parse().ok()?;
        (width > 0 && height > 0).then_some(TerminalResponse::TextAreaSize { width, height })
    }

    /// Parse Kitty keyboard response: `ESC [ ? flags u`
    fn parse_kitty_keyboard(input: &[u8]) -> Option<Self> {
        // Look for ESC [ ? ... u
        if input.len() < 4 || input[1] != b'[' || input[2] != b'?' {
            return None;
        }

        // Find the 'u' terminator
        let end = input.iter().position(|&b| b == b'u')?;
        if end < 3 {
            return None;
        }

        // Parse flags from ESC[?flags u
        let flags_str = std::str::from_utf8(&input[3..end]).ok()?;
        let flags: u32 = flags_str.parse().ok()?;

        Some(TerminalResponse::KittyKeyboard { flags })
    }

    /// Parse a DECRPM private mode report: `ESC [ ? mode ; value $ y`.
    fn parse_decrpm(input: &[u8]) -> Option<Self> {
        let body = input.strip_prefix(b"\x1b[?")?.strip_suffix(b"$y")?;
        let body = std::str::from_utf8(body).ok()?;
        let (mode, value) = body.split_once(';')?;
        if value.contains(';') {
            return None;
        }
        let mode: u16 = mode.parse().ok()?;
        let value: u8 = value.parse().ok()?;
        Some(Self::Decrpm { mode, value })
    }

    fn parse_cursor_position(input: &[u8]) -> Option<Self> {
        let params = input.strip_prefix(b"\x1b[")?.strip_suffix(b"R")?;
        let params = std::str::from_utf8(params).ok()?;
        let (row, column) = params.split_once(';')?;
        if column.contains(';') {
            return None;
        }
        let row = row.parse::<u16>().ok()?;
        let column = column.parse::<u16>().ok()?;
        (row > 0 && column > 0).then_some(Self::CursorPosition { row, column })
    }

    /// Parse an OSC 10/11 color report: `ESC ] 10 ; rgb:RRRR/GGGG/BBBB ST`.
    ///
    /// Both terminators are accepted: BEL (`\x07`) and ST (`ESC \`). Channels
    /// may be 1 to 4 hex digits; short forms are scaled to 16 bits the way
    /// XParseColor does, so `rgb:f/f/f` and `rgb:ffff/ffff/ffff` agree.
    fn parse_osc_color(input: &[u8]) -> Option<Self> {
        if input.len() < 5 || input[0] != 0x1b || input[1] != b']' {
            return None;
        }
        let body_end = osc_body_end(input)?;
        let body = std::str::from_utf8(&input[2..body_end]).ok()?;
        let (index_str, payload) = body.split_once(';')?;
        let index: u16 = index_str.parse().ok()?;
        if index != 10 && index != 11 {
            return None;
        }
        let (red, green, blue) = parse_osc_color_value(payload)?;
        Some(TerminalResponse::Color {
            index,
            red,
            green,
            blue,
        })
    }

    /// Parse an OSC 4 palette report.
    fn parse_osc_palette_color(input: &[u8]) -> Option<Self> {
        if input.len() < 7 || input[0] != 0x1b || input[1] != b']' {
            return None;
        }
        let body_end = osc_body_end(input)?;
        let body = std::str::from_utf8(&input[2..body_end]).ok()?;
        let body = body.strip_prefix("4;")?;
        let (index, payload) = body.split_once(';')?;
        let index = index.parse::<u16>().ok()?.try_into().ok()?;
        let (red, green, blue) = parse_osc_color_value(payload)?;
        Some(TerminalResponse::PaletteColor {
            index,
            red,
            green,
            blue,
        })
    }

    /// Parse a color-scheme notification: `ESC [ ? 997 ; Ps n`.
    fn parse_color_scheme(input: &[u8]) -> Option<Self> {
        if input.len() < 4 || input[1] != b'[' || input[2] != b'?' {
            return None;
        }
        let end = input.iter().position(|&b| b == b'n')?;
        let params = std::str::from_utf8(&input[3..end]).ok()?;
        let (mode, value) = params.split_once(';')?;
        if mode != "997" {
            return None;
        }
        match value {
            "1" => Some(TerminalResponse::ColorSchemeChange { dark: true }),
            "2" => Some(TerminalResponse::ColorSchemeChange { dark: false }),
            _ => None,
        }
    }

    /// Parse an XTSMGRAPHICS report: `ESC [ ? Pi ; Ps ; Pv ... S`.
    ///
    /// Variadic `Pv` is legitimate here, unlike DA1/DA2/pixel-size: the
    /// XTSMGRAPHICS spec defines `item` 1 with one value (color registers)
    /// and items 2/3 with two values (geometry), and a terminal is free to
    /// append trailing values it considers relevant. Every parameter must
    /// still be a number: a report with an unparseable field is rejected
    /// rather than read as a partial limit. The consumer
    /// ([`TerminalResponse::sixel_max_geometry`] /
    /// [`TerminalResponse::sixel_color_registers`]) takes only the leading
    /// values it needs, and the profile layer's
    /// [`crate::terminal::profile::ActiveProbe`] additionally requires the
    /// count it expects for the matched kind before correlating.
    fn parse_graphics_attributes(input: &[u8]) -> Option<Self> {
        if input.len() < 6 || input[1] != b'[' || input[2] != b'?' {
            return None;
        }
        let end = input.iter().position(|&b| b == b'S')?;
        let params = std::str::from_utf8(&input[3..end]).ok()?;
        let mut parts = params.split(';');
        let item: u16 = parts.next()?.parse().ok()?;
        let status: u16 = parts.next()?.parse().ok()?;
        let values = parts
            .map(str::parse::<u32>)
            .collect::<Result<Vec<_>, _>>()
            .ok()?;

        Some(TerminalResponse::GraphicsAttributes {
            item,
            status,
            values,
        })
    }

    /// Maximum sixel image the terminal reported, in pixels (width, height).
    ///
    /// `None` for any other response, and for a report whose status is not
    /// success or which carries fewer than two values.
    #[must_use]
    pub fn sixel_max_geometry(&self) -> Option<(u32, u32)> {
        if let TerminalResponse::GraphicsAttributes {
            item: 2,
            status: 0,
            values,
        } = self
        {
            Some((*values.first()?, *values.get(1)?))
        } else {
            None
        }
    }

    /// Sixel color register count the terminal reported.
    #[must_use]
    pub fn sixel_color_registers(&self) -> Option<u32> {
        if let TerminalResponse::GraphicsAttributes {
            item: 1,
            status: 0,
            values,
        } = self
        {
            values.first().copied()
        } else {
            None
        }
    }

    /// Check if DA1 response indicates sixel support.
    /// Sixel is indicated by parameter 4 in the DA1 response.
    #[must_use]
    pub fn has_sixel(&self) -> bool {
        if let TerminalResponse::DeviceAttributes {
            primary: true,
            params,
        } = self
        {
            params.contains(&4)
        } else {
            false
        }
    }

    /// Get terminal name from XTVERSION response.
    #[must_use]
    pub fn terminal_name(&self) -> Option<&str> {
        if let TerminalResponse::XtVersion { name, .. } = self {
            Some(name)
        } else {
            None
        }
    }
}

/// Index of the byte that ends an OSC body (exclusive), i.e. the position of
/// BEL, of the ESC in `ESC \`, or of a C1 ST.
fn osc_body_end(input: &[u8]) -> Option<usize> {
    input
        .iter()
        .position(|&b| b == 0x07 || b == 0x9c)
        .or_else(|| {
            input
                .windows(2)
                .position(|w| w == b"\x1b\\")
                .filter(|&p| p >= 2)
        })
}

/// Scale a 1-to-4 digit hex color channel to 16 bits, as XParseColor does.
fn parse_hex_channel(text: &str) -> Option<u16> {
    if text.is_empty() || text.len() > 4 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(text, 16).ok()?;
    let digits = u32::try_from(text.len()).ok()?;
    let max = (1u32 << (4 * digits)) - 1;
    u16::try_from(value * 0xFFFF / max).ok()
}

/// Parse either xterm's `rgb:R/G/B` report or the `#RRGGBB` form used by
/// several modern terminals.
fn parse_osc_color_value(value: &str) -> Option<(u16, u16, u16)> {
    if let Some(hex) = value.strip_prefix('#') {
        if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        return Some((
            parse_hex_channel(&hex[0..2])?,
            parse_hex_channel(&hex[2..4])?,
            parse_hex_channel(&hex[4..6])?,
        ));
    }

    let payload = value.strip_prefix("rgb:")?;
    let mut channels = payload.split('/');
    let red = parse_hex_channel(channels.next()?)?;
    let green = parse_hex_channel(channels.next()?)?;
    let blue = parse_hex_channel(channels.next()?)?;
    if channels.next().is_some() {
        return None;
    }
    Some((red, green, blue))
}
