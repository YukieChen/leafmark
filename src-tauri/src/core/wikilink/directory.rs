use super::WikiLinkError;
use crate::core::{folder, model::strip_windows_verbatim_prefix};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, Metadata};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::rc::Rc;

#[cfg(unix)]
mod posix {
    use std::ffi::{c_char, c_int, c_uint, CString, OsStr};
    use std::fs::File;
    use std::io;
    use std::os::fd::{AsRawFd, FromRawFd, RawFd};
    use std::os::unix::ffi::OsStrExt;

    // These values are ABI-specific, even though the operations are POSIX.
    // Order: WRONLY, CREAT, EXCL, NOFOLLOW, DIRECTORY, CLOEXEC, NONBLOCK, REMOVEDIR.
    const FLAGS: [c_int; 8] =
        if cfg!(target_vendor = "apple") {
            [1, 0x200, 0x800, 0x100, 0x100000, 0x1000000, 4, 0x80]
        } else if cfg!(target_os = "freebsd") {
            [1, 0x200, 0x800, 0x100, 0x20000, 0x100000, 4, 0x800]
        } else if cfg!(target_os = "netbsd") {
            [1, 0x200, 0x800, 0x100, 0x200000, 0x400000, 4, 0x800]
        } else if cfg!(target_os = "openbsd") {
            [1, 0x200, 0x800, 0x100, 0x20000, 0x10000, 4, 8]
        } else if cfg!(target_os = "dragonfly") {
            [1, 0x200, 0x800, 0x100, 0x8000000, 0x20000, 4, 2]
        } else if cfg!(any(target_os = "illumos", target_os = "solaris")) {
            [1, 0x100, 0x400, 0x20000, 0x1000000, 0x800000, 0x80, 1]
        } else if cfg!(target_os = "aix") {
            [1, 0x100, 0x400, 0x1000000, 0x80000, 0x800000, 4, 1]
        } else if cfg!(target_os = "haiku") {
            [1, 0x200, 0x100, 0x80000, 0x200000, 0x40, 0x80, 4]
        } else if cfg!(target_os = "hurd") {
            [2, 0x10, 0x20, 0x100000, 0x200000, 0x400000, 8, 0x200]
        } else if cfg!(target_os = "nto") {
            [1, 0o400, 0o2000, 0o10000, 0o4000000, 0o20000, 0o200, 8]
        } else if cfg!(target_os = "redox") {
            [0x20000, 0x2000000, 0x8000000, i32::MIN, 0x10000000, 0x1000000, 0x40000, 0x200]
        } else {
            let (create, excl, nonblock) = if cfg!(any(
                target_arch = "mips", target_arch = "mips64",
                target_arch = "mips32r6", target_arch = "mips64r6"
            )) {
                (0x100, 0x400, 0x80)
            } else if cfg!(any(target_arch = "sparc", target_arch = "sparc64")) {
                (0x200, 0x800, 0x4000)
            } else {
                (0x40, 0x80, 0x800)
            };
            let (dir, nofollow) = if cfg!(any(
                target_arch = "arm", target_arch = "aarch64",
                target_arch = "powerpc", target_arch = "powerpc64", target_arch = "m68k"
            )) {
                (0x4000, 0x8000)
            } else if cfg!(any(
                target_arch = "sparc", target_arch = "sparc64",
                all(target_arch = "loongarch64", target_env = "gnu"),
                all(target_os = "android", target_arch = "riscv64"),
            )) {
                (0o200000, 0o400000)
            } else {
                (0x10000, 0x20000)
            };
            let cloexec = if cfg!(any(target_arch = "sparc", target_arch = "sparc64")) {
                0x400000
            } else {
                0x80000
            };
            [1, create, excl, nofollow, dir, cloexec, nonblock, 0x200]
        };
    const O_WRONLY: c_int = FLAGS[0];
    const O_CREAT: c_int = FLAGS[1];
    const O_EXCL: c_int = FLAGS[2];
    const O_NOFOLLOW: c_int = FLAGS[3];
    const O_DIRECTORY: c_int = FLAGS[4];
    const O_CLOEXEC: c_int = FLAGS[5];
    const O_NONBLOCK: c_int = FLAGS[6];
    const AT_REMOVEDIR: c_int = FLAGS[7];
    const O_RDONLY: c_int = if cfg!(target_os = "hurd") {
        1
    } else if cfg!(target_os = "redox") {
        0x10000
    } else {
        0
    };
    pub(super) const DIRECTORY_FLAGS: c_int = O_DIRECTORY | O_NOFOLLOW;
    pub(super) const CREATE_FLAGS: c_int = O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW;
    pub(super) const READ_FLAGS: c_int = O_RDONLY | O_NOFOLLOW | O_NONBLOCK;

