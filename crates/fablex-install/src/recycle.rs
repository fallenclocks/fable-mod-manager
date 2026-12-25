//! Sends replaced or removed mod folders to the Windows Recycle Bin (`#286`).
//!
//! A folder is either in the Recycle Bin afterwards or still where it was. Nothing here deletes
//! permanently, neither as a fallback nor by letting Windows do it.

use std::path::Path;

use crate::error::InstallError;

/// Moves `path` to the Windows Recycle Bin (so an accidental update/remove can be undone).
///
/// Returns [`InstallError::NotRecycled`] and leaves `path` alone when it cannot be recycled: the
/// drive has no Recycle Bin, the folder is too big for it, a file is in use, or `path` is a link.
/// Always fails on non-Windows platforms.
pub fn move_to_recycle_bin(path: &Path) -> Result<(), InstallError> {
    if !crate::transaction::occupied(path) {
        return Ok(());
    }
    if crate::transaction::is_reparse(path) {
        return Err(not_recycled(path, "it is a link to another folder"));
    }
    #[cfg(debug_assertions)]
    if let Some(result) = stand_in::recycle(path) {
        return result.map_err(|e| not_recycled(path, &e.to_string()));
    }
    recycle(path).map_err(|reason| not_recycled(path, &reason))
}

/// Debug builds only: folders in the temporary folder, which is where every test keeps its
/// library, go to a folder there instead of the Recycle Bin of whoever runs the tests.
#[cfg(debug_assertions)]
mod stand_in {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    pub(super) fn dir() -> PathBuf {
        std::env::temp_dir().join("fmm-recycled-by-tests")
    }

    /// `None` when `path` is not in the temporary folder.
    pub(super) fn recycle(path: &Path) -> Option<std::io::Result<()>> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        // Without following links, like the real thing.
        let path = std::path::absolute(path).ok()?;
        if !path.starts_with(std::env::temp_dir()) {
            return None;
        }
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let to = dir().join(format!("{}-{nanos:x}-{seq}", std::process::id()));
        Some(std::fs::create_dir_all(&to).and_then(|()| {
            std::fs::rename(&path, to.join(path.file_name().unwrap_or_default()))
        }))
    }
}

fn not_recycled(path: &Path, reason: &str) -> InstallError {
    InstallError::NotRecycled {
        path: path.to_path_buf(),
        reason: reason.to_owned(),
    }
}

#[cfg(not(windows))]
fn recycle(_path: &Path) -> Result<(), String> {
    Err("this platform has no Recycle Bin".to_owned())
}

/// Runs the shell operation on its own single-threaded apartment, whatever COM mode (if any) the
/// caller's thread uses.
#[cfg(windows)]
fn recycle(path: &Path) -> Result<(), String> {
    // Not `canonicalize`: it adds the `\\?\` prefix the shell rejects and follows links.
    let abs = std::path::absolute(path).map_err(|e| e.to_string())?;
    let bin = shell::bin_settings(&abs);
    if bin.nuke_on_delete {
        return Err("the Recycle Bin is turned off for this drive".to_owned());
    }
    let size = size_in_bin(&abs).map_err(|e| e.to_string())?;
    if !fits(size, bin.capacity_mb) {
        return Err("it is too big for this drive's Recycle Bin".to_owned());
    }
    std::thread::spawn(move || shell::recycle(&abs))
        .join()
        .unwrap_or_else(|_| Err("the Recycle Bin operation crashed".to_owned()))
}

/// Assumed Recycle Bin capacity when Windows has not stored one for the drive yet. Well under the
/// default size on any drive that could hold the game.
#[cfg(windows)]
const FALLBACK_CAPACITY_MB: u32 = 512;

/// `true` if `size` bytes fit a Recycle Bin of `capacity_mb`.
///
/// Checked up front because the shell only offers to delete an oversized folder permanently, and
/// its `PreDeleteItem` flags look the same as for a folder that fits.
#[cfg(windows)]
fn fits(size: u64, capacity_mb: Option<u32>) -> bool {
    size < u64::from(capacity_mb.unwrap_or(FALLBACK_CAPACITY_MB)) << 20
}

