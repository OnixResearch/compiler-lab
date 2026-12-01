use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::io::Read;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

/// A regular CACHEDIR.TAG with the standard signature identifies a cache directory.
pub fn has_cache_tag(directory: &Path) -> bool {
    const SIGNATURE: &[u8] = b"Signature: 8a477f597d28d172789f06886806bc55";
    let path = directory.join("CACHEDIR.TAG");
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(not(unix))]
    if !path.symlink_metadata().is_ok_and(|meta| meta.is_file()) {
        return false;
    }
    options.open(path).is_ok_and(|mut file| {
        let mut prefix = [0; SIGNATURE.len()];
        file.metadata().is_ok_and(|meta| meta.is_file())
            && file.read_exact(&mut prefix).is_ok()
            && prefix == SIGNATURE
    })
}

/// Defaults: 2 GiB maximum storage and 1 GiB minimum free space.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct StorageLimits {
    pub max_bytes: u64,
    pub min_free_bytes: u64,
}

impl Default for StorageLimits {
    fn default() -> Self {
        Self {
            max_bytes: 2 * 1024 * 1024 * 1024,
            min_free_bytes: 1024 * 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct StorageUsage {
    pub used_bytes: u64,
    pub free_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct StorageLimitError {
    pub usage: StorageUsage,
    pub limits: StorageLimits,
}

impl fmt::Display for StorageLimitError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "The storage budget stopped the command: used {} bytes, maximum {} bytes, free {} bytes, minimum free {} bytes.",
            self.usage.used_bytes,
            self.limits.max_bytes,
            self.usage.free_bytes,
            self.limits.min_free_bytes,
        )
    }
}

impl std::error::Error for StorageLimitError {}

/// A polling budget, not an operating-system disk quota.
/// Only regular file lengths count. Symbolic links do not add target bytes.
#[derive(Debug, Clone)]
pub struct StorageBudget {
    root: PathBuf,
    supplied_root: PathBuf,
    limits: StorageLimits,
    #[cfg(unix)]
    directory: std::sync::Arc<std::fs::File>,
    #[cfg(unix)]
    root_identity: (u64, u64),
}

impl StorageBudget {
    /// Anchor an existing directory with a nonzero maximum and one canonical path resolution.
    pub fn new(root: &Path, limits: StorageLimits) -> Result<Self> {
        ensure!(
            limits.max_bytes > 0,
            "Maximum storage bytes must exceed zero"
        );
        let supplied_root = std::path::absolute(root)
            .with_context(|| format!("Resolve storage root {}", root.display()))?;
        let root = root
            .canonicalize()
            .with_context(|| format!("Resolve storage root {}", root.display()))?;
        #[cfg(unix)]
        {
            let directory = unix::open_root(&root)?;
            let metadata = directory
                .metadata()
                .context("Read anchored storage root metadata")?;
            Ok(Self {
                root,
                supplied_root,
                limits,
                directory: std::sync::Arc::new(directory),
                root_identity: (metadata.dev(), metadata.ino()),
            })
        }
        #[cfg(not(unix))]
        {
            let _ = (root, supplied_root, limits);
            anyhow::bail!("Storage accounting needs Unix filesystem support")
        }
    }

    /// Accept exact limits and return filesystem errors without a zero-usage substitute.
    pub fn check(&self) -> Result<StorageUsage> {
        let usage = self.usage()?;
        check_usage(usage, self.limits)
    }

    /// Count logical bytes and read available bytes with `fstatvfs`.
    /// Files that disappear during the count do not cause an error.
    pub fn usage(&self) -> Result<StorageUsage> {
        #[cfg(unix)]
        {
            let usage = unix::usage(&self.directory)
                .with_context(|| format!("Account storage under {}", self.root.display()))?;
            let metadata = std::fs::symlink_metadata(&self.root)
                .with_context(|| format!("Read storage root {}", self.root.display()))?;
            ensure!(
                metadata.is_dir() && (metadata.dev(), metadata.ino()) == self.root_identity,
                "The storage root changed"
            );
            Ok(usage)
        }
        #[cfg(not(unix))]
        {
            anyhow::bail!("Storage accounting needs Unix filesystem support")
        }
    }

