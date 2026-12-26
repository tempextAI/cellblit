#[cfg(test)]
mod tests {
    use cellblit as opentui;
    use opentui::Error;
    use opentui::buffer::OptimizedBuffer;
    use opentui::renderer::BufferDiff;

    #[test]
    fn test_diff_mismatch_returns_error() {
        let b1 = OptimizedBuffer::new(10, 10);
        let b2 = OptimizedBuffer::new(20, 20);

        match BufferDiff::compute(&b1, &b2) {
            Err(Error::BufferSizeMismatch {
                old_size: (10, 10),
                new_size: (20, 20),
            }) => {}
            Err(other) => panic!("unexpected error: {other:?}"),
            Ok(_) => panic!("size mismatch should be recoverable"),
        }
    }
}