/// Size of everything under `path`, rounded up per item so it is never below what Windows counts.
#[cfg(windows)]
fn size_in_bin(path: &Path) -> std::io::Result<u64> {
    const CLUSTER: u64 = 4096;
    let meta = std::fs::symlink_metadata(path)?;
    let mut total = (meta.len() / CLUSTER + 1).saturating_mul(CLUSTER);
    if meta.is_dir() && !crate::transaction::is_reparse(path) {
        for entry in std::fs::read_dir(path)? {
            total = total.saturating_add(size_in_bin(&entry?.path())?);
        }
    }
    Ok(total)
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod shell {
    use std::cell::{Cell, RefCell};
    use std::path::Path;
    use std::rc::Rc;

    use windows::core::{implement, Error, Ref, Result, HRESULT, HSTRING, PCWSTR};
    use windows::Win32::Foundation::{E_ABORT, MAX_PATH};
    use windows::Win32::Storage::FileSystem::{
        GetVolumeNameForVolumeMountPointW, GetVolumePathNameW,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
        COINIT_DISABLE_OLE1DDE,
    };
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    use windows::Win32::UI::Shell::{
        FileOperation, IFileOperation, IFileOperationProgressSink, IFileOperationProgressSink_Impl,
        IShellItem, SHCreateItemFromParsingName, FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE,
        FOF_ALLOWUNDO, FOF_NO_UI, FOF_WANTNUKEWARNING, TSF_DELETE_RECYCLE_IF_POSSIBLE,
    };

    /// What the shell reported about the one folder being recycled.
    #[derive(Default)]
    pub(super) struct Report {
        /// The shell was about to delete instead of recycle, so the operation was stopped.
        pub(super) refused: Cell<bool>,
        /// The folder arrived in the Recycle Bin.
        pub(super) recycled: Cell<bool>,
        error: RefCell<Option<Error>>,
    }

    /// Allows exactly one deletion, and only as a move to the Recycle Bin.
    #[implement(IFileOperationProgressSink)]
    struct RecycleOnly {
        report: Rc<Report>,
        started: Cell<bool>,
    }

    impl IFileOperationProgressSink_Impl for RecycleOnly_Impl {
        fn PreDeleteItem(&self, dwflags: u32, _item: Ref<IShellItem>) -> Result<()> {
            // The recycle flag is missing when the shell would delete permanently. A second item
            // means the shell is taking the folder apart instead of moving it whole.
            let recycles = dwflags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 != 0;
            if !recycles || self.started.replace(true) {
                self.report.refused.set(true);
                return Err(E_ABORT.into());
            }
            Ok(())
        }

        fn PostDeleteItem(
            &self,
            _flags: u32,
            _item: Ref<IShellItem>,
            hrdelete: HRESULT,
            psinewlycreated: Ref<IShellItem>,
        ) -> Result<()> {
            // The new item is the folder inside the Recycle Bin; it is null after a real delete.
            self.report
                .recycled
                .set(hrdelete.is_ok() && !psinewlycreated.is_null());
            if hrdelete.is_err() {
                *self.report.error.borrow_mut() = Some(hrdelete.into());
            }
            Ok(())
        }

        fn StartOperations(&self) -> Result<()> {
            Ok(())
        }
        fn FinishOperations(&self, _: HRESULT) -> Result<()> {
            Ok(())
        }
        fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
            Ok(())
        }
        fn PostRenameItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> Result<()> {
            Ok(())
        }
        fn PreMoveItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
        ) -> Result<()> {
            Ok(())
        }
        fn PostMoveItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> Result<()> {
            Ok(())
        }
        fn PreCopyItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
        ) -> Result<()> {
            Ok(())
        }
        fn PostCopyItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> Result<()> {
            Ok(())
        }
        fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
            Ok(())
        }
        fn PostNewItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: &PCWSTR,
            _: u32,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> Result<()> {
            Ok(())
        }
        fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> {
            Ok(())
        }
        fn ResetTimer(&self) -> Result<()> {
            Ok(())
        }
        fn PauseTimer(&self) -> Result<()> {
            Ok(())
        }
        fn ResumeTimer(&self) -> Result<()> {
            Ok(())
        }
    }

    /// The player's Recycle Bin settings for one drive.
    #[derive(Debug, Default)]
    pub(super) struct BinSettings {
        /// Maximum size in MB, when Windows has stored one.
        pub(super) capacity_mb: Option<u32>,
        /// "Don't move files to the Recycle Bin" is selected.
        pub(super) nuke_on_delete: bool,
    }

    /// Reads the settings behind the Recycle Bin's Properties window for the drive of `path`.
    pub(super) fn bin_settings(path: &Path) -> BinSettings {
        let mut mount = [0u16; MAX_PATH as usize + 1];
        let mut volume = [0u16; 64];
        // SAFETY: both buffers outlive the calls and their lengths are passed along; `mount` is
        // NUL-terminated by the first call before the second reads it.
        let found = unsafe {
            GetVolumePathNameW(&HSTRING::from(path), &mut mount)
                .and_then(|()| {
                    GetVolumeNameForVolumeMountPointW(PCWSTR(mount.as_ptr()), &mut volume)
                })
                .is_ok()
        };
        // `\\?\Volume{guid}\`
        let volume = String::from_utf16_lossy(&volume);
        let guid = match (found, volume.find('{'), volume.find('}')) {
            (true, Some(start), Some(end)) => &volume[start..=end],
            _ => return BinSettings::default(),
        };
        let key = HSTRING::from(format!(
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{guid}"
        ));
        BinSettings {
            capacity_mb: read_dword(&key, "MaxCapacity"),
            nuke_on_delete: read_dword(&key, "NukeOnDelete") == Some(1),
        }
    }

    fn read_dword(key: &HSTRING, name: &str) -> Option<u32> {
        let mut value = 0u32;
        let mut len = size_of::<u32>() as u32;
        // SAFETY: `value` is a writable u32 and `len` is its size; only REG_DWORD is accepted.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key,
                &HSTRING::from(name),
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut value).cast()),
                Some(&mut len),
            )
        };
        status.is_ok().then_some(value)
    }

    /// Recycles `path`. Must run on a thread that has not initialized COM.
    pub(super) fn recycle(path: &Path) -> std::result::Result<(), String> {
        // SAFETY: called on a fresh thread; every COM object created by `run` is dropped before
        // the matching `CoUninitialize`.
        let (result, report) = unsafe {
            let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
            if init.is_err() {
                return Err(init.message());
            }
            let report = Rc::new(Report::default());
            let result = run(path, &report);
            CoUninitialize();
            (result, report)
        };

        if report.recycled.get() {
            return Ok(());
        }
        if report.refused.get() {
            return Err(
                "Windows would delete it permanently: there is no Recycle Bin for this drive, or the folder is too big for it"
                    .to_owned(),
            );
        }
        let error = report.error.borrow_mut().take().or(result.err());
        Err(error.map_or_else(
            || "Windows did not move it to the Recycle Bin".to_owned(),
            |e| e.message(),
        ))
    }

    /// # Safety
    /// COM must be initialized on the calling thread.
    unsafe fn run(path: &Path, report: &Rc<Report>) -> Result<()> {
        let sink: IFileOperationProgressSink = RecycleOnly {
            report: Rc::clone(report),
            started: Cell::new(false),
        }
        .into();
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        // `FOF_WANTNUKEWARNING` makes Windows ask the player, despite `FOF_NO_UI`, if it is still
        // about to delete permanently after the checks above.
        op.SetOperationFlags(
            FOF_ALLOWUNDO
                | FOF_NO_UI
                | FOF_WANTNUKEWARNING
                | FOFX_RECYCLEONDELETE
                | FOFX_EARLYFAILURE,
        )?;
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
        op.DeleteItem(&item, &sink)?;
        op.PerformOperations()
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn oversized_folders_are_refused_before_the_shell_sees_them() {
        assert!(fits((100 << 20) - 1, Some(100)));
        assert!(!fits(100 << 20, Some(100)));
        assert!(!fits(1, Some(0)));
        assert!(fits(1, None));
        assert!(!fits(u64::from(FALLBACK_CAPACITY_MB) << 20, None));

        let tmp = tempfile::TempDir::new().unwrap();
        std::fs::create_dir(tmp.path().join("sub")).unwrap();
        std::fs::write(tmp.path().join("sub/a"), vec![0; 10_000]).unwrap();
        assert!(size_in_bin(tmp.path()).unwrap() >= 10_000);
    }

    #[test]
    fn test_libraries_never_reach_the_real_recycle_bin() {
        let tmp = tempfile::TempDir::new().unwrap();
        let dir = tmp.path().join("fmm-stand-in-test");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub/a.txt"), b"a").unwrap();
        move_to_recycle_bin(&dir).unwrap();
        assert!(!dir.exists());
        let arrived = std::fs::read_dir(stand_in::dir())
            .unwrap()
            .flatten()
            .any(|e| e.path().join("fmm-stand-in-test/sub/a.txt").is_file());
        assert!(arrived);
        assert!(stand_in::recycle(Path::new(r"C:\Games\Fable\FableExtMods\mod")).is_none());
    }

    #[test]
    #[ignore = "puts a small folder into the Recycle Bin of this PC"]
    fn small_folder_is_recycled_whole() {
        let tmp = tempfile::TempDir::new().unwrap();
        let dir = tmp.path().join("fmm-recycle-test");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub/a.txt"), b"a").unwrap();
        std::fs::write(dir.join("b.txt"), b"b").unwrap();
        // CI images and RAM disks may have no Recycle Bin; then the folder must be untouched.
        match recycle(&dir) {
            Ok(()) => assert!(!dir.exists()),
            Err(_) => {
                assert!(dir.join("sub/a.txt").is_file() && dir.join("b.txt").is_file());
            }
        }
    }

    /// Network paths have no Recycle Bin, so the shell would delete for good.
    #[test]
    fn folder_without_a_recycle_bin_is_refused_and_untouched() {
        let tmp = tempfile::TempDir::new().unwrap();
        let dir = tmp.path().join("fmm-recycle-test");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), b"a").unwrap();
        let unc = format!(
            r"\\localhost\{}",
            dir.display().to_string().replacen(':', "$", 1)
        );
        if !Path::new(&unc).exists() {
            return; // administrative shares are not reachable on this machine
        }
        let err = move_to_recycle_bin(Path::new(&unc)).unwrap_err();
        assert!(matches!(err, InstallError::NotRecycled { .. }), "{err}");
        assert!(dir.join("a.txt").is_file());
    }

    #[test]
    fn links_are_refused_so_their_target_is_never_deleted() {
        let tmp = tempfile::TempDir::new().unwrap();
        let real = tmp.path().join("real");
        std::fs::create_dir(&real).unwrap();
        std::fs::write(real.join("a.txt"), b"a").unwrap();
        let link = tmp.path().join("link");
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .args([&link, &real])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        move_to_recycle_bin(&link).unwrap_err();
        assert!(real.join("a.txt").is_file() && link.exists());
    }
}
