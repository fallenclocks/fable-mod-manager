//! Windows shell helpers for `FableExt Mods.exe` and `Fable Mod Manager` (`#287`):
//! - single-instance named mutex (`Local\FableExtModsApp`)
//! - native file and folder pickers (`IFileOpenDialog`)
//! - reading registry values without starting `reg.exe`, which would flash a console window
//! - opening local folders/logs in Explorer/default viewer (`ShellExecuteW`)
//! - loading Windows system UI fonts (`Segoe UI` / `Consolas`) so no bundled fonts are needed.

use std::ffi::OsStr;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fablex_install::SourceUrl;

use crate::online::link_handler::RegistryText;
use egui::{FontData, FontDefinitions, FontFamily};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_NOT_FOUND,
    ERROR_PATH_NOT_FOUND, HANDLE,
};
use windows::Win32::Security::Credentials::{
    CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
    CRED_TYPE_GENERIC,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteKeyValueW, RegDeleteKeyW, RegGetValueW, RegOpenKeyExW, RegQueryInfoKeyW,
    RegSetKeyValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, REG_EXPAND_SZ, REG_SZ,
    REG_VALUE_TYPE, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Input::{
    GetRawInputDeviceInfoW, GetRawInputDeviceList, RAWINPUTDEVICELIST, RIDI_DEVICEINFO,
    RID_DEVICE_INFO, RIM_TYPEHID,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, IShellItem, ShellExecuteW, FOS_FILEMUSTEXIST,
    FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOWNORMAL,
};

fn to_wide_null(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// Guard holding the single-instance Win32 mutex (`Local\FableExtModsApp`).
#[derive(Debug)]
pub struct SingleInstanceGuard {
    handle: HANDLE,
}

impl SingleInstanceGuard {
    /// Acquires the named single-instance mutex. Returns `None` if another instance is already
    /// running (and attempts to bring that existing window to the foreground).
    #[allow(unsafe_code)]
    #[must_use]
    pub fn try_acquire() -> Option<Self> {
        let name = to_wide_null(OsStr::new("Local\\FableExtModsApp"));
        // SAFETY: `name` is a valid NUL-terminated UTF-16 string.
        let handle = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) }.ok()?;
        // SAFETY: `GetLastError` immediately inspects the result of `CreateMutexW`.
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            let _ = unsafe { CloseHandle(handle) };
            focus_existing_window();
            return None;
        }
        Some(Self { handle })
    }
}

impl Drop for SingleInstanceGuard {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            // SAFETY: `self.handle` was returned by `CreateMutexW` and is closed once on drop.
            let _ = unsafe { CloseHandle(self.handle) };
        }
    }
}

/// Maker and model number of every input device that is neither a mouse nor a keyboard. Empty when
/// Windows doesn't say.
#[allow(unsafe_code)]
pub(crate) fn input_devices() -> Vec<(u16, u16)> {
    let each = size_of::<RAWINPUTDEVICELIST>() as u32;
    let mut count = 0;
    // SAFETY: without a list, only the number of devices is written to `count`.
    if unsafe { GetRawInputDeviceList(None, &mut count, each) } != 0 {
        return Vec::new();
    }
    let mut list = vec![RAWINPUTDEVICELIST::default(); count as usize];
    // SAFETY: `list` has room for `count` entries of the size given. Fails when there are more now.
    let filled = unsafe { GetRawInputDeviceList(Some(list.as_mut_ptr()), &mut count, each) };
    if filled == u32::MAX {
        return Vec::new();
    }
    list.truncate(filled as usize);
    list.iter()
        .filter(|device| device.dwType == RIM_TYPEHID)
        .filter_map(|device| {
            let mut size = size_of::<RID_DEVICE_INFO>() as u32;
            let mut info = RID_DEVICE_INFO { cbSize: size, ..Default::default() };
            let to = std::ptr::from_mut(&mut info).cast();
            // SAFETY: `info` is as large as `size` says and has its own size filled in.
            let read = unsafe {
                GetRawInputDeviceInfoW(Some(device.hDevice), RIDI_DEVICEINFO, Some(to), &mut size)
            };
            if read == u32::MAX || read == 0 {
                return None;
            }
            // SAFETY: Windows filled in the part for this type, and all of it is plain numbers.
            let hid = unsafe { info.Anonymous.hid };
            Some((u16::try_from(hid.dwVendorId).ok()?, u16::try_from(hid.dwProductId).ok()?))
        })
        .collect()
}

