#[cfg(test)]
mod tests {
    use cellblit as opentui;
    use opentui::ansi::AnsiWriter;
    use opentui::buffer::OptimizedBuffer;
    use opentui::cell::CellContent;
    use opentui::grapheme_pool::GraphemePool;
    use opentui::style::Style;

    #[test]
    fn test_draw_text_consistency() -> Result<(), Box<dyn std::error::Error>> {
        // Case 1: draw_text (Fast path for ASCII)
        let mut buf1 = OptimizedBuffer::new(10, 1);
        buf1.draw_text(0, 0, "A\tB", Style::NONE);

        // Case 2: draw_text_with_pool (Standard path, even for ASCII if pool is used)
        // Note: draw_text_with_pool uses graphemes(true) which handles ASCII too.
        let mut buf2 = OptimizedBuffer::new(10, 1);
        let mut pool = GraphemePool::new();
        buf2.draw_text_with_pool(&mut pool, 0, 0, "A\tB", Style::NONE);

        // Both paths draw the tab as two spaces, as upstream does
        //, so 'B' lands at column 3.
        for buf in [&buf1, &buf2] {
            assert_eq!(
                buf.get(0, 0).ok_or("cell (0, 0) in bounds")?.content,
                CellContent::Char('A')
            );
            assert_eq!(
                buf.get(1, 0).ok_or("cell (1, 0) in bounds")?.content,
                CellContent::Char(' ')
            );
            assert_eq!(
                buf.get(2, 0).ok_or("cell (2, 0) in bounds")?.content,
                CellContent::Char(' ')
            );
            assert_eq!(
                buf.get(3, 0).ok_or("cell (3, 0) in bounds")?.content,
                CellContent::Char('B')
            );
        }
        Ok(())
    }

    #[test]
    fn test_draw_text_default_keeps_zwj_renderable() -> Result<(), Box<dyn std::error::Error>> {
        let mut buffer = OptimizedBuffer::new(8, 1);
        buffer.draw_text(0, 0, "👨‍👩‍👧", Style::NONE);

        let cell = buffer.get(0, 0).ok_or("cell (0, 0) in bounds")?;
        let CellContent::Grapheme(id) = cell.content else {
            return Err("expected grapheme cell at (0, 0)".into());
        };
        assert!(!id.is_placeholder());
        assert!(id.is_global());
        assert_eq!(id.width(), 2);
        assert_eq!(
            buffer.get(1, 0).ok_or("cell (1, 0) in bounds")?.content,
            CellContent::Continuation
        );
        assert_eq!(
            buffer.get(2, 0).ok_or("cell (2, 0) in bounds")?.content,
            CellContent::Empty
        );

        let mut output = Vec::new();
        let mut writer = AnsiWriter::new(&mut output);
        writer.write_cell_with_pool(cell, &GraphemePool::new());
        writer.flush()?;

        let rendered = String::from_utf8(output)?;
        assert!(rendered.contains("👨‍👩‍👧"));
        Ok(())
    }
}
