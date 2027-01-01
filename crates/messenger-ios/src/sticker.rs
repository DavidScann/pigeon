//! A bounded pixel-only encoder. Decoding, orientation and file ownership stay in Swift.

use image_webp::{ColorType, WebPEncoder};
use std::{borrow::Cow, io::Cursor, panic::{AssertUnwindSafe, catch_unwind}};

const MAX_SIDE: u32 = 480;
const MAX_WEBP_BYTES: usize = 8 * 1024 * 1024;

fn rgba_length(width: u32, height: u32) -> Option<usize> {
    if !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height) { return None; }
    (width as usize).checked_mul(height as usize)?.checked_mul(4)
}

fn encode(rgba: &[u8], width: u32, height: u32, premultiplied: bool, out: &mut [u8]) -> Option<usize> {
    let mut pixels = Cow::Borrowed(rgba);
    if premultiplied {
        // WebP uses straight alpha. Integer rounding avoids dark fringes on translucent edges.
        for pixel in pixels.to_mut().chunks_exact_mut(4) {
            let alpha = u32::from(pixel[3]);
            for channel in &mut pixel[..3] {
                if u32::from(*channel) > alpha { return None; }
                *channel = if alpha == 0 { 0 } else { ((u32::from(*channel) * 255 + alpha / 2) / alpha) as u8 };
            }
        }
    }
    let mut writer = Cursor::new(out);
    // The default encoder is lossless; there is no platform encoder or lossy fallback.
    WebPEncoder::new(&mut writer).encode(&pixels, width, height, ColorType::Rgba8).ok()?;
    usize::try_from(writer.position()).ok()
}

/// Losslessly encodes bounded raw RGBA into a caller-owned WebP buffer. See pigeon.h.
///
/// # Safety
/// For an otherwise valid request, rgba must have length readable bytes and out must have
/// capacity writable bytes, borrowed exclusively for this call. The buffers must not overlap.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pigeon_sticker_webp(
    rgba: *const u8, length: usize, width: u32, height: u32, premultiplied: bool,
    out: *mut u8, capacity: usize,
) -> usize {
    // Check every scalar before borrowing either pointer, including overflow and overlap.
    if rgba.is_null() || out.is_null() || rgba_length(width, height) != Some(length)
        || capacity == 0 || capacity > MAX_WEBP_BYTES { return 0; }
    let (Some(input_end), Some(output_end)) = ((rgba as usize).checked_add(length), (out as usize).checked_add(capacity)) else { return 0; };
    if (rgba as usize) < output_end && (out as usize) < input_end { return 0; }
    // SAFETY: lengths are bounded above, the buffers do not overlap, and the caller supplies
    // valid memory. No pointer or borrowed slice escapes this synchronous call.
    let rgba = unsafe { std::slice::from_raw_parts(rgba, length) };
    let out = unsafe { std::slice::from_raw_parts_mut(out, capacity) };
    let written = catch_unwind(AssertUnwindSafe(|| encode(rgba, width, height, premultiplied, out)))
        .ok().flatten().unwrap_or(0);
    if written == 0 { out.fill(0); }
    written
}

#[cfg(test)]
#[path = "sticker_tests.rs"]
mod tests;