    #[cfg(unix)]
    pub(crate) fn create_stdout(&self, path: &Path) -> Result<std::fs::File> {
        let relative = relative_target(&self.root, &self.supplied_root, path)?;
        unix::create_stdout(&self.directory, relative)
            .with_context(|| format!("Create command output {}", path.display()))
    }

    /// Remove an owned file without traversal through symbolic links.
    /// An absent file needs no action. Directories remain unchanged.
    #[cfg(unix)]
    pub fn remove_file(&self, path: &Path) -> Result<()> {
        let relative = relative_target(&self.root, &self.supplied_root, path)?;
        unix::remove_file(&self.directory, &relative)
            .with_context(|| format!("Remove owned file {}", path.display()))
    }
}

fn check_usage(usage: StorageUsage, limits: StorageLimits) -> Result<StorageUsage> {
    if usage.used_bytes > limits.max_bytes || usage.free_bytes < limits.min_free_bytes {
        return Err(StorageLimitError { usage, limits }.into());
    }
    Ok(usage)
}

fn relative_target(root: &Path, supplied_root: &Path, target: &Path) -> Result<PathBuf> {
    let target = std::path::absolute(target)
        .with_context(|| format!("Resolve owned path {}", target.display()))?;
    let relative = target
        .strip_prefix(root)
        .or_else(|_| target.strip_prefix(supplied_root))
        .with_context(|| {
            format!(
                "Owned path {} is outside {}",
                target.display(),
                root.display()
            )
        })?;
    ensure!(
        relative
            .components()
            .all(|part| matches!(part, Component::Normal(_))),
        "Owned paths must not contain parent or root components"
    );
    ensure!(
        !relative.as_os_str().is_empty(),
        "The storage root is not an owned target"
    );
    Ok(relative.to_path_buf())
}

/// Remove one owned tree without traversal through symbolic links.
/// The target must be below the root. An absent target needs no action.
pub fn remove_owned_tree(root: &Path, target: &Path) -> Result<()> {
    let budget = StorageBudget::new(root, StorageLimits::default())?;
    let relative = relative_target(&budget.root, &budget.supplied_root, target)?;
    #[cfg(unix)]
    {
        unix::remove_owned_tree(&budget.directory, &relative)
            .with_context(|| format!("Remove owned tree {}", target.display()))
    }
    #[cfg(not(unix))]
    {
        let _ = relative;
        anyhow::bail!("Owned tree removal needs Unix filesystem support")
    }
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::ffi::{CStr, CString};
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::mem::MaybeUninit;
    use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, RawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::OpenOptionsExt;

    pub(super) fn open_root(path: &Path) -> Result<File> {
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(path)
            .with_context(|| format!("Open storage root {}", path.display()))
    }

    fn open_directory(parent: RawFd, name: &CStr) -> io::Result<File> {
        let descriptor = unsafe {
            libc::openat(
                parent,
                name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if descriptor < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(unsafe { File::from_raw_fd(descriptor) })
        }
    }

    fn metadata(parent: RawFd, name: &CStr) -> io::Result<libc::stat> {
        let mut metadata = MaybeUninit::uninit();
        let result = unsafe {
            libc::fstatat(
                parent,
                name.as_ptr(),
                metadata.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if result < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(unsafe { metadata.assume_init() })
        }
    }

    struct Directory(*mut libc::DIR);

    impl Directory {
        fn open(parent: RawFd) -> io::Result<Self> {
            let file = open_directory(parent, c".")?;
            let descriptor = file.into_raw_fd();
            let directory = unsafe { libc::fdopendir(descriptor) };
            if directory.is_null() {
                let error = io::Error::last_os_error();
                unsafe { libc::close(descriptor) };
                Err(error)
            } else {
                Ok(Self(directory))
            }
        }

        fn next(&mut self) -> io::Result<Option<&CStr>> {
            unsafe { *errno() = 0 };
            let entry = unsafe { libc::readdir(self.0) };
            if entry.is_null() {
                let error = io::Error::last_os_error();
                return if error.raw_os_error() == Some(0) {
                    Ok(None)
                } else {
                    Err(error)
                };
            }
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
            Ok(Some(name))
        }
    }

    impl Drop for Directory {
        fn drop(&mut self) {
            unsafe { libc::closedir(self.0) };
        }
    }

    fn errno() -> *mut libc::c_int {
        #[cfg(any(target_os = "linux", target_os = "emscripten", target_os = "hurd"))]
        unsafe {
            libc::__errno_location()
        }
        #[cfg(any(
            target_vendor = "apple",
            target_os = "freebsd",
            target_os = "dragonfly"
        ))]
        unsafe {
            libc::__error()
        }
        #[cfg(any(target_os = "android", target_os = "netbsd", target_os = "openbsd"))]
        unsafe {
            libc::__errno()
        }
        #[cfg(any(target_os = "solaris", target_os = "illumos"))]
        unsafe {
            libc::___errno()
        }
    }

