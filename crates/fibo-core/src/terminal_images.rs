//! Kitty graphics: pictures a program sends inline (`ESC _G … ESC \`), as Ghostty, Kitty
//! and WezTerm draw them. The daemon's copy answers the protocol's queries and replies;
//! each display's copy keeps the pixels the window draws.
use libghostty_vt::{Terminal, kitty::graphics};
use std::{cell::Cell, io};

/// Decoded pixels one terminal keeps for both screens; past it the oldest images go.
/// A 1024×1024 picture decodes to 4 MiB.
const STORAGE_BYTES: u64 = 64 << 20;

/// Only the direct medium: the bytes arrive in the stream itself. A file, temporary file
/// or shared memory names something on the machine the program runs on, which is not
/// the one drawing when this terminal is another machine's.
pub(super) fn enable(terminal: &mut Terminal<'static, 'static>) -> io::Result<()> {
    terminal
        .set_kitty_image_storage_limit(STORAGE_BYTES)
        .and_then(|t| t.set_kitty_image_from_file_allowed(false))
        .and_then(|t| t.set_kitty_image_temp_file_dir(None))
        .and_then(|t| t.set_kitty_image_from_shared_mem_allowed(false))
        .map(|_| ())
        .map_err(io::Error::other)
}

thread_local! {
    static DECODER: Cell<bool> = const { Cell::new(false) };
}

/// libghostty keeps its PNG decoder per thread; a terminal decodes on whichever thread
/// feeds it, so each feeding thread installs one before its first write.
pub(super) fn ensure_decoder() {
    DECODER.with(|installed| {
        if !installed.get() {
            installed.set(
                graphics::set_png_decoder(Some(Box::new(graphics::RustPngDecoder::new()))).is_ok(),
            );
        }
    });
}

#[cfg(test)]
#[path = "terminal_images_tests.rs"]
mod tests;
