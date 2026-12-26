//! Standalone wasm32 entry point for additive CPU preview lights.

#[allow(dead_code)] // Only the main renderer uses multiplicative stage lights.
mod light;

use std::cell::RefCell;

const MAX_BYTES: usize = 2 * 1024 * 1024;

thread_local! {
    static BUFFER: RefCell<(Vec<u8>, usize)> = const { RefCell::new((Vec::new(), 0)) };
}

/// One reusable allocation per worker. The pointer is valid until the next reserve.
#[unsafe(no_mangle)]
pub extern "C" fn reserve(len: usize) -> usize {
    if len == 0 || len > MAX_BYTES {
        return 0;
    }
    BUFFER.with_borrow_mut(|(buf, used)| {
        // Linear memory cannot shrink. Avoid reallocating as packet sizes change.
        if buf.is_empty() {
            if buf.try_reserve_exact(MAX_BYTES).is_err() {
                return 0;
            }
            buf.resize(MAX_BYTES, 0);
        }
        *used = len;
        buf.as_mut_ptr() as usize
    })
}

fn rgba_len(width: usize, height: usize) -> usize {
    assert!(width > 0 && height > 0);
    width.checked_mul(height).unwrap().checked_mul(4).unwrap()
}

/// The packed destination tile starts at zero. Source offsets are buffer-relative.
#[unsafe(no_mangle)]
pub extern "C" fn blend(
    offset: usize,
    sw: usize,
    sh: usize,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    alpha: f32,
    dx: usize,
    dy: usize,
    dw: usize,
    dh: usize,
    first_row: usize,
    end_row: usize,
) {
    assert!(first_row < end_row && end_row <= sh);
    let dst_len = rgba_len(dw, dh);
    let src_len = rgba_len(sw, end_row - first_row);
    assert!(dx.checked_add(dw).is_some() && dy.checked_add(dh).is_some());
    assert!(dst_len <= offset);
    let tile = [dx, dy, dw, dh];
    let rect = [x, y, w, h];
    let Some([first, end]) = light::source_rows(tile, rect, alpha, sh) else {
        return;
    };
    assert!(first_row <= first && end <= end_row);
    BUFFER.with_borrow_mut(|(buf, used)| {
        let (dest, source) = buf[..*used].split_at_mut(offset);
        light::blend(
            &mut dest[..dst_len],
            tile,
            &source[..src_len],
            [sw, sh],
            first_row,
            rect,
            light::LightBlend::Additive,
            alpha,
        );
    });
}
