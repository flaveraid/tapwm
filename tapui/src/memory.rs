//! Gives memory back to the system.

/// Pictures are large and come and go. glibc keeps their memory for the next ones, so it would
/// never get less again. Call this when nothing is likely to happen for a while.
#[allow(unsafe_code)]
pub fn give_back() {
    #[cfg(target_env = "gnu")]
    // SAFETY: this has no conditions, and only touches memory that is not in use.
    unsafe {
        libc::malloc_trim(0);
    }
}
