use super::super::{InputOptions, TextareaOptions};
use super::{input, textarea};
use crate::buffer::OptimizedBuffer;
use crate::cell::CellContent;
use crate::color::Rgba;
use crate::retained::base::Renderable;

#[test]
fn input_options_wire_style_draw_and_focus_colors() -> Result<(), Box<dyn std::error::Error>> {
    use std::sync::Arc;

    use crate::highlight::SyntaxStyleRegistry;
    use crate::retained::EditBufferRenderable;
    use crate::style::{Style, TextAttributes};
    use crate::terminal::CursorStyle;

    let text_fg = Rgba::from_rgb_u8(210, 40, 40);
    let focused_fg = Rgba::from_rgb_u8(40, 210, 40);
    let unfocused_bg = Rgba::from_rgb_u8(15, 25, 35);
    let focused_bg = Rgba::from_rgb_u8(45, 55, 65);
    let sel_bg = Rgba::from_rgb_u8(90, 20, 120);
    let sel_fg = Rgba::from_rgb_u8(250, 240, 100);
    let tab_color = Rgba::from_rgb_u8(100, 180, 220);

    let mut registry = SyntaxStyleRegistry::new();
    let _ = registry.register("kw", Style::fg(text_fg));

    let mut field = input(
        20,
        InputOptions {
            value: "a\tb".into(),
            text_color: Some(text_fg),
            selection_color: Some(sel_bg),
            selection_fg: Some(sel_fg),
            background_color: Some(unfocused_bg),
            focused_background_color: Some(focused_bg),
            focused_text_color: Some(focused_fg),
            selectable: false,
            attributes: TextAttributes::BOLD,
            show_cursor: false,
            cursor_style: CursorStyle::Underline,
            scroll_margin: 0.25,
            scroll_speed: 8.0,
            syntax_style: Some(Arc::new(registry)),
            tab_indicator: Some('>'),
            tab_indicator_color: Some(tab_color),
            ..Default::default()
        },
    );

    assert_eq!(field.text_color(), Some(text_fg));
    assert_eq!(field.selection_color(), Some(sel_bg));
    assert_eq!(field.selection_fg(), Some(sel_fg));
    assert_eq!(field.background_color(), Some(unfocused_bg));
    assert_eq!(field.focused_background_color(), Some(focused_bg));
    assert_eq!(field.focused_text_color(), Some(focused_fg));
    assert!(!field.selectable(), "selectable=false must propagate");
    assert!(
        !field.should_start_selection(0, 0),
        "selectable=false must refuse mouse selection start"
    );
    assert_eq!(field.attributes(), TextAttributes::BOLD);
    assert!(!field.show_cursor(), "show_cursor=false must propagate");
    assert_eq!(field.cursor_style(), CursorStyle::Underline);
    assert!((field.scroll_margin() - 0.25).abs() < 1e-6);
    assert!((field.scroll_speed() - 8.0).abs() < 1e-6);
    assert!(field.syntax_style().is_some(), "syntax_style must attach");
    assert_eq!(field.tab_indicator(), Some('>'));
    assert_eq!(field.tab_indicator_color(), Some(tab_color));

    let mut unfocused_buf = OptimizedBuffer::new(20, 1);
    field.render(&mut unfocused_buf, 0.0);
    let cell0 = unfocused_buf.get(0, 0).ok_or("missing cell (0,0)")?;
    assert_eq!(cell0.fg, text_fg);
    assert!(cell0.attributes.contains(TextAttributes::BOLD));
    assert_eq!(
        unfocused_buf.get(15, 0).ok_or("missing bg cell")?.bg,
        unfocused_bg
    );
    let tab_cell = unfocused_buf.get(1, 0).ok_or("missing tab cell")?;
    assert_eq!(tab_cell.content, CellContent::Char('>'));
    assert_eq!(tab_cell.fg, tab_color);

    // Focus switches drawn fg/bg while text_color() keeps returning the unfocused color.
    field.focus();
    let mut focused_buf = OptimizedBuffer::new(20, 1);
    field.render(&mut focused_buf, 0.0);
    assert_eq!(
        focused_buf.get(0, 0).ok_or("missing focused cell")?.fg,
        focused_fg
    );
    assert_eq!(
        focused_buf.get(15, 0).ok_or("missing focused bg cell")?.bg,
        focused_bg
    );
    assert_eq!(field.text_color(), Some(text_fg));

    // Negative control: blur restores unfocused colors; defaults keep selectable and show_cursor.
    field.blur();
    let mut blurred_buf = OptimizedBuffer::new(20, 1);
    field.render(&mut blurred_buf, 0.0);
    assert_eq!(
        blurred_buf.get(0, 0).ok_or("missing blurred cell")?.fg,
        text_fg
    );
    assert_eq!(
        blurred_buf.get(15, 0).ok_or("missing blurred bg cell")?.bg,
        unfocused_bg
    );
    let defaults = input(20, InputOptions::default());
    assert!(defaults.selectable(), "default input must be selectable");
    assert!(defaults.show_cursor(), "default input must show cursor");
    Ok(())
}

