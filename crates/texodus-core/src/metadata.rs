//! Preserve metadata on the staged file. Any failure aborts before the rename.
use std::{fs::File, io, path::Path};
use tempfile::NamedTempFile;

pub fn stage(path: &Path, target: &File) -> io::Result<()> {
    let source = File::open(path)?;
    let metadata = source.metadata()?;
    if metadata.permissions().readonly() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "File is read-only",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, fchown};
        let staged = target.metadata()?;
        if metadata.uid() != staged.uid() || metadata.gid() != staged.gid() {
            fchown(target, Some(metadata.uid()), Some(metadata.gid()))?;
        }
        target.set_permissions(metadata.permissions())?;
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: both descriptors stay open throughout this synchronous call.
        // Exclude DATA and STAT to retain the new contents and modification time.
        let result = unsafe {
            libc::fcopyfile(
                source.as_raw_fd(),
                target.as_raw_fd(),
                std::ptr::null_mut(),
                libc::COPYFILE_ACL | libc::COPYFILE_XATTR,
            )
        };
        if result != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    #[cfg(target_os = "linux")]
    {
        use xattr::FileExt;
        // Includes system.posix_acl_access when the filesystem exposes POSIX ACLs.
        for key in source.list_xattr()? {
            let value = source
                .get_xattr(&key)?
                .ok_or_else(|| io::Error::other("Metadata changed while saving"))?;
            if target.get_xattr(&key)?.as_ref() != Some(&value) {
                target.set_xattr(&key, &value)?;
            }
        }
    }
    #[cfg(windows)]
    let _ = target; // ReplaceFileW merges security information during replacement.
    Ok(())
}

pub fn publish(tmp: NamedTempFile, path: &Path, exists: bool) -> io::Result<()> {
    if !exists {
        return tmp.persist_noclobber(path).map(|_| ()).map_err(|e| e.error);
    }
    #[cfg(not(windows))]
    {
        tmp.persist(path).map(|_| ()).map_err(|e| e.error)
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::ReplaceFileW;
        let temp = tmp.into_temp_path();
        let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
        let dest = wide(path);
        let src = wide(&temp);
        // SAFETY: both paths are NUL-terminated, live buffers. No backup or optional parameters.
        let result = unsafe {
            ReplaceFileW(
                dest.as_ptr(),
                src.as_ptr(),
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if result == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}
