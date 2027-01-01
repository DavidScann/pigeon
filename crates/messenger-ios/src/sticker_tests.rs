use super::*;
use image_webp::WebPDecoder;

fn decoded(bytes: &[u8], width: u32, height: u32) -> Vec<u8> {
    assert_eq!(&bytes[..4], b"RIFF");
    assert_eq!(&bytes[8..16], b"WEBPVP8L");
    assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize + 8, bytes.len());
    let mut decoder = WebPDecoder::new(Cursor::new(bytes)).unwrap();
    assert_eq!(decoder.dimensions(), (width, height));
    assert!(!decoder.is_animated());
    assert!(decoder.exif_metadata().unwrap().is_none());
    assert!(decoder.xmp_metadata().unwrap().is_none());
    let mut pixels = vec![0; decoder.output_buffer_size().unwrap()];
    decoder.read_image(&mut pixels).unwrap();
    if !decoder.has_alpha() {
        pixels.chunks_exact(3).flat_map(|rgb| [rgb[0], rgb[1], rgb[2], 255]).collect()
    } else { pixels }
}

fn converted(rgba: &[u8], width: u32, height: u32, premultiplied: bool) -> Vec<u8> {
    let mut out = vec![0; MAX_WEBP_BYTES];
    let written = unsafe { pigeon_sticker_webp(rgba.as_ptr(), rgba.len(), width, height, premultiplied, out.as_mut_ptr(), out.len()) };
    assert!(written > 0 && written <= MAX_WEBP_BYTES);
    out.truncate(written);
    out
}

#[test]
fn lossless_pixels_keep_channel_order_and_transparency() {
    let pixels = [255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 64, 0, 0, 0, 0];
    let encoded = converted(&pixels, 2, 2, false);
    assert_eq!(decoded(&encoded, 2, 2), pixels);
    assert_eq!(converted(&pixels, 2, 2, false), encoded);
}

#[test]
fn core_graphics_alpha_is_unpremultiplied_with_rounding() {
    let pixels = [120, 60, 30, 128, 0, 64, 0, 64, 1, 0, 1, 1, 0, 0, 0, 0];
    let original = pixels;
    let expected = [239, 120, 60, 128, 0, 255, 0, 64, 255, 0, 255, 1, 0, 0, 0, 0];
    assert_eq!(decoded(&converted(&pixels, 2, 2, true), 2, 2), expected);
    assert_eq!(pixels, original, "the bridge only borrows source pixels");
}

#[test]
fn every_alpha_value_round_trips_after_unpremultiplying() {
    let pixels: Vec<u8> = (0..=255u32).flat_map(|a| [a as u8, (a / 2) as u8, 0, a as u8]).collect();
    let expected: Vec<u8> = (0..=255u32).flat_map(|a| {
        [if a == 0 { 0 } else { 255 }, if a == 0 { 0 } else { ((a / 2 * 255 + a / 2) / a) as u8 }, 0, a as u8]
    }).collect();
    assert_eq!(decoded(&converted(&pixels, 256, 1, true), 256, 1), expected);
}

fn boundary_pixels(width: u32, height: u32) -> Vec<u8> {
    (0..height).flat_map(|y| (0..width).flat_map(move |x| {
        [((x * 37 + y * 17) & 255) as u8, ((x * 19 + y * 43) & 255) as u8,
            ((x ^ y) & 255) as u8, if x % 5 == 0 { 128 } else { 255 }]
    })).collect()
}

#[test]
fn one_pixel_and_the_480_pixel_bound_are_inclusive() {
    for (width, height) in [(1, 1), (480, 1), (1, 480), (480, 480)] {
        let pixels = boundary_pixels(width, height);
        assert_eq!(decoded(&converted(&pixels, width, height, false), width, height), pixels);
    }
}