    pub(super) fn count(directory: &File) -> Result<u64> {
        let mut entries = match Directory::open(directory.as_raw_fd()) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(error).context("Read storage directory"),
        };
        let mut bytes = 0_u64;
        while let Some(name) = entries.next().context("Read storage directory entry")? {
            if name.to_bytes() == b"." || name.to_bytes() == b".." {
                continue;
            }
            let metadata = match metadata(directory.as_raw_fd(), name) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error).context("Read storage entry metadata"),
            };
            let entry_bytes = match metadata.st_mode & libc::S_IFMT {
                libc::S_IFREG => {
                    u64::try_from(metadata.st_size).context("Invalid logical file size")?
                }
                libc::S_IFDIR => {
                    let child = match open_directory(directory.as_raw_fd(), name) {
                        Ok(child) => child,
                        Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                        Err(error) => return Err(error).context("Open storage subdirectory"),
                    };
                    count(&child)?
                }
                _ => 0,
            };
            bytes = bytes
                .checked_add(entry_bytes)
                .context("Logical storage size overflow")?;
        }
        Ok(bytes)
    }

    pub(super) fn usage(directory: &File) -> Result<StorageUsage> {
        let used_bytes = count(directory)?;
        let mut filesystem = MaybeUninit::uninit();
        let result = unsafe { libc::fstatvfs(directory.as_raw_fd(), filesystem.as_mut_ptr()) };
        if result < 0 {
            return Err(io::Error::last_os_error()).context("Read filesystem available bytes");
        }
        let filesystem = unsafe { filesystem.assume_init() };
        let free_bytes = u128::from(filesystem.f_bavail)
            .checked_mul(u128::from(filesystem.f_frsize))
            .and_then(|bytes| u64::try_from(bytes).ok())
            .context("Available filesystem size overflow")?;
        Ok(StorageUsage {
            used_bytes,
            free_bytes,
        })
    }

    fn parent_directory(root: &File, relative: &Path) -> Result<Option<(File, CString)>> {
        let mut directory = open_directory(root.as_raw_fd(), c".").context("Open owned root")?;
        let mut components = relative.components().peekable();
        while let Some(component) = components.next() {
            let name =
                CString::new(component.as_os_str().as_bytes()).context("Invalid owned path")?;
            if components.peek().is_none() {
                return Ok(Some((directory, name)));
            }
            directory = match open_directory(directory.as_raw_fd(), &name) {
                Ok(directory) => directory,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(error) => {
                    return Err(error).context("Open owned path ancestor without symbolic links");
                }
            };
        }
        anyhow::bail!("The storage root is not an owned target")
    }

    pub(super) fn create_stdout(root: &File, relative: PathBuf) -> Result<File> {
        let (parent, name) =
            parent_directory(root, &relative)?.context("Command output parent is absent")?;
        let descriptor = unsafe {
            libc::openat(
                parent.as_raw_fd(),
                name.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o666 as libc::c_uint,
            )
        };
        if descriptor < 0 {
            return Err(io::Error::last_os_error())
                .context("Open command output without symbolic links");
        }
        Ok(unsafe { File::from_raw_fd(descriptor) })
    }

    fn unlink(parent: RawFd, name: &CStr, flags: libc::c_int) -> Result<()> {
        if unsafe { libc::unlinkat(parent, name.as_ptr(), flags) } < 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::NotFound {
                return Err(error).context("Remove owned entry");
            }
        }
        Ok(())
    }

    pub(super) fn remove_file(root: &File, relative: &Path) -> Result<()> {
        let Some((parent, name)) = parent_directory(root, relative)? else {
            return Ok(());
        };
        unlink(parent.as_raw_fd(), &name, 0)
    }

    fn remove_contents(directory: &File) -> Result<()> {
        let mut entries = Directory::open(directory.as_raw_fd()).context("Read owned directory")?;
        while let Some(name) = entries.next().context("Read owned directory entry")? {
            if name.to_bytes() == b"." || name.to_bytes() == b".." {
                continue;
            }
            let metadata = match metadata(directory.as_raw_fd(), name) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error).context("Read owned entry metadata"),
            };
            if metadata.st_mode & libc::S_IFMT == libc::S_IFDIR {
                let child = match open_directory(directory.as_raw_fd(), name) {
                    Ok(child) => child,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                    Err(error) => return Err(error).context("Open owned subdirectory"),
                };
                remove_contents(&child)?;
                unlink(directory.as_raw_fd(), name, libc::AT_REMOVEDIR)?;
            } else {
                unlink(directory.as_raw_fd(), name, 0)?;
            }
        }
        Ok(())
    }

    pub(super) fn remove_owned_tree(root: &File, relative: &Path) -> Result<()> {
        let Some((parent, name)) = parent_directory(root, relative)? else {
            return Ok(());
        };
        let metadata = match metadata(parent.as_raw_fd(), &name) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error).context("Read owned target metadata"),
        };
        ensure!(
            metadata.st_mode & libc::S_IFMT == libc::S_IFDIR,
            "Owned target must be a directory, not a symbolic link or file"
        );
        let directory = match open_directory(parent.as_raw_fd(), &name) {
            Ok(directory) => directory,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error).context("Open owned target without symbolic links"),
        };
        remove_contents(&directory)?;
        unlink(parent.as_raw_fd(), &name, libc::AT_REMOVEDIR)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    fn limits(max_bytes: u64, min_free_bytes: u64) -> StorageLimits {
        StorageLimits {
            max_bytes,
            min_free_bytes,
        }
    }

    #[test]
    fn the_stop_text_names_each_byte_limit() {
        let error = StorageLimitError {
            usage: StorageUsage {
                used_bytes: 236,
                free_bytes: 3423051776,
            },
            limits: limits(2147483648, 104857600000000),
        };
        assert_eq!(
            error.to_string(),
            "The storage budget stopped the command: used 236 bytes, maximum 2147483648 bytes, free 3423051776 bytes, minimum free 104857600000000 bytes."
        );
    }

    #[test]
    fn exact_byte_boundaries_are_inclusive() {
        for (used_bytes, free_bytes, accepted) in [
            (10, 20, true),
            (9, 20, true),
            (10, 21, true),
            (11, 20, false),
            (10, 19, false),
        ] {
            let result = check_usage(
                StorageUsage {
                    used_bytes,
                    free_bytes,
                },
                limits(10, 20),
            );
            assert_eq!(result.is_ok(), accepted);
            if let Err(error) = result {
                let error = error.downcast_ref::<StorageLimitError>().unwrap();
                assert_eq!(error.usage.used_bytes, used_bytes);
                assert_eq!(error.usage.free_bytes, free_bytes);
                assert_eq!(error.limits.max_bytes, 10);
                assert_eq!(error.limits.min_free_bytes, 20);
            }
        }
    }

    #[test]
    fn zero_maximum_is_invalid() {
        let root = tempfile::tempdir().unwrap();
        assert!(StorageBudget::new(root.path(), limits(0, 0)).is_err());
    }

    #[test]
    fn logical_lengths_include_sparse_files_at_the_exact_limit() {
        let root = tempfile::tempdir().unwrap();
        let file = fs::File::create(root.path().join("sparse")).unwrap();
        file.set_len(4096).unwrap();
        let budget = StorageBudget::new(root.path(), limits(4096, 0)).unwrap();
        assert_eq!(budget.check().unwrap().used_bytes, 4096);
        assert_eq!(budget.check().unwrap().used_bytes, 4096);
        file.set_len(4097).unwrap();
        assert!(budget.check().unwrap_err().is::<StorageLimitError>());
    }

    #[test]
    fn symbolic_links_do_not_add_target_bytes() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("large"), [1; 1024]).unwrap();
        fs::write(root.path().join("owned"), [2; 7]).unwrap();
        symlink(outside.path(), root.path().join("directory-link")).unwrap();
        symlink(outside.path().join("large"), root.path().join("file-link")).unwrap();
        symlink(root.path(), root.path().join("cycle")).unwrap();
        symlink(root.path().join("absent"), root.path().join("broken")).unwrap();
        let budget = StorageBudget::new(root.path(), limits(7, 0)).unwrap();
        assert_eq!(budget.check().unwrap().used_bytes, 7);
    }

    #[test]
    fn accounting_errors_remain_visible() {
        let root = tempfile::tempdir().unwrap();
        let budget = StorageBudget::new(root.path(), limits(1, 0)).unwrap();
        let file = fs::File::create(root.path().join("overflow")).unwrap();
        file.set_len(2).unwrap();
        let error = budget.check().unwrap_err();
        let error = error.downcast_ref::<StorageLimitError>().unwrap();
        assert_eq!(error.usage.used_bytes, 2);
        assert_eq!(budget.usage().unwrap().used_bytes, 2);
    }

    #[test]
    fn non_directory_accounting_errors_are_not_zero_usage() {
        let root = tempfile::tempdir().unwrap();
        let file = fs::File::create(root.path().join("file")).unwrap();
        let error = unix::usage(&file).unwrap_err();
        let error = error.downcast_ref::<std::io::Error>().unwrap();
        assert_eq!(error.raw_os_error(), Some(libc::ENOTDIR));
    }

    #[test]
    fn removed_child_after_open_does_not_abort_accounting() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("retained"), [1; 7]).unwrap();
        let child_path = root.path().join("child");
        fs::create_dir(&child_path).unwrap();
        let child = unix::open_root(&child_path).unwrap();
        fs::remove_dir(&child_path).unwrap();
        assert_eq!(unix::count(&child).unwrap(), 0);
        let budget = StorageBudget::new(root.path(), limits(7, 0)).unwrap();
        assert_eq!(budget.check().unwrap().used_bytes, 7);
    }

    #[test]
    fn removed_root_remains_an_accounting_error() {
        let root = tempfile::tempdir().unwrap();
        let budget = StorageBudget::new(root.path(), limits(1, 0)).unwrap();
        fs::remove_dir(root.path()).unwrap();
        let error = budget.usage().unwrap_err();
        let error = error.downcast_ref::<std::io::Error>().unwrap();
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    }

    #[test]
    fn replacement_root_remains_an_accounting_error() {
        let root = tempfile::tempdir().unwrap();
        let budget = StorageBudget::new(root.path(), limits(1024, 0)).unwrap();
        fs::remove_dir(root.path()).unwrap();
        fs::create_dir(root.path()).unwrap();
        fs::write(root.path().join("replacement"), [1; 7]).unwrap();
        assert!(budget.check().is_err());
    }

    #[test]
    fn output_cannot_escape_through_symbolic_links() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let evidence = outside.path().join("evidence");
        fs::write(&evidence, "retain").unwrap();
        symlink(outside.path(), root.path().join("ancestor")).unwrap();
        symlink(&evidence, root.path().join("target")).unwrap();
        let budget = StorageBudget::new(root.path(), limits(1024, 0)).unwrap();
        assert!(
            budget
                .create_stdout(&root.path().join("ancestor/evidence"))
                .is_err()
        );
        assert!(budget.create_stdout(&root.path().join("target")).is_err());
        assert!(budget.create_stdout(&evidence).is_err());
        assert!(
            budget
                .create_stdout(&root.path().join("../escape"))
                .is_err()
        );
        assert_eq!(fs::read_to_string(evidence).unwrap(), "retain");
    }

    #[test]
    fn owned_cleanup_rejects_root_outside_and_symbolic_links() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::create_dir(outside.path().join("target")).unwrap();
        symlink(outside.path(), root.path().join("ancestor")).unwrap();
        symlink(outside.path().join("target"), root.path().join("target")).unwrap();
        assert!(remove_owned_tree(root.path(), root.path()).is_err());
        assert!(remove_owned_tree(root.path(), outside.path()).is_err());
        assert!(remove_owned_tree(root.path(), &root.path().join("ancestor/target")).is_err());
        assert!(remove_owned_tree(root.path(), &root.path().join("target")).is_err());
        assert!(outside.path().join("target").is_dir());
    }

    #[test]
    fn owned_cleanup_retains_external_files_and_accepts_absent_targets() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("evidence"), "retain").unwrap();
        let target = root.path().join("target");
        fs::create_dir_all(target.join("nested")).unwrap();
        fs::write(target.join("nested/object"), "remove").unwrap();
        symlink(outside.path(), target.join("external")).unwrap();
        remove_owned_tree(root.path(), &target).unwrap();
        remove_owned_tree(root.path(), &target).unwrap();
        remove_owned_tree(root.path(), &target.join("absent")).unwrap();
        assert!(!target.exists());
        assert_eq!(
            fs::read_to_string(outside.path().join("evidence")).unwrap(),
            "retain"
        );
    }

    #[test]
    fn owned_file_cleanup_preserves_directory_and_link_boundaries() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let external = outside.path().join("evidence");
        fs::write(&external, b"retain").unwrap();
        symlink(outside.path(), root.path().join("ancestor")).unwrap();
        symlink(&external, root.path().join("link")).unwrap();
        fs::create_dir(root.path().join("directory")).unwrap();
        let owned = root.path().join("partial");
        fs::write(&owned, b"partial copy").unwrap();
        let budget = StorageBudget::new(root.path(), limits(1024, 0)).unwrap();
        assert!(
            budget
                .remove_file(&root.path().join("ancestor/evidence"))
                .is_err()
        );
        assert!(budget.remove_file(&external).is_err());
        assert!(budget.remove_file(&root.path().join("directory")).is_err());
        assert!(root.path().join("directory").is_dir());
        budget.remove_file(&owned).unwrap();
        assert!(!owned.exists());
        budget.remove_file(&root.path().join("absent")).unwrap();
        budget.remove_file(&root.path().join("link")).unwrap();
        assert!(fs::symlink_metadata(root.path().join("link")).is_err());
        assert_eq!(fs::read(&external).unwrap(), b"retain");
    }
}