/// Attempts to restore and foreground an already-running manager window.
#[allow(unsafe_code)]
pub fn focus_existing_window() {
    for candidate in ["Fable Mod Manager", "FableExt Mods"] {
        let title = to_wide_null(OsStr::new(candidate));
        // SAFETY: `title` is a valid NUL-terminated UTF-16 string.
        if let Ok(hwnd) = unsafe { FindWindowW(PCWSTR::null(), PCWSTR(title.as_ptr())) } {
            if !hwnd.0.is_null() {
                // SAFETY: `hwnd` is a valid top-level window handle returned by `FindWindowW`.
                let _ = unsafe { ShowWindow(hwnd, SW_RESTORE) };
                let _ = unsafe { SetForegroundWindow(hwnd) };
                return;
            }
        }
    }
}

/// Opens a native Windows file picker for mod archives (`.zip`, `.7z`, `.rar`) or ID tables.
#[allow(unsafe_code)]
#[must_use]
pub fn pick_mod_archive() -> Option<PathBuf> {
    run_file_dialog(
        false,
        "Choose a FableExt mod (.zip, .7z or .rar)",
        Some((
            "Mod archives & ID tables (*.zip;*.7z;*.rar;*.json)",
            "*.zip;*.7z;*.rar;*.json",
        )),
    )
}

/// Opens a native Windows folder picker for unpacked mod folders.
#[allow(unsafe_code)]
#[must_use]
pub fn pick_mod_folder() -> Option<PathBuf> {
    run_file_dialog(true, "Choose an unpacked FableExt mod folder", None)
}

/// Opens a native Windows folder picker for a *Fable* installation or `FableExtMods` folder.
#[allow(unsafe_code)]
#[must_use]
pub fn pick_game_folder() -> Option<PathBuf> {
    run_file_dialog(true, "Choose your Fable game folder", None)
}

/// Opens a native Windows folder picker for the folder holding the game's own saves.
#[allow(unsafe_code)]
#[must_use]
pub fn pick_save_folder(title: &str) -> Option<PathBuf> {
    run_file_dialog(true, title, None)
}

/// Opens a native Windows file picker for update packages or `.sha256` manifests.
#[allow(unsafe_code)]
#[must_use]
pub fn pick_any_file(title: &str) -> Option<PathBuf> {
    run_file_dialog(
        false,
        title,
        Some((
            "Packages & checksums (*.zip;*.7z;*.rar;*.exe;*.dll;*.json;*.sha256)",
            "*.zip;*.7z;*.rar;*.exe;*.dll;*.json;*.sha256",
        )),
    )
}

#[allow(unsafe_code)]
fn run_file_dialog(
    pick_folder: bool,
    dialog_title: &str,
    primary_filter: Option<(&str, &str)>,
) -> Option<PathBuf> {
    // SAFETY: Standard STA COM initialization paired with `CoUninitialize` below when `is_ok()`.
    let com_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let should_uninit = com_hr.is_ok();

    let result = (|| -> Option<PathBuf> {
        // SAFETY: `FileOpenDialog` is a standard Windows shell COM class.
        let dialog: IFileOpenDialog =
            unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }.ok()?;

        // SAFETY: Valid COM method calls on `dialog`.
        unsafe {
            let mut opts = dialog.GetOptions().ok()?;
            opts |= FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST;
            if pick_folder {
                opts |= FOS_PICKFOLDERS;
            } else {
                opts |= FOS_FILEMUSTEXIST;
            }
            dialog.SetOptions(opts).ok()?;

            let title = to_wide_null(OsStr::new(dialog_title));
            let _ = dialog.SetTitle(PCWSTR(title.as_ptr()));

            if !pick_folder {
                if let Some((f_name, f_spec)) = primary_filter {
                    let n1 = to_wide_null(OsStr::new(f_name));
                    let s1 = to_wide_null(OsStr::new(f_spec));
                    let n2 = to_wide_null(OsStr::new("All files (*.*)"));
                    let s2 = to_wide_null(OsStr::new("*.*"));
                    let filters = [
                        COMDLG_FILTERSPEC {
                            pszName: PCWSTR(n1.as_ptr()),
                            pszSpec: PCWSTR(s1.as_ptr()),
                        },
                        COMDLG_FILTERSPEC {
                            pszName: PCWSTR(n2.as_ptr()),
                            pszSpec: PCWSTR(s2.as_ptr()),
                        },
                    ];
                    let _ = dialog.SetFileTypes(&filters);
                }
            }

            dialog.Show(None).ok()?;
            let item: IShellItem = dialog.GetResult().ok()?;
            let raw: PWSTR = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let path = raw.to_string().ok().map(PathBuf::from);
            CoTaskMemFree(Some(raw.0.cast()));
            path
        }
    })();

    if should_uninit {
        // SAFETY: Matches successful `CoInitializeEx` above on this thread.
        unsafe { CoUninitialize() };
    }
    result
}

