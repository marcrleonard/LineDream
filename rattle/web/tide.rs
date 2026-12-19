// The WebAssembly face of the movie's scene. JavaScript calls `frame(t)` and reads the SVG text it leaves
// at `svg_ptr()`. Built by web/build.sh.

mod scene;

use std::cell::RefCell;

thread_local! {
    static SVG: RefCell<Vec<u8>> = RefCell::new(Vec::new());
}

/// Draws the frame at time `t` in [0, 1) and returns the length of its SVG text.
#[unsafe(no_mangle)]
pub extern "C" fn frame(t: f64) -> usize {
    let text = scene::scene(t).to_svg().into_bytes();
    SVG.with(|svg| {
        let n = text.len();
        *svg.borrow_mut() = text;
        n
    })
}

/// Where the last frame's SVG text starts in memory.
#[unsafe(no_mangle)]
pub extern "C" fn svg_ptr() -> *const u8 {
    SVG.with(|svg| svg.borrow().as_ptr())
}