#[test]
fn input_options_wire_min_length_key_bindings_and_aliases() -> Result<(), Box<dyn std::error::Error>>
{
    use crate::input::{KeyCode, KeyEvent, KeyModifiers};
    use crate::retained::{EditBufferRenderable, KeyAliasMap, KeyBinding, TextareaAction};

    let custom_bindings = vec![KeyBinding::new("jump", TextareaAction::BufferHome)];
    let mut custom_aliases = KeyAliasMap::new();
    custom_aliases.insert("jump".to_owned(), "f6".to_owned());

    let mut field = input(
        20,
        InputOptions {
            value: "abc".into(),
            min_length: 4,
            max_length: Some(10),
            key_bindings: custom_bindings.clone(),
            key_alias_map: custom_aliases.clone(),
            ..Default::default()
        },
    );

    assert_eq!(field.min_length(), 4);
    assert_eq!(field.key_bindings(), custom_bindings.as_slice());
    assert_eq!(field.key_alias_map(), &custom_aliases);

    // min_length refuses submit at 3 chars and accepts at 4 chars.
    assert!(!field.submit(), "3 chars must fail min_length=4");
    field.insert("!");
    assert!(field.submit(), "4 chars must pass min_length=4");

    // Key binding + alias from InputOptions works on handle_key_press.
    assert_eq!(field.cursor_offset(), 4);
    assert!(
        field.handle_key_press(&KeyEvent::new(KeyCode::F(6), KeyModifiers::empty())),
        "custom aliased F6 binding must run BufferHome"
    );
    assert_eq!(field.cursor_offset(), 0);

    // Negative controls: default min_length is 0, and min_length > max_length clamps safely.
    let defaults = input(20, InputOptions::default());
    assert_eq!(defaults.min_length(), 0);

    let clamped = input(
        20,
        InputOptions {
            min_length: 12,
            max_length: Some(5),
            ..Default::default()
        },
    );
    assert_eq!(clamped.min_length(), 5);
    Ok(())
}

#[test]
fn textarea_options_wire_scroll_margin_bindings_aliases_and_focus_colors()
-> Result<(), Box<dyn std::error::Error>> {
    use crate::input::{KeyCode, KeyEvent, KeyModifiers};
    use crate::retained::{EditBufferRenderable, KeyAliasMap, KeyBinding, TextareaAction};

    let unfocused_bg = Rgba::from_rgb_u8(12, 22, 32);
    let focused_bg = Rgba::from_rgb_u8(42, 52, 62);
    let unfocused_fg = Rgba::from_rgb_u8(180, 40, 40);
    let focused_fg = Rgba::from_rgb_u8(40, 180, 40);

    let custom_bindings = vec![KeyBinding::new("goend", TextareaAction::BufferEnd)];
    let mut custom_aliases = KeyAliasMap::new();
    custom_aliases.insert("goend".to_owned(), "f7".to_owned());

    let mut area = textarea(
        20,
        4,
        TextareaOptions {
            common: InputOptions {
                value: "alpha\nbeta".into(),
                text_color: Some(unfocused_fg),
                background_color: Some(unfocused_bg),
                focused_background_color: Some(focused_bg),
                focused_text_color: Some(focused_fg),
                selectable: false,
                scroll_margin: 0.3,
                key_bindings: custom_bindings.clone(),
                key_alias_map: custom_aliases.clone(),
                ..Default::default()
            },
            ..Default::default()
        },
    );

    assert!((area.scroll_margin() - 0.3).abs() < 1e-6);
    assert!(!area.selectable(), "selectable=false must propagate");
    assert!(
        !area.should_start_selection(0, 0),
        "selectable=false must refuse mouse selection start"
    );
    assert_eq!(area.focused_background_color(), Some(focused_bg));
    assert_eq!(area.focused_text_color(), Some(focused_fg));
    assert_eq!(area.key_bindings(), custom_bindings.as_slice());
    assert_eq!(area.key_alias_map(), &custom_aliases);

    // Custom binding + alias jumps to buffer end.
    area.set_cursor_offset(0);
    assert!(
        area.handle_key_press(&KeyEvent::new(KeyCode::F(7), KeyModifiers::empty())),
        "custom aliased F7 binding must run BufferEnd"
    );
    assert_eq!(area.cursor_offset(), 10);

    // Focus switches drawn text/bg colors; blur restores them (negative control).
    area.set_cursor_offset(0);
    let mut before = OptimizedBuffer::new(20, 4);
    area.render(&mut before, 0.0);
    assert_eq!(before.get(1, 0).ok_or("missing cell")?.fg, unfocused_fg);
    assert_eq!(before.get(15, 3).ok_or("missing bg cell")?.bg, unfocused_bg);

    area.focus();
    let mut focused = OptimizedBuffer::new(20, 4);
    area.render(&mut focused, 0.0);
    assert_eq!(focused.get(1, 0).ok_or("missing cell")?.fg, focused_fg);
    assert_eq!(focused.get(15, 3).ok_or("missing bg cell")?.bg, focused_bg);

    // Negative control: unbound F8 does not move the cursor.
    assert!(
        !area.handle_key_press(&KeyEvent::new(KeyCode::F(8), KeyModifiers::empty())),
        "unbound F8 must return false"
    );
    assert_eq!(area.cursor_offset(), 0);
    Ok(())
}