/// Opens a local folder or file in Windows Explorer / default text viewer.
///
/// Refuses non-existent paths so it can never be misused to launch URLs or network schemes.
#[allow(unsafe_code)]
pub fn open_local_path(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err(format!("Path does not exist yet: {}", path.display()));
    }
    let verb = to_wide_null(OsStr::new("open"));
    let target = to_wide_null(path.as_os_str());
    // SAFETY: Both `verb` and `target` are NUL-terminated UTF-16 strings alive across the call.
    let res = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (res.0 as usize) <= 32 {
        return Err(format!("Windows could not open '{}'.", path.display()));
    }
    Ok(())
}

/// Opens a checked web address in the default browser.
///
/// The address is handed to the shell as the object to open, with no parameters and no command
/// line of our own. [`SourceUrl`] guarantees `https` and no quotes, spaces or backslashes, so the
/// browser's registered command cannot be extended by it either.
#[allow(unsafe_code)]
pub fn open_web_address(url: &SourceUrl) -> Result<(), String> {
    let verb = to_wide_null(OsStr::new("open"));
    let target = to_wide_null(OsStr::new(url.as_str()));
    // SAFETY: Both `verb` and `target` are NUL-terminated UTF-16 strings alive across the call.
    let res = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (res.0 as usize) <= 32 {
        return Err("Windows could not open your browser. Copy the address instead.".to_owned());
    }
    Ok(())
}

/// Opens a `steam://` address, such as the one that starts the game.
///
/// The shell hands the address to Steam itself. `cmd /C start` would show a console window.
#[allow(unsafe_code)]
pub(crate) fn open_steam_address(address: &str) -> std::io::Result<()> {
    if !address.starts_with("steam://") {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    let verb = to_wide_null(OsStr::new("open"));
    let target = to_wide_null(OsStr::new(address));
    // SAFETY: Both `verb` and `target` are NUL-terminated UTF-16 strings alive across the call.
    let res = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (res.0 as usize) <= 32 {
        return Err(std::io::Error::other("Windows could not open Steam."));
    }
    Ok(())
}

/// Part of the registry a value is read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RegistryRoot {
    CurrentUser,
    LocalMachine,
}

/// Reads a text value. `None` when it is missing, empty, unreadable or not text.
pub(crate) fn read_registry_string(root: RegistryRoot, key: &str, value: &str) -> Option<String> {
    let text = read_registry_text(root, key, value)?.text;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// Reads a text value as it is stored, also an empty one. An empty `value` is the key's own.
#[allow(unsafe_code)]
pub(crate) fn read_registry_text(root: RegistryRoot, key: &str, value: &str) -> Option<RegistryText> {
    let root = match root {
        RegistryRoot::CurrentUser => HKEY_CURRENT_USER,
        RegistryRoot::LocalMachine => HKEY_LOCAL_MACHINE,
    };
    let (key, value) = (to_wide_null(OsStr::new(key)), to_wide_null(OsStr::new(value)));
    // Longer than any path Windows accepts. A longer value is an error and is ignored.
    let mut text = vec![0u16; 32 * 1024];
    let mut bytes = u32::try_from(std::mem::size_of_val(text.as_slice())).ok()?;
    let mut kind = REG_VALUE_TYPE::default();
    // SAFETY: `key` and `value` are NUL-terminated UTF-16 strings, and `bytes` is the size of the
    // buffer `text` points to. All of them outlive the call.
    let status = unsafe {
        RegGetValueW(
            root,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND,
            Some(&mut kind),
            Some(text.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    status.ok().ok()?;
    text.truncate(bytes as usize / 2);
    let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    let text = String::from_utf16(&text[..end]).ok()?;
    Some(RegistryText { text, expand: kind == REG_EXPAND_SZ })
}

/// Writes a text value of the current user, and the key when there is none.
#[allow(unsafe_code)]
pub(crate) fn write_user_registry_text(
    key: &str,
    value: &str,
    text: &RegistryText,
) -> Result<(), String> {
    let (key, value) = (to_wide_null(OsStr::new(key)), to_wide_null(OsStr::new(value)));
    let data = to_wide_null(OsStr::new(&text.text));
    let kind = if text.expand { REG_EXPAND_SZ } else { REG_SZ };
    let bytes = u32::try_from(std::mem::size_of_val(data.as_slice())).map_err(|e| e.to_string())?;
    // SAFETY: `key`, `value` and `data` are NUL-terminated UTF-16 strings, and `bytes` is the size
    // of `data`. All of them outlive the call.
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
            kind.0,
            Some(data.as_ptr().cast()),
            bytes,
        )
    };
    status.ok().map_err(|e| format!("Windows did not accept the change: {}", e.message()))
}

/// Removes a value of the current user. Succeeds when there is none.
#[allow(unsafe_code)]
pub(crate) fn remove_user_registry_value(key: &str, value: &str) -> Result<(), String> {
    let (key, value) = (to_wide_null(OsStr::new(key)), to_wide_null(OsStr::new(value)));
    // SAFETY: `key` and `value` are NUL-terminated UTF-16 strings that outlive the call.
    let status = unsafe {
        RegDeleteKeyValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), PCWSTR(value.as_ptr()))
    };
    if status == ERROR_FILE_NOT_FOUND || status == ERROR_PATH_NOT_FOUND {
        return Ok(());
    }
    status.ok().map_err(|e| format!("Windows did not accept the change: {}", e.message()))
}

