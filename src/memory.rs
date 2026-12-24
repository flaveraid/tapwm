//! Keeps the use of memory low.

/// Have memory go back to the system as soon as large parts of it are no longer in use.
///
/// By default, glibc raises its limit for that each time a program frees a larger part. Whole
/// font files, which are only needed for a moment to paint a name, would then stay in memory.
/// Other C libraries, such as musl, do not do this. Call it before starting any threads.
#[allow(unsafe_code)]
pub fn return_early() {
    #[cfg(target_env = "gnu")]
    {
        /// Where glibc starts out, in bytes. Setting it keeps it there.
        const LARGE: libc::c_int = 128 * 1024;
        // SAFETY: this only changes a setting of the allocator, and takes plain numbers.
        let done = unsafe { libc::mallopt(libc::M_MMAP_THRESHOLD, LARGE) };
        if done == 0 {
            tracing::debug!("could not change how memory is returned");
        }
    }
}
