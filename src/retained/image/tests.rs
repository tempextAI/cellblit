use super::helpers::encode_rgba_png;
use super::options::CellRect;
use super::{ImageRenderable, ImageRenderableError, ImageRenderableOptions};

#[test]
fn image_rendering_rejects_invalid_placement_and_pixels() {
    assert!(matches!(
        ImageRenderable::placement(CellRect {
            x: -1,
            y: 0,
            width: 1,
            height: 1
        }),
        Err(ImageRenderableError::PlacementInvalid)
    ));
    let image = ImageRenderable::new(ImageRenderableOptions::default());
    assert!(matches!(
        image.scaled_pixels(
            CellRect {
                x: 0,
                y: 0,
                width: 1,
                height: 1
            },
            (2, 2)
        ),
        Err(ImageRenderableError::RectUnresolved)
    ));
    assert!(matches!(
        encode_rgba_png(1, 1, &[]),
        Err(ImageRenderableError::PngEncode(_))
    ));
}
