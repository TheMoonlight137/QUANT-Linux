use crate::engine::{Result, err};
use std::{os::windows::ffi::OsStrExt, path::Path};
use windows_sys::Win32::{Foundation::ERROR_SUCCESS, System::Registry::*};

const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Command line stored under HKCU\...\Run, if any.
pub fn autostart(name: &str) -> Option<String> {
    let (key, value) = (wide(RUN), wide(name));
    let mut buf = [0u16; 2048];
    let mut size = (buf.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    (status == ERROR_SUCCESS)
        .then(|| String::from_utf16_lossy(&buf[..(size as usize / 2).saturating_sub(1)]))
}

pub fn set_autostart(name: &str, command: Option<&str>) -> Result<()> {
    let (key, value) = (wide(RUN), wide(name));
    let status = unsafe {
        match command {
            Some(cmd) => {
                let data = wide(cmd);
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    key.as_ptr(),
                    value.as_ptr(),
                    REG_SZ,
                    data.as_ptr().cast(),
                    (data.len() * 2) as u32,
                )
            }
            None => match RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr()) {
                2 => ERROR_SUCCESS,
                s => s,
            },
        }
    };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(err(std::io::Error::from_raw_os_error(status as i32)))
    }
}

/// Ask the Windows shell for a recyclable operation on a dedicated STA thread.
pub fn trash(path: &Path) -> Result<()> {
    use windows::{
        Win32::{System::Com::*, UI::Shell::*},
        core::PCWSTR,
    };
    let file = shell_path(path);
    std::thread::spawn(move || -> Result<()> {
        let full: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED)
                .ok()
                .map_err(err)?;
            let result = (|| -> windows::core::Result<bool> {
                let op: IFileOperation =
                    CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
                op.SetOperationFlags(
                    FOFX_RECYCLEONDELETE
                        | FOFX_EARLYFAILURE
                        | FOFX_ADDUNDORECORD
                        | FOF_NOERRORUI
                        | FOF_SILENT
                        | FOF_NOCONFIRMATION
                        | FOF_WANTNUKEWARNING,
                )?;
                let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(full.as_ptr()), None)?;
                op.DeleteItem(&item, None)?;
                op.PerformOperations()?;
                Ok(!op.GetAnyOperationsAborted()?.as_bool())
            })();
            CoUninitialize();
            if result.unwrap_or(false) && !file.exists() {
                Ok(())
            } else {
                Err("Soubor se nepodařilo přesunout do koše.".into())
            }
        }
    })
    .join()
    .map_err(|_| "Koš není k dispozici.")?
}

/// Windows Shell APIs do not accept mixed separators even when std::fs does.
pub fn shell_path(p: &Path) -> std::path::PathBuf {
    use std::os::windows::ffi::OsStringExt;
    std::ffi::OsString::from_wide(
        &p.as_os_str()
            .encode_wide()
            .map(|c| if c == 47 { 92 } else { c })
            .collect::<Vec<_>>(),
    )
    .into()
}

pub fn explore(p: &Path, select: bool) -> Result<()> {
    use windows_sys::Win32::UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL};
    let p = shell_path(p);
    if !p.is_absolute() {
        return Err("folder".into());
    }
    if !select && !p.is_file() {
        std::fs::create_dir_all(&p).map_err(err)?;
    }
    let path: Vec<_> = p.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        if select && p.is_file() {
            let item = ILCreateFromPathW(path.as_ptr());
            if !item.is_null() {
                let hr = SHOpenFolderAndSelectItems(item, 0, std::ptr::null(), 0);
                ILFree(item);
                if hr >= 0 {
                    return Ok(());
                }
            }
        }
        if select {
            return explore(p.parent().ok_or("folder")?, false);
        }
        let status = ShellExecuteW(
            std::ptr::null_mut(),
            wide("open").as_ptr(),
            path.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
        if status as isize > 32 {
            Ok(())
        } else {
            Err("folder".into())
        }
    }
}
pub fn move_without_overwrite(from: &Path, to: &Path) -> Result<()> {
    use windows_sys::Win32::Storage::FileSystem::MoveFileW;
    let path = |p: &Path| {
        shell_path(p)
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>()
    };
    if unsafe { MoveFileW(path(from).as_ptr(), path(to).as_ptr()) } == 0 {
        let error = std::io::Error::last_os_error();
        return Err(match error.kind() {
            std::io::ErrorKind::AlreadyExists => "exists".into(),
            _ => "renameFailed".into(),
        });
    }
    Ok(())
}
fn file_drop(path: &Path) -> Vec<u8> {
    let mut bytes = vec![0; 20]; // DROPFILES with fWide set, followed by a double-NUL path list
    bytes[0] = 20;
    bytes[16] = 1;
    bytes.extend(
        shell_path(path)
            .as_os_str()
            .encode_wide()
            .chain([0, 0])
            .flat_map(u16::to_le_bytes),
    );
    bytes
}
/// CF_HDROP lets Explorer and file-aware chat clients paste the file directly.
pub fn copy_file(hwnd: isize, path: &Path) -> Result<()> {
    use windows_sys::Win32::{
        Foundation::GlobalFree,
        System::{DataExchange::*, Memory::*},
    };
    if !path.is_absolute() || !path.is_file() {
        return Err("missing".into());
    }
    let bytes = file_drop(path);
    unsafe {
        let block = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
        if block.is_null() {
            return Err("clipboard".into());
        }
        let dst = GlobalLock(block);
        if dst.is_null() {
            GlobalFree(block);
            return Err("clipboard".into());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst.cast(), bytes.len());
        GlobalUnlock(block);
        if OpenClipboard(hwnd as _) == 0 {
            GlobalFree(block);
            return Err("clipboard".into());
        }
        let ok = EmptyClipboard() != 0 && !SetClipboardData(15, block).is_null();
        CloseClipboard();
        if !ok {
            GlobalFree(block);
            return Err("clipboard".into());
        }
    }
    Ok(())
}
#[test]
fn shell_clipboard_payload() {
    let bytes = file_drop(Path::new("C:/A/č a.mp4"));
    let name: Vec<u16> = bytes[20..]
        .chunks_exact(2)
        .map(|p| u16::from_le_bytes([p[0], p[1]]))
        .collect();
    assert_eq!(String::from_utf16(&name).unwrap(), "C:\\A\\č a.mp4\0\0");
    assert_eq!((bytes[0], bytes[16]), (20, 1));
}

/// Executables the Windows Game Bar recognized as games, lowercase.
pub fn known_games() -> Vec<String> {
    let mut games = Vec::new();
    let path = wide("System\\GameConfigStore\\Children");
    let value = wide("MatchedExeFullPath");
    unsafe {
        let mut key = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_READ, &mut key) != ERROR_SUCCESS {
            return games;
        }
        let mut name = [0u16; 256];
        for i in 0.. {
            let mut len = name.len() as u32;
            let status = RegEnumKeyExW(
                key,
                i,
                name.as_mut_ptr(),
                &mut len,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            if status != ERROR_SUCCESS {
                break;
            }
            name[len as usize] = 0;
            let mut buf = [0u16; 1024];
            let mut size = (buf.len() * 2) as u32;
            if RegGetValueW(
                key,
                name.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut size,
            ) == ERROR_SUCCESS
            {
                let s = String::from_utf16_lossy(&buf[..(size as usize / 2).saturating_sub(1)]);
                games.push(s.to_lowercase());
            }
        }
        RegCloseKey(key);
    }
    games
}
