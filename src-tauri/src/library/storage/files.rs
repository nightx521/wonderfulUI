//! All mutations act on an exclusive handle to the file inspected in the review.
//! The IPC surface accepts IDs only. There is no recursive directory removal.
use std::fs::{self, File};
use std::path::{Component, Path, PathBuf};

pub const BIN: &str = ".WonderfulUI-Recycle";
pub const CHANGED: &str = "文件已变化，请刷新后重试";
const UNSAFE: &str = "仅支持本机普通录像文件";
const BUSY: &str = "文件被占用、不可用或权限不足";

pub fn in_bin(path: &Path) -> bool {
    path.iter().any(|s| s.eq_ignore_ascii_case(BIN))
}

fn allowed(path: &Path) -> bool {
    path.is_absolute()
        && crate::path_has_extension(path, crate::SUPPORTED_VIDEO_EXTENSIONS)
        && !path.components().any(|part| match part {
            Component::ParentDir => true,
            Component::Normal(name) => {
                let name = name.to_string_lossy().to_lowercase();
                name.contains(':')
                    || name.ends_with([' ', '.'])
                    || matches!(
                        name.as_str(),
                        ".wonderfului-recycle"
                            | "$recycle.bin"
                            | "wonderfuldb"
                            | "windows"
                            | "program files"
                            | "program files (x86)"
                            | "riot games"
                            | "valorant"
                            | "wegame"
                            | "riot vanguard"
                            | "riot client"
                    )
            }
            _ => false,
        })
}

// Resolve parent junctions (including relocated recording folders), never a file link.
pub fn resolve(path: &Path) -> Result<PathBuf, &'static str> {
    if !allowed(path) || !platform::local(path) {
        return Err(UNSAFE);
    }
    let parent = path
        .parent()
        .ok_or(UNSAFE)?
        .canonicalize()
        .map_err(|_| BUSY)?;
    let physical = parent.join(path.file_name().ok_or(UNSAFE)?);
    // The logical path can contain an ACLOS recording junction. Operations
    // are always against the resolved location, never inside ACLOS itself.
    if !allowed(&physical)
        || !platform::local(&physical)
        || physical.iter().any(|s| s.eq_ignore_ascii_case("aclos"))
    {
        return Err(UNSAFE);
    }
    Ok(physical)
}

pub fn stored(original: &Path, id: &str, create: bool) -> Result<PathBuf, &'static str> {
    if uuid::Uuid::parse_str(id).map(|v| v.to_string()).as_deref() != Ok(id)
        || resolve(original)? != original
    {
        return Err(CHANGED);
    }
    let dir = original.parent().ok_or(UNSAFE)?.join(BIN);
    if create {
        match fs::create_dir(&dir) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(_) => return Err("无法在录像所在目录创建回收站"),
        }
    }
    if !platform::plain_dir(&dir) || dir.canonicalize().map_err(|_| BUSY)? != dir {
        return Err("回收站目录不可用或已被替换");
    }
    Ok(dir
        .join(id)
        .with_extension(original.extension().ok_or(UNSAFE)?))
}

pub struct Checked {
    pub file: File,
    pub identity: String,
    pub bytes: u64,
}

pub fn checked(
    path: &Path,
    exclusive: bool,
    expected: Option<&str>,
) -> Result<Checked, &'static str> {
    let checked = platform::open(path, exclusive)?;
    if expected.is_some_and(|v| v != checked.identity) {
        return Err(CHANGED);
    }
    Ok(checked)
}

pub use platform::{identity_of, purge, rename};

#[cfg(windows)]
mod platform {
    use super::*;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::os::windows::io::AsRawHandle;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::*;

