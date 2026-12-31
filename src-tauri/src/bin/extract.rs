//! `cxmail-extract` runs PDF/DOCX parsing under `sandbox-exec` (`document_text::SANDBOX_PROFILE`),
//! guarding against loops and bombs.
//! Limits: `RLIMIT_CPU` 5 s plus wall-clock kill; 512 MB via a counting allocator (macOS doesn't
//! reliably enforce `RLIMIT_AS`); input `document_text::MAX_BYTES`.
//! `cxmail-extract <name> <mime>`, bytes on stdin, text on stdout; exit 0 ok, 3 no text, else
//! failure.

use std::alloc::{GlobalAlloc, Layout, System};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicUsize, Ordering};

const MEMORY_CAP: usize = 512 * 1024 * 1024;

struct Capped;
static IN_USE: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Capped {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let size = layout.size();
        if IN_USE.fetch_add(size, Ordering::Relaxed) + size > MEMORY_CAP {
            IN_USE.fetch_sub(size, Ordering::Relaxed);
            return std::ptr::null_mut(); // -> handle_alloc_error -> abort
        }
        let p = System.alloc(layout);
        if p.is_null() {
            IN_USE.fetch_sub(size, Ordering::Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout);
        IN_USE.fetch_sub(layout.size(), Ordering::Relaxed);
    }
}

#[global_allocator]
static GLOBAL: Capped = Capped;

fn main() {
    let lim = libc::rlimit { rlim_cur: 5, rlim_max: 6 };
    unsafe {
        libc::setrlimit(libc::RLIMIT_CPU, &lim);
    }
    let mut args = std::env::args().skip(1);
    let (Some(name), Some(mime)) = (args.next(), args.next()) else {
        std::process::exit(2);
    };
    let max = cxmail_lib::email::document_text::MAX_BYTES;
    let mut bytes = Vec::new();
    if std::io::stdin().take(max as u64 + 1).read_to_end(&mut bytes).is_err() || bytes.len() > max {
        std::process::exit(2);
    }
    // The extra argument comes only from an explicit scan action. Sender
    // controlled filenames or MIME types can never select this operation.
    #[cfg(target_os="macos")]
    if args.next().as_deref() == Some("--ocr") {
        unsafe extern "C" {
            fn cxmail_ocr(bytes:*const u8, size:usize) -> i32;
        }
        // SAFETY: the Objective-C bridge reads this bounded buffer synchronously
        // and releases all native objects before returning.
        std::process::exit(unsafe { cxmail_ocr(bytes.as_ptr(),bytes.len()) });
    }
    match cxmail_lib::email::document_text::extract_in_process(&name, &mime, &bytes) {
        Some(text) => {
            let mut out = std::io::stdout().lock();
            if out.write_all(text.as_bytes()).is_err() || out.flush().is_err() {
                std::process::exit(1);
            }
        }
        None => std::process::exit(3),
    }
}