/// Removes a key of the current user that has neither values nor keys in it.
#[allow(unsafe_code)]
pub(crate) fn remove_empty_user_registry_key(key: &str) {
    let key = to_wide_null(OsStr::new(key));
    let mut open = HKEY::default();
    // SAFETY: `key` is a NUL-terminated UTF-16 string, and `open` receives the handle.
    let status = unsafe {
        RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), None, KEY_READ, &mut open)
    };
    if status.is_err() {
        return;
    }
    let (mut keys, mut values) = (1u32, 1u32);
    // SAFETY: `open` was opened above for reading and is closed once. The counts outlive the call.
    let status = unsafe {
        let status = RegQueryInfoKeyW(
            open,
            None,
            None,
            None,
            Some(&mut keys),
            None,
            None,
            Some(&mut values),
            None,
            None,
            None,
            None,
        );
        let _ = RegCloseKey(open);
        status
    };
    if status.is_ok() && keys == 0 && values == 0 {
        // SAFETY: `key` is a NUL-terminated UTF-16 string that outlives the call.
        let _ = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr())) };
    }
}

fn credential_problem(err: &windows::core::Error) -> String {
    format!("Windows Credential Manager reports a problem: {}", err.message())
}

/// Reads an entry of this app from Windows Credential Manager.
#[allow(unsafe_code)]
pub(crate) fn read_credential(name: &str) -> Result<Option<Vec<u8>>, String> {
    let name = to_wide_null(OsStr::new(name));
    let mut found: *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: `name` is a NUL-terminated UTF-16 string, and `found` receives a pointer that is
    // freed below.
    let read = unsafe { CredReadW(PCWSTR(name.as_ptr()), CRED_TYPE_GENERIC, None, &mut found) };
    match read {
        Err(err) if err.code() == ERROR_NOT_FOUND.to_hresult() => return Ok(None),
        Err(err) => return Err(credential_problem(&err)),
        Ok(()) if found.is_null() => return Ok(None),
        Ok(()) => {}
    }
    // SAFETY: Windows filled in the entry, with a blob of the given size, which is copied before
    // the entry is freed. The pointer is not used after that.
    let bytes = unsafe {
        let entry = &*found;
        let bytes = if entry.CredentialBlob.is_null() {
            Vec::new()
        } else {
            std::slice::from_raw_parts(entry.CredentialBlob, entry.CredentialBlobSize as usize).to_vec()
        };
        CredFree(found.cast_const().cast());
        bytes
    };
    Ok(Some(bytes))
}