    pub fn local(path: &Path) -> bool {
        let Some(Component::Prefix(prefix)) = path.components().next() else {
            return false;
        };
        let letter = match prefix.kind() {
            std::path::Prefix::VerbatimDisk(letter) | std::path::Prefix::Disk(letter) => letter,
            _ => return false,
        };
        let root = [letter as u16, 58, 92, 0];
        // DRIVE_FIXED or DRIVE_REMOVABLE. Network drives are browse-only.
        matches!(unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) }, 2 | 3)
    }

    pub fn plain_dir(dir: &Path) -> bool {
        fs::symlink_metadata(dir)
            .is_ok_and(|m| m.is_dir() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0)
    }

    fn inspect_handle(file: &File) -> Result<(String, u64), &'static str> {
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // The file owns this handle for the entire call.
        unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
            .map_err(|_| BUSY)?;
        if info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY.0 | FILE_ATTRIBUTE_REPARSE_POINT.0)
            != 0
            || info.nNumberOfLinks != 1
            || (info.nFileIndexHigh == 0 && info.nFileIndexLow == 0)
        {
            return Err(UNSAFE);
        }
        let bytes = ((info.nFileSizeHigh as u64) << 32) | info.nFileSizeLow as u64;
        let identity = format!(
            "{}:{}:{}:{}:{}:{}:{}:{}",
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
            info.ftCreationTime.dwHighDateTime,
            info.ftCreationTime.dwLowDateTime,
            info.ftLastWriteTime.dwHighDateTime,
            info.ftLastWriteTime.dwLowDateTime,
            bytes
        );
        Ok((identity, bytes))
    }

    pub fn identity_of(file: &File) -> Result<String, &'static str> {
        inspect_handle(file).map(|(identity, _)| identity)
    }

    pub fn open(path: &Path, exclusive: bool) -> Result<Checked, &'static str> {
        let mut options = File::options();
        options
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .read(true);
        if exclusive {
            options.access_mode(0x80000000 | 0x10000).share_mode(0); // GENERIC_READ | DELETE
        }
        let file = options.open(path).map_err(|_| BUSY)?;
        let (identity, bytes) = inspect_handle(&file)?;
        Ok(Checked {
            file,
            identity,
            bytes,
        })
    }

    pub fn rename(file: &File, target: &Path) -> Result<(), &'static str> {
        let name: Vec<_> = target.as_os_str().encode_wide().collect();
        let len = std::mem::size_of::<FILE_RENAME_INFO>() + name.len() * 2;
        // Word storage guarantees pointer alignment. Zero initialization leaves
        // ReplaceIfExists false and RootDirectory null. FileName is a flexible array.
        let mut buffer = vec![0usize; len.div_ceil(size_of::<usize>())];
        let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
        unsafe {
            (*info).FileNameLength = (name.len() * 2) as u32;
            std::ptr::copy_nonoverlapping(
                name.as_ptr(),
                std::ptr::addr_of_mut!((*info).FileName).cast(),
                name.len(),
            );
            SetFileInformationByHandle(
                HANDLE(file.as_raw_handle()),
                FileRenameInfo,
                info.cast(),
                len as u32,
            )
        }
        .map_err(|_| "移动失败，请检查同名文件、权限或磁盘状态")
    }

    pub fn purge(file: &File) -> Result<(), &'static str> {
        let info = FILE_DISPOSITION_INFO { DeleteFile: true };
        // Only the validated, exclusively open recycle-bin file is marked for deletion.
        unsafe {
            SetFileInformationByHandle(
                HANDLE(file.as_raw_handle()),
                FileDispositionInfo,
                std::ptr::from_ref(&info).cast(),
                size_of::<FILE_DISPOSITION_INFO>() as u32,
            )
        }
        .map_err(|_| BUSY)
    }
}

#[cfg(not(windows))]
mod platform {
    use super::*;
    pub fn local(_: &Path) -> bool {
        false
    }
    pub fn plain_dir(_: &Path) -> bool {
        false
    }
    pub fn identity_of(_: &File) -> Result<String, &'static str> {
        Err(UNSAFE)
    }
    pub fn open(_: &Path, _: bool) -> Result<Checked, &'static str> {
        Err(UNSAFE)
    }
    pub fn rename(_: &File, _: &Path) -> Result<(), &'static str> {
        Err(UNSAFE)
    }
    pub fn purge(_: &File) -> Result<(), &'static str> {
        Err(UNSAFE)
    }
}
