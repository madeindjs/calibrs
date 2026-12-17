//! Flushing written files to storage.

use std::fs::File;
use std::io;

/// Flush `file` to storage before it is renamed over an original.
///
/// On macOS, [`File::sync_all`] uses `F_FULLFSYNC`, which network file systems
/// such as SMB reject with `ENOTSUP`. Fall back to a plain `fsync` there: it
/// still hands the data to the server, which is the best those mounts offer.
pub(crate) fn sync_file(file: &File) -> io::Result<()> {
    let result = file.sync_all();
    #[cfg(target_vendor = "apple")]
    if matches!(&result, Err(e) if e.raw_os_error() == Some(libc::ENOTSUP)) {
        use std::os::fd::AsRawFd;
        // SAFETY: the descriptor is owned by `file`, which outlives the call.
        if unsafe { libc::fsync(file.as_raw_fd()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        return Ok(());
    }
    result
}