/// Writes an entry of this app to Windows Credential Manager.
#[allow(unsafe_code)]
pub(crate) fn write_credential(name: &str, secret: &[u8]) -> Result<(), String> {
    let mut name = to_wide_null(OsStr::new(name));
    let mut user = to_wide_null(OsStr::new("Fable Mod Manager"));
    let mut secret = secret.to_vec();
    let entry = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(name.as_mut_ptr()),
        CredentialBlobSize: u32::try_from(secret.len()).map_err(|e| e.to_string())?,
        CredentialBlob: secret.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        UserName: PWSTR(user.as_mut_ptr()),
        ..Default::default()
    };
    // SAFETY: Every pointer in `entry` is to a buffer that outlives the call. Windows copies them.
    unsafe { CredWriteW(&entry, 0) }.map_err(|e| credential_problem(&e))
}

/// Removes an entry of this app from Windows Credential Manager. Succeeds when there is none.
#[allow(unsafe_code)]
pub(crate) fn delete_credential(name: &str) -> Result<(), String> {
    let name = to_wide_null(OsStr::new(name));
    // SAFETY: `name` is a NUL-terminated UTF-16 string that outlives the call.
    match unsafe { CredDeleteW(PCWSTR(name.as_ptr()), CRED_TYPE_GENERIC, None) } {
        Err(err) if err.code() != ERROR_NOT_FOUND.to_hresult() => Err(credential_problem(&err)),
        _ => Ok(()),
    }
}

/// Loads Windows' system UI fonts (`Segoe UI` and `Consolas`, with standard fallbacks) into an
/// [`egui::FontDefinitions`] table so `FableExt Mods.exe` needs zero bundled third-party fonts.
#[must_use]
pub fn load_windows_fonts() -> FontDefinitions {
    let mut defs = FontDefinitions::empty();

    let win_dir = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let fonts_dir = win_dir.join("Fonts");

    let prop_candidates = [
        ("segoe_ui", "segoeui.ttf"),
        ("arial", "arial.ttf"),
        ("tahoma", "tahoma.ttf"),
    ];
    let mut prop_names = Vec::new();
    for (name, file) in prop_candidates {
        if let Ok(bytes) = fs::read(fonts_dir.join(file)) {
            defs.font_data
                .insert(name.to_owned(), Arc::new(FontData::from_owned(bytes)));
            prop_names.push(name.to_owned());
            break;
        }
    }
    // Optional CJK / symbol fallback when present on Windows so non-ASCII mod names never render tofu.
    for (name, file) in [
        ("segoe_sym", "seguisym.ttf"),
        ("meiryo", "msgothic.ttc"),
        ("yahei", "msyh.ttc"),
    ] {
        if let Ok(bytes) = fs::read(fonts_dir.join(file)) {
            defs.font_data
                .insert(name.to_owned(), Arc::new(FontData::from_owned(bytes)));
            prop_names.push(name.to_owned());
        }
    }

    // Titles and names. Without this file they look like all other text.
    let mut semibold_names = Vec::new();
    if let Ok(bytes) = fs::read(fonts_dir.join("seguisb.ttf")) {
        defs.font_data
            .insert("segoe_semibold".to_owned(), Arc::new(FontData::from_owned(bytes)));
        semibold_names.push("segoe_semibold".to_owned());
    }
    semibold_names.extend(prop_names.iter().cloned());
    defs.families.insert(crate::parts::semibold_family(), semibold_names);

    let mut mono_names = Vec::new();
    if let Ok(bytes) = fs::read(fonts_dir.join("consola.ttf")) {
        defs.font_data
            .insert("consolas".to_owned(), Arc::new(FontData::from_owned(bytes)));
        mono_names.push("consolas".to_owned());
    }
    mono_names.extend(prop_names.iter().cloned());

    defs.families.insert(FontFamily::Proportional, prop_names);
    defs.families.insert(FontFamily::Monospace, mono_names);
    defs
}

/// Installs Windows' system UI fonts onto `ctx`.
pub fn install_windows_fonts(ctx: &egui::Context) {
    ctx.set_fonts(load_windows_fonts());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_text_is_read_and_anything_else_is_none() {
        let version = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
        let read = |key, value| read_registry_string(RegistryRoot::LocalMachine, key, value);
        let root = read(version, "SystemRoot").unwrap();
        assert!(Path::new(&root).is_dir(), "{root:?}");
        assert_eq!(read(version, "No such value"), None);
        assert_eq!(read(r"SOFTWARE\No such key", "SystemRoot"), None);
        assert_eq!(read(version, "InstallDate"), None, "a number is not text");
        let user = read_registry_string(RegistryRoot::CurrentUser, "Environment", "No such value");
        assert_eq!(user, None);
    }
}