#[test]
fn set_selection_fg_and_selection_color_restyle_active_selection_immediately()
-> Result<(), Box<dyn std::error::Error>> {
    use crate::retained::EditBufferRenderable;

    let bg1 = Rgba::from_rgb_u8(20, 40, 120);
    let fg1 = Rgba::from_rgb_u8(220, 220, 50);
    let bg2 = Rgba::from_rgb_u8(120, 30, 60);
    let fg2 = Rgba::from_rgb_u8(80, 240, 180);

    let mut field = input(
        20,
        InputOptions {
            value: "hello world".into(),
            selection_color: Some(bg1),
            selection_fg: Some(fg1),
            ..Default::default()
        },
    );
    let mut area = textarea(
        20,
        3,
        TextareaOptions {
            common: InputOptions {
                value: "hello world".into(),
                selection_color: Some(bg1),
                selection_fg: Some(fg1),
                ..Default::default()
            },
            ..Default::default()
        },
    );

    for editor in [
        &mut field as &mut dyn EditBufferRenderable,
        &mut area as &mut dyn EditBufferRenderable,
    ] {
        // Select "hello" while bg1/fg1 are active.
        editor.set_selection(0, 5);
        let mut first = OptimizedBuffer::new(20, 3);
        editor.render(&mut first, 0.0);
        assert_eq!(first.get(1, 0).ok_or("missing selected cell")?.bg, bg1);
        assert_eq!(first.get(1, 0).ok_or("missing selected cell")?.fg, fg1);

        // Change selection_fg and selection_color WITHOUT clearing or re-selecting.
        editor.set_selection_fg(Some(fg2));
        editor.set_selection_color(Some(bg2));
        let mut restyled = OptimizedBuffer::new(20, 3);
        editor.render(&mut restyled, 0.0);
        let selected = restyled.get(1, 0).ok_or("missing restyled cell")?;
        assert_eq!(selected.bg, bg2);
        assert_eq!(selected.fg, fg2);

        // Negative control: unselected cell at column 7 does not take selection colors.
        let unselected = restyled.get(7, 0).ok_or("missing unselected cell")?;
        assert_ne!(unselected.bg, bg2);
        assert_ne!(unselected.fg, fg2);
    }
    Ok(())
}

#[test]
fn non_latin_kitty_base_code_drives_editor_bindings_end_to_end()
-> Result<(), Box<dyn std::error::Error>> {
    use crate::input::{Event, InputParser, KeyCode, KeyEvent};
    use crate::retained::EditBufferRenderable;

    let mut parser = InputParser::new();
    // Cyrillic 'а' (1072) with Ctrl (5) and Latin 'a' (97) base-layout key -> LineHome.
    let (event, _) = parser.parse(b"\x1b[1072::97;5u")?;
    let Event::Key(ctrl_cyrillic_a) = event else {
        return Err("expected key event from Kitty CSI u".into());
    };
    assert_eq!(ctrl_cyrillic_a.base_code, Some(97));

    let mut field = input(
        20,
        InputOptions {
            value: "hello".into(),
            ..Default::default()
        },
    );
    field.set_cursor_offset(5);
    assert!(
        field.handle_key_press(&ctrl_cyrillic_a),
        "Ctrl+Cyrillic 'а' with base_code 'a' must trigger LineHome"
    );
    assert_eq!(field.cursor_offset(), 0);

    // Negative control: the same Cyrillic key without base_code does not match LineHome.
    field.set_cursor_offset(5);
    let plain_cyrillic = KeyEvent::with_ctrl(KeyCode::Char('а'));
    assert!(
        !field.handle_key_press(&plain_cyrillic),
        "Ctrl+Cyrillic 'а' without base_code must remain unbound"
    );
    assert_eq!(field.cursor_offset(), 5);
    Ok(())
}
