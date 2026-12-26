use super::*;

#[test]
fn image_decoders_reject_invalid_inputs() -> Result<(), ImageError> {
    assert!(matches!(
        NativeImage::decode(&[]),
        Err(ImageError::UnsupportedFormat)
    ));
    assert!(matches!(
        NativeImage::load(ImageSource::Rgba {
            width: 1,
            height: 1,
            bytes: vec![]
        }),
        Err(ImageError::RgbaLength {
            expected: 4,
            actual: 0
        })
    ));
    assert!(matches!(
        NativeImage::from_rgba(vec![], 0, 1),
        Err(ImageError::DimensionLimit {
            width: 0,
            height: 1
        })
    ));
    let image = NativeImage::from_rgba(vec![0; 4], 1, 1)?;
    assert!(matches!(
        image.scaled_crop(Crop::full(0, 1), 1, 1),
        Err(ImageError::DimensionLimit {
            width: 0,
            height: 1
        })
    ));
    assert!(matches!(
        validate_encoded_len(&[]),
        Err(ImageError::UnsupportedFormat)
    ));
    assert!(matches!(
        checked_rgba_len(0, 1),
        Err(ImageError::DimensionLimit {
            width: 0,
            height: 1
        })
    ));
    assert!(matches!(
        decode_png(PNG_SIGNATURE),
        Err(ImageError::MalformedData(_))
    ));
    assert!(matches!(
        decode_jpeg(&[0xff, 0xd8]),
        Err(ImageError::MalformedData(_))
    ));
    assert!(matches!(
        decode_webp(b"RIFF\0\0\0\0WEBP"),
        Err(ImageError::MalformedData(_))
    ));
    assert!(matches!(
        decode_gif(b"GIF89a"),
        Err(ImageError::MalformedData(_))
    ));
    assert!(matches!(
        expand_to_rgba(&[], png::ColorType::Indexed),
        Err(ImageError::MalformedData(_))
    ));
    let mut rgba = vec![0; 4];
    assert!(matches!(
        apply_icc(Some(b"not an ICC profile"), &mut rgba),
        Err(ImageError::ColorProfile(_))
    ));
    assert!(matches!(
        apply_orientation(&[], 0, 1, 2),
        Err(ImageError::DimensionLimit {
            width: 0,
            height: 1
        })
    ));
    assert!(matches!(
        scale_bilinear(&[0; 4], 1, 1, Crop::full(0, 1), 1, 1),
        Err(ImageError::DimensionLimit {
            width: 0,
            height: 1
        })
    ));
    Ok(())
}

#[cfg(unix)]
#[test]
fn native_image_load_rejects_non_regular_file_before_reading()
-> Result<(), Box<dyn std::error::Error>> {
    let non_regular = NativeImage::load(ImageSource::Path(std::path::PathBuf::from("/dev/null")));
    assert!(
        matches!(non_regular, Err(ImageError::FileRead { .. })),
        "expected FileRead rejection for non-regular /dev/null, got: {non_regular:?}"
    );

    // Negative control: a valid regular PNG file still loads cleanly.
    let dir = tempfile::tempdir()?;
    let png_path = dir.path().join("pixel.png");
    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, 1, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&[255, 0, 0, 255])?;
    }
    std::fs::write(&png_path, &png_bytes)?;
    let loaded = NativeImage::load(ImageSource::Path(png_path))?;
    assert_eq!((loaded.width(), loaded.height()), (1, 1));
    Ok(())
}