#[test]
fn malformed_lengths_dimensions_and_capacities_are_rejected_before_borrowing() {
    let pixels = [10, 20, 30, 255];
    let mut out = [0xa5; 64];
    for (length, width, height, capacity) in [(0, 1, 1, 64), (3, 1, 1, 64), (5, 1, 1, 64),
        (usize::MAX, 1, 1, 64), (4, 0, 1, 64), (4, 1, 0, 64), (4, 481, 1, 64),
        (4, 1, 481, 64), (4, u32::MAX, u32::MAX, 64), (4, 1, 1, 0),
        (4, 1, 1, MAX_WEBP_BYTES + 1), (4, 1, 1, usize::MAX)] {
        assert_eq!(unsafe { pigeon_sticker_webp(pixels.as_ptr(), length, width, height, false, out.as_mut_ptr(), capacity) }, 0);
        assert_eq!(out, [0xa5; 64], "invalid scalars must not touch output");
    }
    assert_eq!(unsafe { pigeon_sticker_webp(std::ptr::null(), 4, 1, 1, false, out.as_mut_ptr(), out.len()) }, 0);
    assert_eq!(unsafe { pigeon_sticker_webp(pixels.as_ptr(), 4, 1, 1, false, std::ptr::null_mut(), out.len()) }, 0);
}

#[test]
fn invalid_premultiplication_overlap_and_short_output_do_not_escape() {
    for pixels in [[200, 0, 0, 128], [1, 0, 0, 0]] {
        let mut out = [0xa5; 64];
        assert_eq!(unsafe { pigeon_sticker_webp(pixels.as_ptr(), 4, 1, 1, true, out.as_mut_ptr(), out.len()) }, 0);
        assert_eq!(out, [0; 64]);
    }
    let mut overlapping = [0xa5; 64];
    let pointer = overlapping.as_mut_ptr();
    for output in [pointer, unsafe { pointer.add(1) }] {
        assert_eq!(unsafe { pigeon_sticker_webp(pointer, 4, 1, 1, false, output, 32) }, 0);
        assert_eq!(overlapping, [0xa5; 64]);
    }
    let pixels = [10, 20, 30, 255];
    let mut guarded = [0xa5; 5];
    assert_eq!(unsafe { pigeon_sticker_webp(pixels.as_ptr(), 4, 1, 1, false, guarded.as_mut_ptr().add(1), 3) }, 0);
    assert_eq!(guarded, [0xa5, 0, 0, 0, 0xa5]);
    let encoded = converted(&pixels, 1, 1, false);
    let mut exact = vec![0; encoded.len()];
    assert_eq!(unsafe { pigeon_sticker_webp(pixels.as_ptr(), 4, 1, 1, false, exact.as_mut_ptr(), exact.len()) }, encoded.len());
    assert_eq!(exact, encoded);
}

#[test]
#[ignore = "run by apps/ios/HostTests/StickerPixels.sh with actual Swift/C fixtures"]
fn swift_and_c_encoded_output_decodes_to_exact_rgba() {
    let root = std::path::PathBuf::from(std::env::var_os("PIGEON_STICKER_FIXTURES").expect("StickerPixels.sh supplies the synthetic fixture directory"));
    let fixtures = [
        ("swift-straight", 2, 2, vec![255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 64, 0, 0, 0, 0]),
        ("swift-premultiplied", 2, 2, vec![239, 120, 60, 128, 0, 255, 0, 64, 255, 0, 255, 1, 0, 0, 0, 0]),
        ("swift-imageio", 2, 2, vec![239, 120, 60, 128, 0, 255, 0, 64, 255, 0, 255, 1, 0, 0, 0, 0]),
        ("swift-boundary", 480, 480, boundary_pixels(480, 480)),
        ("c-premultiplied", 3, 1, vec![128, 64, 0, 128, 11, 22, 33, 255, 0, 0, 0, 0]),
    ];
    for (name, width, height, expected) in fixtures {
        let bytes = std::fs::read(root.join(format!("{name}.webp"))).unwrap();
        assert!(bytes.len() <= MAX_WEBP_BYTES);
        assert_eq!(decoded(&bytes, width, height), expected, "{name}: encoded pixels");
        // An independent host decoder can compare against these expected pixels as well.
        std::fs::write(root.join(format!("{name}.rgba")), expected).unwrap();
    }
}