    // Darwin uses a 16-bit mode_t for non-variadic mkdirat; openat takes
    // the promoted argument in its variadic slot on every platform.
    #[cfg(any(
        target_vendor = "apple",
        target_os = "freebsd",
        target_os = "dragonfly",
        all(target_os = "android", target_pointer_width = "32")
    ))]
    type Mode = u16;
    #[cfg(target_os = "redox")]
    type Mode = c_int;
    #[cfg(not(any(
        target_vendor = "apple",
        target_os = "freebsd",
        target_os = "redox",
        target_os = "dragonfly",
        all(target_os = "android", target_pointer_width = "32")
    )))]
    type Mode = c_uint;

    unsafe extern "C" {
        fn mkdirat(fd: RawFd, path: *const c_char, mode: Mode) -> c_int;
        fn openat(fd: RawFd, path: *const c_char, flags: c_int, ...) -> c_int;
        fn unlinkat(fd: RawFd, path: *const c_char, flags: c_int) -> c_int;
    }

    fn component(name: &OsStr) -> io::Result<CString> {
        let bytes = name.as_bytes();
        if bytes.contains(&b'/') || matches!(bytes, b"" | b"." | b"..") {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        CString::new(bytes).map_err(|_| io::ErrorKind::InvalidInput.into())
    }

    pub(super) fn mkdir(parent: &File, name: &OsStr) -> io::Result<()> {
        let name = component(name)?;
        // SAFETY: `parent` keeps the descriptor live and `name` is NUL-terminated.
        let result = unsafe { mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o777) };
        if result == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    pub(super) fn open(parent: &File, name: &OsStr, flags: c_int) -> io::Result<File> {
        let name = component(name)?;
        // SAFETY: the live descriptor and C string are borrowed for the call;
        // 0o666 is passed in the promoted integer slot required by O_CREAT.
        let fd = unsafe {
            openat(
                parent.as_raw_fd(),
                name.as_ptr(),
                flags | O_CLOEXEC,
                0o666_u32,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a successful openat returns a fresh, owned descriptor.
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    pub(super) fn unlink(parent: &File, name: &OsStr, directory: bool) -> io::Result<()> {
        let name = component(name)?;
        let flags = if directory { AT_REMOVEDIR } else { 0 };
        // SAFETY: `parent` keeps the descriptor live and `name` is NUL-terminated.
        let result = unsafe { unlinkat(parent.as_raw_fd(), name.as_ptr(), flags) };
        if result == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

pub(super) type OpenedDir = Rc<Directory>;

pub(super) struct CreatedDir {
    parent: OpenedDir,
    name: OsString,
    #[cfg(unix)]
    child: Option<Rc<File>>,
}

impl CreatedDir {
    pub(super) fn rollback(self) -> Result<(), WikiLinkError> {
        #[cfg(unix)]
        return match self.child {
            Some(child) => self.parent.remove_if_same(&self.name, true, &child),
            None => Err(WikiLinkError::IO),
        };
        #[cfg(windows)]
        {
            self.parent.verify()?;
            self.parent.remove(&self.name, true)
        }
    }
}

pub(super) struct Directory {
    path: PathBuf,
    #[cfg(unix)]
    file: Rc<File>,
    #[cfg(windows)]
    file: File,
}

impl Directory {
    pub(super) fn base(path: &Path) -> Result<OpenedDir, WikiLinkError> {
        if !path.is_absolute() {
            return Err(WikiLinkError::NoBaseDirectory);
        }
        let canonical = path.canonicalize()?;
        if strip_windows_verbatim_prefix(canonical.clone())
            != strip_windows_verbatim_prefix(path.to_owned())
        {
            return Err(WikiLinkError::SymlinkEscape);
        }
        Self::open(path, canonical).map(Rc::new)
    }

    fn open(access: &Path, path: PathBuf) -> Result<Self, WikiLinkError> {
        let meta = access.symlink_metadata()?;
        reject_link(&meta)?;
        if !meta.is_dir() {
            return Err(WikiLinkError::IO);
        }
        #[cfg(unix)]
        let file = {
            use std::os::unix::fs::OpenOptionsExt;
            fs::OpenOptions::new()
                .read(true)
                .custom_flags(posix::DIRECTORY_FLAGS)
                .open(access)?
        };
        #[cfg(windows)]
        let file = {
            use std::os::windows::fs::OpenOptionsExt;
            // Keep each directory open without FILE_SHARE_DELETE so another
            // process cannot replace it between validation and creation.
            const FILE_READ_ATTRIBUTES: u32 = 0x80;
            const FILE_SHARE_READ_WRITE: u32 = 0x3;
            const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
            const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
            fs::OpenOptions::new()
                .access_mode(FILE_READ_ATTRIBUTES)
                .share_mode(FILE_SHARE_READ_WRITE)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                .open(access)?
        };

        #[cfg(any(unix, windows))]
        reject_link(&file.metadata()?)?;
        let dir = Self {
            path,
            #[cfg(unix)]
            file: Rc::new(file),
            #[cfg(windows)]
            file,
        };
        dir.verify()?;
        Ok(dir)
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn access_path(&self) -> PathBuf {
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            // Anchor operations to the open directory so path swaps cannot redirect them.
            PathBuf::from(format!("/proc/self/fd/{}", self.file.as_raw_fd()))
        }
        #[cfg(not(target_os = "linux"))]
        {
            self.path.clone()
        }
    }

    pub(super) fn verify(&self) -> Result<(), WikiLinkError> {
        verify_opened_path(&self.file, self.path())
    }

    pub(super) fn create_file(&self, name: &OsStr) -> std::io::Result<File> {
        #[cfg(unix)]
        return posix::open(&self.file, name, posix::CREATE_FLAGS);
        #[cfg(windows)]
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(self.path.join(name))
    }

    #[cfg(unix)]
    pub(super) fn reopen_file(&self, name: &OsStr, written: &File) -> Result<File, WikiLinkError> {
        let file = posix::open(&self.file, name, posix::READ_FLAGS)?;
        if !same_file(&file.metadata()?, &written.metadata()?) {
            return Err(WikiLinkError::SymlinkEscape);
        }
        Ok(file)
    }

    pub(super) fn remove(&self, name: &OsStr, directory: bool) -> Result<(), WikiLinkError> {
        #[cfg(unix)]
        let result = posix::unlink(&self.file, name, directory);
        #[cfg(windows)]
        let result = if directory {
            fs::remove_dir(self.path.join(name))
        } else {
            fs::remove_file(self.path.join(name))
        };
        match result {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    #[cfg(unix)]
    pub(super) fn remove_if_same(
        &self,
        name: &OsStr,
        directory: bool,
        created: &File,
    ) -> Result<(), WikiLinkError> {
        let flags = if directory {
            posix::DIRECTORY_FLAGS
        } else {
            posix::READ_FLAGS
        };
        let current = match posix::open(&self.file, name, flags) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        if !same_file(&current.metadata()?, &created.metadata()?) {
            return Err(WikiLinkError::SymlinkEscape);
        }
        self.remove(name, directory)
    }

    pub(super) fn child(
        self: &OpenedDir,
        name: &OsStr,
        create: bool,
        created_dirs: &mut Vec<CreatedDir>,
    ) -> Result<Option<OpenedDir>, WikiLinkError> {
        self.verify()?;
        let access = self.access_path().join(name);
        let created = match access.symlink_metadata() {
            Ok(meta) => {
                reject_link(&meta)?;
                false
            }
            Err(e) if e.kind() == ErrorKind::NotFound && create => {
                #[cfg(all(test, unix))]
                before_create();
                #[cfg(unix)]
                let result = posix::mkdir(&self.file, name);
                #[cfg(windows)]
                let result = fs::create_dir(&access);
                match result {
                    Ok(()) => true,
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => false,
                    Err(e) => return Err(e.into()),
                }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        if created {
            created_dirs.push(CreatedDir {
                parent: Rc::clone(self),
                name: name.to_os_string(),
                #[cfg(unix)]
                child: None,
            });
        }
        let validated = (|| {
            #[cfg(unix)]
            if created {
                // The parent may have moved since mkdirat. Open the child
                // through that same fd so rollback can identify its entry.
                #[cfg(test)]
                if FAIL_CREATED_DIR_OPEN.with(|slot| {
                    if slot.get().is_some_and(|target| name == target) {
                        slot.set(None);
                        true
                    } else {
                        false
                    }
                }) {
                    return Err(WikiLinkError::IO);
                }
                let file = Rc::new(posix::open(&self.file, name, posix::DIRECTORY_FLAGS)?);
                created_dirs.last_mut().ok_or(WikiLinkError::IO)?.child = Some(Rc::clone(&file));
                let child = Self {
                    path: self.path.join(name),
                    file,
                };
                self.verify()?;
                child.verify()?;
                return Ok(child);
            }
            self.verify()?;
            let canonical = access.canonicalize()?;
            if canonical.parent() != Some(self.path()) {
                return Err(WikiLinkError::SymlinkEscape);
            }
            let child = Self::open(&access, canonical)?;
            self.verify()?;
            Ok(child)
        })();
        match validated {
            Ok(child) => Ok(Some(Rc::new(child))),
            Err(_) if created => Err(WikiLinkError::SymlinkEscape),
            Err(error) => Err(error),
        }
    }

    pub(super) fn descend(
        self: &OpenedDir,
        relative: &Path,
        create: bool,
        created_dirs: &mut Vec<CreatedDir>,
    ) -> Result<Option<Vec<OpenedDir>>, WikiLinkError> {
        let mut ancestors = Vec::new();
        for part in relative {
            let Some(child) = ancestors
                .last()
                .unwrap_or(self)
                .child(part, create, created_dirs)?
            else {
                return Ok(None);
            };
            ancestors.push(child);
        }
        Ok(Some(ancestors))
    }
}

#[cfg(unix)]
fn same_file(a: &Metadata, b: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    (a.dev(), a.ino()) == (b.dev(), b.ino())
}

pub(super) fn verify_opened_path(file: &File, path: &Path) -> Result<(), WikiLinkError> {
    #[cfg(any(target_os = "linux", windows))]
    let matches = folder::opened_path(file).as_deref() == Some(path);
    #[cfg(all(unix, not(target_os = "linux")))]
    let matches = (|| -> std::io::Result<bool> {
        let canonical = path.canonicalize()?;
        let named = path.symlink_metadata()?;
        Ok(canonical == path && !folder::is_link(&named) && same_file(&named, &file.metadata()?))
    })()
    .unwrap_or(false);
    if matches {
        Ok(())
    } else {
        Err(WikiLinkError::SymlinkEscape)
    }
}

pub(super) fn reject_link(meta: &Metadata) -> Result<(), WikiLinkError> {
    if folder::is_link(meta) {
        return Err(WikiLinkError::SymlinkEscape);
    }
    Ok(())
}

#[cfg(all(test, unix))]
thread_local! {
    pub(super) static BEFORE_CREATE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        std::cell::RefCell::new(None);
    pub(super) static FAIL_CREATED_DIR_OPEN: std::cell::Cell<Option<&'static str>> =
        const { std::cell::Cell::new(None) };
}

#[cfg(all(test, unix))]
pub(super) fn before_create() {
    if let Some(hook) = BEFORE_CREATE.with(|slot| slot.borrow_mut().take()) {
        hook();
    }
}
