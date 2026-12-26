//! Input parsing for terminal events.
//!
//! This module provides ANSI sequence parsing for keyboard, mouse, and other
//! terminal events. It supports both legacy VT sequences and modern extensions
//! like SGR mouse encoding.

mod buffer;
mod click;
mod event;
mod focus;
mod key_name;
mod key_tables;
mod keyboard;
mod keymap;
mod parse_keypress;
mod parse_keypress_kitty;
mod parse_mouse;
mod parser;
mod paste_helpers;
mod paste_record;
mod pump;
mod scroll_accel;
mod stdin_csi_rules;
mod stdin_log;
mod stdin_parser;
mod stdin_paste;
mod stdin_scan;
mod stdin_scan_csi;
mod stdin_types;

pub use buffer::InputBuffer;
pub use click::{ClickTracker, MAX_CLICK_COUNT, MULTI_CLICK_DISTANCE, MULTI_CLICK_INTERVAL};
pub use event::{Event, FocusEvent, PasteEvent, ResizeEvent};
pub use focus::{FocusKeyBinding, FocusStack};
pub use key_tables::{NON_ALPHANUMERIC_KEYS, TERMINAL_NAMED_SINGLE_STROKE_KEYS};
pub use keyboard::{KeyCode, KeyEvent, KeyEventType, KeyModifiers};
pub use keymap::{
    Binding, BindingConfig, BindingDefaults, BindingEvent, BindingGroup, BindingItem,
    BindingLookup, BindingMetadata, BindingValue, CommandDefaults,
};
pub use parse_keypress::{ParseKeypressOptions, ParsedKey, ParsedKeySource, parse_keypress};
pub use parse_mouse::{
    MouseEventType, MouseParser, RawMouseEvent, RawMouseModifiers, RawScrollDirection,
    RawScrollInfo,
};
pub use parser::records::InputRecord;
pub use parser::{InputParser, MAX_CSI_LENGTH, MAX_DCS_LENGTH, ParseError, ParseResult};
pub use paste_helpers::{
    MAX_PASTE_BUFFER_SIZE, PasteKind, PasteMetadata, decode_paste_bytes, strip_ansi_sequences,
};
pub use paste_record::PasteRecord;
pub use pump::{InputPump, InputSource, LONE_ESC_DELAY, ProbeFilter, TaggedEvent};
pub use scroll_accel::{
    LinearScrollAccel, MacOSScrollAccel, MacOSScrollAccelOptions, ScrollAcceleration,
};
pub use stdin_log::{STDIN_LOG_ENV, StdinLog};
pub use stdin_parser::StdinParser;
pub use stdin_types::{
    MouseEncoding, StdinEvent, StdinParserContextPatch, StdinParserOptions,
    StdinParserProtocolContext, StdinResponseProtocol,
};

// Re-export mouse types from terminal module (they're re-exported there)
pub use crate::terminal::{MouseButton, MouseEvent, MouseEventKind};
