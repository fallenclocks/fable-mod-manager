//! Safe archive unpacking, folder staging, layout detection, and Mark of the Web
//! propagation for [`crate`] (`#286`).

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use fablex_bridge_api::vpath::is_windows_reserved_name;
use sha2::{Digest, Sha256};
use zip::result::ZipError;
use zip::ZipArchive;

use crate::error::InstallError;
use crate::other_archives::{self, is_split_part, ArchiveKind};
use crate::unpack_progress::UnpackProgress;

/// Default maximum entries accepted in a single archive or source directory (`20,000`).
pub const DEFAULT_MAX_ENTRIES: usize = 20_000;

/// Default maximum total unpacked bytes accepted (`2 GiB`).
pub const DEFAULT_MAX_UNPACKED_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// Default maximum compression ratio (`unpacked / compressed`) for files at or above
/// [`DEFAULT_RATIO_MIN_BYTES`].
pub const DEFAULT_MAX_COMPRESSION_RATIO: f64 = 100.0;

/// Minimum unpacked file size (`64 KiB`) before compression-ratio enforcement kicks in,
/// preventing false positives on small repetitive text/JSON files while catching zip bombs.
pub const DEFAULT_RATIO_MIN_BYTES: u64 = 64 * 1024;

/// Safety limits applied while unpacking an archive or copying a source directory.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArchiveLimits {
    /// Maximum number of file/directory entries permitted.
    pub max_entries: usize,
    /// Maximum total unpacked bytes across all files.
    pub max_unpacked_bytes: u64,
    /// Maximum unpacked-to-compressed ratio for files >= [`Self::ratio_min_bytes`].
    pub max_compression_ratio: f64,
    /// Unpacked byte threshold above which [`Self::max_compression_ratio`] is checked.
    pub ratio_min_bytes: u64,
}

impl Default for ArchiveLimits {
    fn default() -> Self {
        Self {
            max_entries: DEFAULT_MAX_ENTRIES,
            max_unpacked_bytes: DEFAULT_MAX_UNPACKED_BYTES,
            max_compression_ratio: DEFAULT_MAX_COMPRESSION_RATIO,
            ratio_min_bytes: DEFAULT_RATIO_MIN_BYTES,
        }
    }
}

/// Windows forbidden filename characters beyond `/` `\` `:` and ASCII control characters.
const WINDOWS_FORBIDDEN_CHARS: [char; 6] = ['<', '>', '"', '|', '?', '*'];

/// Result of staging an input archive or directory into `_incoming/<random>/extract/`.
#[derive(Debug)]
pub(crate) struct StagedSource {
    /// Original archive or folder name (for `.fablex-install.json`).
    pub archive_name: String,
    /// Lowercase SHA-256 hex digest of the archive file, or `"folder"` for directory installs.
    pub sha256: String,
    /// Directory containing the unpacked/copied files.
    pub extract_dir: PathBuf,
}

/// Validates a single archive entry path and returns normalized path segments.
///
/// Rejects:
/// - empty paths, NUL or control characters,
/// - absolute paths (`/...`, `\...`, UNC `\\...`),
/// - Windows drive letters (`C:...`) and Alternate Data Streams (`name:stream`),
/// - parent directory traversal (`..`),
/// - Windows reserved device names (`NUL.txt`, `CON`, `COM1`, ...),
/// - Windows forbidden characters (`< > " | ? *`),
/// - segments with trailing dots or trailing spaces.
pub(crate) fn validate_entry_path(raw: &str) -> Result<Vec<String>, String> {
    if raw.is_empty() {
        return Err("empty archive entry path".to_owned());
    }
    if raw.chars().any(char::is_control) {
        return Err(format!("control character in entry path '{raw}'"));
    }
    if raw.starts_with('/') || raw.starts_with('\\') {
        return Err(format!("absolute path '{raw}' is not allowed"));
    }

    let mut segments = Vec::new();
    for seg in raw.split(['/', '\\']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(format!("parent directory traversal ('..') in '{raw}'"));
        }
        // Check drive letter before generic ':' so errors name the specific violation.
        let bytes = seg.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            return Err(format!("Windows drive-letter path '{raw}' is not allowed"));
        }
        if seg.contains(':') {
            return Err(format!(
                "alternate data stream / colon (':') in '{raw}' is not allowed"
            ));
        }
        if seg.ends_with('.') || seg.ends_with(' ') {
            return Err(format!(
                "trailing dot or space in path segment '{seg}' ('{raw}') is not allowed"
            ));
        }
        if seg.chars().any(|c| WINDOWS_FORBIDDEN_CHARS.contains(&c)) {
            return Err(format!(
                "Windows-forbidden character in path segment '{seg}' ('{raw}')"
            ));
        }
        if is_windows_reserved_name(seg) {
            return Err(format!(
                "reserved Windows device name '{seg}' in '{raw}' is not allowed"
            ));
        }
        segments.push(seg.to_owned());
    }

    if segments.is_empty() {
        return Err(format!("entry path '{raw}' resolves to no path segments"));
    }

    Ok(segments)
}

/// Checks case-only collisions and file/directory collisions across a set of validated paths.
///
/// Tracks every intermediate directory prefix as well as the entry itself so `Foo/a.txt` and
/// `foo/b.txt` are caught as a case-only collision on Windows.
pub(crate) fn register_path_case_check(
    seen: &mut HashMap<String, (String, bool)>,
    segments: &[String],
    is_dir: bool,
) -> Result<(), String> {
    let mut exact_prefix = String::new();
    let mut lower_prefix = String::new();

    for (idx, seg) in segments.iter().enumerate() {
        if idx > 0 {
            exact_prefix.push('/');
            lower_prefix.push('/');
        }
        exact_prefix.push_str(seg);
        lower_prefix.push_str(&seg.to_lowercase());

        let seg_is_dir = if idx + 1 < segments.len() {
            true
        } else {
            is_dir
        };

        if let Some((prev_exact, prev_is_dir)) = seen.get(&lower_prefix) {
            if prev_exact != &exact_prefix {
                return Err(format!(
                    "case-only path collision between '{prev_exact}' and '{exact_prefix}'"
                ));
            }
            if *prev_is_dir != seg_is_dir {
                return Err(format!(
                    "path '{exact_prefix}' appears as both a file and a directory"
                ));
            }
            if !seg_is_dir {
                return Err(format!("duplicate file entry '{exact_prefix}' in archive"));
            }
        } else {
            seen.insert(lower_prefix.clone(), (exact_prefix.clone(), seg_is_dir));
        }
    }

    Ok(())
}

/// Computes lowercase hex SHA-256 of a file on disk.
fn sha256_file(path: &Path, progress: &UnpackProgress) -> Result<String, InstallError> {
    let mut file = File::open(path).map_err(|e| InstallError::io(path, e))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| InstallError::io(path, e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        progress.check()?;
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    Ok(hex)
}

/// Reads the Windows NTFS `Zone.Identifier` Alternate Data Stream (Mark of the Web) from
/// `path`, returning `None` on non-Windows or if the file has no zone mark.
#[cfg(windows)]
pub(crate) fn read_motw(path: &Path) -> Option<Vec<u8>> {
    let mut ads = path.as_os_str().to_os_string();
    ads.push(":Zone.Identifier");
    fs::read(PathBuf::from(ads)).ok().filter(|b| !b.is_empty())
}

#[cfg(not(windows))]
pub(crate) fn read_motw(_path: &Path) -> Option<Vec<u8>> {
    None
}

/// Propagates `motw` onto `dest_path` when `dest_path` is a `.dll` file on Windows.
#[cfg(windows)]
pub(crate) fn propagate_motw_if_dll(dest_path: &Path, motw: Option<&[u8]>) {
    let Some(bytes) = motw else {
        return;
    };
    let is_dll = dest_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("dll"));
    if !is_dll {
        return;
    }
    let mut ads = dest_path.as_os_str().to_os_string();
    ads.push(":Zone.Identifier");
    // Best-effort: non-NTFS volumes (FAT32/exFAT/network shares) do not support ADS.
    let _ = fs::write(PathBuf::from(ads), bytes);
}

#[cfg(not(windows))]
pub(crate) fn propagate_motw_if_dll(_dest_path: &Path, _motw: Option<&[u8]>) {}

/// Stages either a `.zip`, `.7z` or `.rar` archive, a standalone `fablex-ids.json` file, or a folder into
/// `extract_dir`, enforcing all `#286` safety checks before any file is written.
pub(crate) fn stage_input(
    source: &Path,
    extract_dir: &Path,
    limits: &ArchiveLimits,
    progress: &UnpackProgress,
) -> Result<StagedSource, InstallError> {
    if !source.exists() {
        return Err(InstallError::MissingInput(source.to_path_buf()));
    }
    fs::create_dir_all(extract_dir).map_err(|e| InstallError::io(extract_dir, e))?;

    let archive_name = source
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| source.display().to_string());

    if source.is_dir() {
        copy_dir_safely(source, extract_dir, limits, progress)?;
        return Ok(StagedSource {
            archive_name,
            sha256: "folder".to_owned(),
            extract_dir: extract_dir.to_path_buf(),
        });
    }

    // Standalone `fablex-ids.json` file directly passed on CLI / drag-and-drop.
    if source
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case(fablex_addrlib::ID_TABLE_FILE))
    {
        let sha256 = sha256_file(source, progress)?;
        let dest = extract_dir.join(fablex_addrlib::ID_TABLE_FILE);
        fs::copy(source, &dest).map_err(|e| InstallError::io(&dest, e))?;
        return Ok(StagedSource {
            archive_name,
            sha256,
            extract_dir: extract_dir.to_path_buf(),
        });
    }

    if is_split_part(source) {
        return Err(InstallError::SplitArchive(source.to_path_buf()));
    }
    let kind = ArchiveKind::of(source).map_or_else(|| kind_without_signature(source), Ok)?;
    let sha256 = sha256_file(source, progress)?;
    match kind {
        ArchiveKind::Zip => unpack_zip_safely(source, extract_dir, limits, progress)?,
        other => other_archives::unpack(other, source, extract_dir, limits, progress)?,
    }
    Ok(StagedSource {
        archive_name,
        sha256,
        extract_dir: extract_dir.to_path_buf(),
    })
}

/// For a file that does not begin like any archive the manager reads. A zip may still have
/// something in front of it.
fn kind_without_signature(source: &Path) -> Result<ArchiveKind, InstallError> {
    let path = source.to_path_buf();
    let ending = source.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    match ending.as_str() {
        "zip" => Ok(ArchiveKind::Zip),
        "7z" | "rar" => Err(InstallError::DamagedArchive {
            path,
            reason: format!("it does not begin like a .{ending} file"),
        }),
        _ if File::open(source).is_ok_and(|file| ZipArchive::new(file).is_ok()) => {
            Ok(ArchiveKind::Zip)
        }
        _ => Err(InstallError::UnsupportedArchiveFormat {
            path,
            reason: "it is not a .zip, .7z or .rar file".to_owned(),
        }),
    }
}

/// Validates and extracts a `.zip` archive into `extract_dir`.
///
/// Performs a full pre-scan of every zip central-directory entry before writing any file, and
/// also enforces byte and compression-ratio caps dynamically on actual decompressed bytes so
/// crafted headers cannot bypass limits.
fn unpack_zip_safely(
    archive_path: &Path,
    extract_dir: &Path,
    limits: &ArchiveLimits,
    progress: &UnpackProgress,
) -> Result<(), InstallError> {
    let motw = read_motw(archive_path);
    let (mut archive, validated_entries, total) = scan_zip_entries(archive_path, limits)?;
    progress.set_total(total);
    let output = ZipOutput { extract_dir, limits, progress, motw };
    write_zip_payload(archive_path, &output, &mut archive, validated_entries)
}

/// Entry path segments, whether it is a folder, and its compressed size.
type ScannedEntry = (Vec<String>, bool, u64);

/// Pass 1 of unpacking: checks every entry without writing anything. Also returns the unpacked size
/// that the archive claims.
fn scan_zip_entries(
    archive_path: &Path,
    limits: &ArchiveLimits,
) -> Result<(ZipArchive<File>, Vec<ScannedEntry>, u64), InstallError> {
    let file = File::open(archive_path).map_err(|e| InstallError::io(archive_path, e))?;
    let mut archive = ZipArchive::new(file).map_err(|e| zip_error(archive_path, &e))?;

    let entry_count = archive.len();
    if entry_count > limits.max_entries {
        return Err(InstallError::UnsafeArchive {
            path: archive_path.to_path_buf(),
            reason: format!(
                "archive has {entry_count} entries, exceeding the limit of {} entries",
                limits.max_entries
            ),
        });
    }

    // Pass 1: validate every entry name, type, collision, and declared size/ratio BEFORE
    // creating any file on disk.
    let mut validated_entries: Vec<ScannedEntry> = Vec::with_capacity(entry_count);
    let mut seen_paths: HashMap<String, (String, bool)> = HashMap::with_capacity(entry_count);
    let mut declared_total: u64 = 0;

    for idx in 0..entry_count {
        let entry = archive.by_index_raw(idx).map_err(|e| zip_error(archive_path, &e))?;
        if entry.encrypted() {
            return Err(InstallError::PasswordProtected(archive_path.to_path_buf()));
        }

        if entry.name_raw().contains(&0) {
            return Err(InstallError::UnsafeArchive {
                path: archive_path.to_path_buf(),
                reason: format!("zip entry #{idx} contains a NUL byte in its filename"),
            });
        }

        let raw_name = entry.name().map_err(|e| InstallError::UnsafeArchive {
            path: archive_path.to_path_buf(),
            reason: format!("zip entry #{idx} has invalid filename: {e}"),
        })?;
        let raw_name = raw_name.as_ref();

        let is_symlink = entry.is_symlink()
            || entry
                .unix_mode()
                .is_some_and(|mode| (mode & 0o170000) == 0o120000);
        if is_symlink {
            return Err(InstallError::UnsafeArchive {
                path: archive_path.to_path_buf(),
                reason: format!("symlink / link entry '{raw_name}' is not allowed in mod archives"),
            });
        }

        let is_dir = entry.is_dir() || raw_name.ends_with('/') || raw_name.ends_with('\\');
        // Ignore a bare "." or "./" root directory entry produced by some archivers.
        if is_dir && matches!(raw_name, "." | "./" | ".\\") {
            validated_entries.push((Vec::new(), true, 0));
            continue;
        }

        let segments =
            validate_entry_path(raw_name).map_err(|reason| InstallError::UnsafeArchive {
                path: archive_path.to_path_buf(),
                reason,
            })?;

        register_path_case_check(&mut seen_paths, &segments, is_dir).map_err(|reason| {
            InstallError::UnsafeArchive {
                path: archive_path.to_path_buf(),
                reason,
            }
        })?;

        let compressed_size = entry.compressed_size();
        if !is_dir {
            let declared_size = entry.size();
            declared_total = declared_total.saturating_add(declared_size);
            if declared_total > limits.max_unpacked_bytes {
                return Err(InstallError::UnsafeArchive {
                    path: archive_path.to_path_buf(),
                    reason: format!(
                        "unpacked archive size ({declared_total} bytes) exceeds limit of {} bytes",
                        limits.max_unpacked_bytes
                    ),
                });
            }
            check_compression_ratio(
                archive_path,
                raw_name,
                declared_size,
                compressed_size,
                limits,
            )?;
        }

        validated_entries.push((segments, is_dir, compressed_size));
    }

    Ok((archive, validated_entries, declared_total))
}

fn zip_error(path: &Path, err: &ZipError) -> InstallError {
    let path = path.to_path_buf();
    match err {
        ZipError::UnsupportedArchive(what) => InstallError::UnsupportedArchiveFormat {
            path,
            reason: format!("it uses something the manager cannot read ({what})"),
        },
        other => InstallError::DamagedArchive { path, reason: other.to_string() },
    }
}

/// Where and how to write the files of a zip.
struct ZipOutput<'a> {
    extract_dir: &'a Path,
    limits: &'a ArchiveLimits,
    progress: &'a UnpackProgress,
    motw: Option<Vec<u8>>,
}

/// Pass 2 of unpacking: writes the entries accepted by [`scan_zip_entries`].
fn write_zip_payload(
    archive_path: &Path,
    output: &ZipOutput<'_>,
    archive: &mut ZipArchive<File>,
    validated_entries: Vec<ScannedEntry>,
) -> Result<(), InstallError> {
    let ZipOutput { extract_dir, limits, progress, motw } = output;
    // Pass 2: stream bytes out with hard `.take(remaining + 1)` caps on actual unpacked output.
    let mut total_written: u64 = 0;
    let mut buf = [0u8; 64 * 1024];

    for (idx, (segments, is_dir, compressed_size)) in validated_entries.into_iter().enumerate() {
        if segments.is_empty() {
            continue;
        }
        let mut dest = extract_dir.to_path_buf();
        for seg in &segments {
            dest.push(seg);
        }

        if is_dir {
            fs::create_dir_all(&dest).map_err(|e| InstallError::io(&dest, e))?;
            continue;
        }

        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| InstallError::io(parent, e))?;
        }

        let mut entry = archive.by_index(idx).map_err(|e| zip_error(archive_path, &e))?;
        let entry_name = entry
            .name()
            .map(|c| c.into_owned())
            .unwrap_or_else(|_| format!("entry#{idx}"));

        let remaining = limits.max_unpacked_bytes.saturating_sub(total_written);
        let mut limited = (&mut entry).take(remaining.saturating_add(1));
        let mut out_file = File::create(&dest).map_err(|e| InstallError::io(&dest, e))?;
        let mut entry_written: u64 = 0;

        loop {
            let n = limited
                .read(&mut buf)
                .map_err(|e| InstallError::DamagedArchive {
                    path: archive_path.to_path_buf(),
                    reason: format!("'{entry_name}': {e}"),
                })?;
            progress.check()?;
            progress.add(n as u64);
            if n == 0 {
                break;
            }
            entry_written = entry_written.saturating_add(n as u64);
            total_written = total_written.saturating_add(n as u64);
            if total_written > limits.max_unpacked_bytes {
                return Err(InstallError::UnsafeArchive {
                    path: archive_path.to_path_buf(),
                    reason: format!(
                        "actual unpacked archive size ({total_written} bytes) exceeds limit of {} bytes",
                        limits.max_unpacked_bytes
                    ),
                });
            }
            check_compression_ratio(
                archive_path,
                &entry_name,
                entry_written,
                compressed_size,
                limits,
            )?;
            out_file
                .write_all(&buf[..n])
                .map_err(|e| InstallError::io(&dest, e))?;
        }
        out_file.flush().map_err(|e| InstallError::io(&dest, e))?;
        drop(out_file);

        propagate_motw_if_dll(&dest, motw.as_deref());
    }

    Ok(())
}

/// Lists the files in a zip as `/`-separated paths after running every safety check used for mod
/// archives (traversal, absolute paths, links, duplicates, case collisions, size limits).
/// Writes nothing.
pub fn list_zip_files(
    archive_path: &Path,
    limits: &ArchiveLimits,
) -> Result<Vec<String>, InstallError> {
    let (_, entries, _) = scan_zip_entries(archive_path, limits)?;
    Ok(entries
        .into_iter()
        .filter(|(_, is_dir, _)| !is_dir)
        .map(|(segments, _, _)| segments.join("/"))
        .collect())
}

/// Unpacks a whole zip into `extract_dir` with the same safety checks as [`list_zip_files`].
pub fn unpack_zip(
    archive_path: &Path,
    extract_dir: &Path,
    limits: &ArchiveLimits,
) -> Result<(), InstallError> {
    fs::create_dir_all(extract_dir).map_err(|e| InstallError::io(extract_dir, e))?;
    unpack_zip_safely(archive_path, extract_dir, limits, &UnpackProgress::default())
}

fn check_compression_ratio(
    archive_path: &Path,
    entry_name: &str,
    unpacked: u64,
    compressed: u64,
    limits: &ArchiveLimits,
) -> Result<(), InstallError> {
    if unpacked < limits.ratio_min_bytes {
        return Ok(());
    }
    let ratio = if compressed == 0 {
        f64::INFINITY
    } else {
        unpacked as f64 / compressed as f64
    };
    if ratio > limits.max_compression_ratio {
        return Err(InstallError::UnsafeArchive {
            path: archive_path.to_path_buf(),
            reason: format!(
                "entry '{entry_name}' compression ratio ({ratio:.1}x; {unpacked} unpacked / {compressed} compressed bytes) exceeds limit of {:.1}x",
                limits.max_compression_ratio
            ),
        });
    }
    Ok(())
}

/// Copies a local source folder into `extract_dir`, enforcing entry-count, byte-size, symlink,
/// reserved-name, and case-collision checks, and preserving MOTW on `.dll` files.
fn copy_dir_safely(
    source_root: &Path,
    extract_dir: &Path,
    limits: &ArchiveLimits,
    progress: &UnpackProgress,
) -> Result<(), InstallError> {
    struct CopyCtx<'a> {
        progress: &'a UnpackProgress,
        source_root: &'a Path,
        extract_dir: &'a Path,
        limits: &'a ArchiveLimits,
        entries_seen: usize,
        total_bytes: u64,
        seen_paths: HashMap<String, (String, bool)>,
    }

    fn walk(
        ctx: &mut CopyCtx<'_>,
        cur_src: &Path,
        cur_segments: &mut Vec<String>,
    ) -> Result<(), InstallError> {
        let mut children: Vec<PathBuf> = fs::read_dir(cur_src)
            .map_err(|e| InstallError::io(cur_src, e))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| InstallError::io(cur_src, e))?
            .into_iter()
            .map(|e| e.path())
            .collect();
        children.sort();

        for child in children {
            ctx.progress.check()?;
            ctx.entries_seen += 1;
            if ctx.entries_seen > ctx.limits.max_entries {
                return Err(InstallError::UnsafeArchive {
                    path: ctx.source_root.to_path_buf(),
                    reason: format!(
                        "source folder exceeds the limit of {} entries",
                        ctx.limits.max_entries
                    ),
                });
            }

            let meta = fs::symlink_metadata(&child).map_err(|e| InstallError::io(&child, e))?;
            if meta.file_type().is_symlink() {
                return Err(InstallError::UnsafeArchive {
                    path: ctx.source_root.to_path_buf(),
                    reason: format!(
                        "symlink '{}' is not allowed inside a mod folder",
                        child.display()
                    ),
                });
            }

            let Some(name_str) = child.file_name().and_then(|n| n.to_str()) else {
                return Err(InstallError::UnsafeArchive {
                    path: ctx.source_root.to_path_buf(),
                    reason: format!("non-UTF-8 path entry '{}'", child.display()),
                });
            };
            let validated_seg =
                validate_entry_path(name_str).map_err(|reason| InstallError::UnsafeArchive {
                    path: ctx.source_root.to_path_buf(),
                    reason,
                })?;
            cur_segments.extend(validated_seg);

            let is_dir = meta.is_dir();
            register_path_case_check(&mut ctx.seen_paths, cur_segments, is_dir).map_err(
                |reason| InstallError::UnsafeArchive {
                    path: ctx.source_root.to_path_buf(),
                    reason,
                },
            )?;

            let mut dest = ctx.extract_dir.to_path_buf();
            for seg in cur_segments.iter() {
                dest.push(seg);
            }

            if is_dir {
                fs::create_dir_all(&dest).map_err(|e| InstallError::io(&dest, e))?;
                walk(ctx, &child, cur_segments)?;
            } else if meta.is_file() {
                ctx.total_bytes = ctx.total_bytes.saturating_add(meta.len());
                if ctx.total_bytes > ctx.limits.max_unpacked_bytes {
                    return Err(InstallError::UnsafeArchive {
                        path: ctx.source_root.to_path_buf(),
                        reason: format!(
                            "source folder size ({} bytes) exceeds limit of {} bytes",
                            ctx.total_bytes, ctx.limits.max_unpacked_bytes
                        ),
                    });
                }
                if let Some(parent) = dest.parent() {
                    fs::create_dir_all(parent).map_err(|e| InstallError::io(parent, e))?;
                }
                fs::copy(&child, &dest).map_err(|e| InstallError::io(&dest, e))?;
                let file_motw = read_motw(&child);
                propagate_motw_if_dll(&dest, file_motw.as_deref());
            }

            cur_segments.pop();
        }
        Ok(())
    }

    let mut ctx = CopyCtx {
        progress,
        source_root,
        extract_dir,
        limits,
        entries_seen: 0,
        total_bytes: 0,
        seen_paths: HashMap::new(),
    };
    let mut segments = Vec::new();
    walk(&mut ctx, source_root, &mut segments)
}

/// Discovered payload inside a staged `extract_dir`.
#[derive(Debug)]
pub(crate) enum DiscoveredPayload {
    /// One or more mod root directories (each containing `manifest.json`).
    Mods(Vec<PathBuf>),
    /// Standalone ID table JSON (`fablex-ids.json`).
    IdTable(PathBuf),
}

/// Inspects `extract_dir` to reject FableExt runtime archives and interactive FOMODs, and
/// discover either mod root directories or a standalone ID table.
pub(crate) fn discover_staged_payload(
    source_path: &Path,
    extract_dir: &Path,
) -> Result<DiscoveredPayload, InstallError> {
    // 1. Refuse FableExt runtime release zip (`version.dll`/`winhttp.dll` + `fablex_core.dll`).
    if looks_like_runtime_archive(extract_dir) {
        return Err(InstallError::RuntimeArchive(source_path.to_path_buf()));
    }

    // 2. Check FOMOD installers: ignore layout-only `fomod/` (`fablex pack --fomod`), refuse
    //    interactive FOMODs that present `<installSteps>` / `<optionalFileGroups>` choices.
    if has_choice_fomod(extract_dir) {
        return Err(InstallError::FomodWithChoices(source_path.to_path_buf()));
    }

    // 3. Look for mod directories containing `manifest.json` in accepted layouts:
    //    - `manifest.json` at root
    //    - `<mod_id>/manifest.json`
    //    - `FableExtMods/<mod_id>/manifest.json`
    //    - up to 2 wrapper folders above any of those.
    let mut mod_dirs = Vec::new();
    find_mod_roots(extract_dir, &mut Vec::new(), &mut mod_dirs)?;
    if !mod_dirs.is_empty() {
        mod_dirs.sort();
        return Ok(DiscoveredPayload::Mods(mod_dirs));
    }

    // 4. Look for standalone ID table (`fablex-ids.json` at root, `FableExtMods/_bin/fablex-ids.json`,
    //    or up to 2 wrapper folders above).
    if let Some(id_table_path) = find_id_table(extract_dir, 0) {
        return Ok(DiscoveredPayload::IdTable(id_table_path));
    }

    if let Some(inner) = find_inner_archive(extract_dir, 0) {
        return Err(InstallError::NestedArchive { path: source_path.to_path_buf(), inner });
    }
    Err(InstallError::NoModFound(source_path.to_path_buf()))
}

/// The name of an archive among the unpacked files. Archives in archives are not unpacked.
fn find_inner_archive(dir: &Path, depth: usize) -> Option<String> {
    let mut subdirs = Vec::new();
    for path in fs::read_dir(dir).ok()?.flatten().map(|entry| entry.path()) {
        if path.is_dir() {
            subdirs.push(path);
        } else if ArchiveKind::of(&path).is_some() {
            return Some(path.file_name()?.to_string_lossy().into_owned());
        }
    }
    subdirs.iter().filter(|_| depth < 3).find_map(|sub| find_inner_archive(sub, depth + 1))
}

fn looks_like_runtime_archive(root: &Path) -> bool {
    fn walk(dir: &Path, depth: usize, has_core: &mut bool, has_proxy_and_mods: &mut bool) {
        if depth > 4 {
            return;
        }
        let Ok(rd) = fs::read_dir(dir) else {
            return;
        };
        let mut saw_proxy = false;
        let mut saw_mods_dir = false;
        let mut subdirs = Vec::new();
        for entry in rd.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if path.is_file() {
                if name.eq_ignore_ascii_case("fablex_core.dll") {
                    *has_core = true;
                }
                if name.eq_ignore_ascii_case("version.dll")
                    || name.eq_ignore_ascii_case("winhttp.dll")
                {
                    saw_proxy = true;
                }
            } else if path.is_dir() {
                if name.eq_ignore_ascii_case("FableExtMods") {
                    saw_mods_dir = true;
                }
                subdirs.push(path);
            }
        }
        if saw_proxy && saw_mods_dir {
            *has_proxy_and_mods = true;
        }
        for sub in subdirs {
            walk(&sub, depth + 1, has_core, has_proxy_and_mods);
        }
    }

    let mut has_core = false;
    let mut has_proxy_and_mods = false;
    walk(root, 0, &mut has_core, &mut has_proxy_and_mods);
    has_core || has_proxy_and_mods
}

fn has_choice_fomod(root: &Path) -> bool {
    fn walk(dir: &Path, depth: usize) -> bool {
        if depth > 3 {
            return false;
        }
        let Ok(rd) = fs::read_dir(dir) else {
            return false;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if path.is_dir() {
                if name.eq_ignore_ascii_case("fomod") {
                    if fomod_dir_has_choices(&path) {
                        return true;
                    }
                } else if !name.eq_ignore_ascii_case("__MACOSX") && walk(&path, depth + 1) {
                    return true;
                }
            }
        }
        false
    }
    walk(root, 0)
}

fn fomod_dir_has_choices(fomod_dir: &Path) -> bool {
    let Ok(rd) = fs::read_dir(fomod_dir) else {
        return false;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.eq_ignore_ascii_case("moduleconfig.xml") {
            continue;
        }
        // FOMOD XML may be UTF-8 or UTF-16 LE/BE. Decode lossily into ASCII-searchable lowercase.
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let text = decode_xml_text(&bytes);
        let lower = text.to_ascii_lowercase();
        let has_steps = lower.contains("<installsteps") || lower.contains("<optionalfilegroups");
        let has_plugin = lower.contains("<plugin ");
        let has_plugin_tag = lower.contains("<plugin>");
        if has_steps && (has_plugin || has_plugin_tag) {
            return true;
        }
    }
    false
}

fn decode_xml_text(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFF, 0xFE]) && bytes.len() >= 2 {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        String::from_utf16_lossy(&units)
    } else if bytes.starts_with(&[0xFE, 0xFF]) && bytes.len() >= 2 {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

fn is_ignored_metadata_dir(name: &str) -> bool {
    name.eq_ignore_ascii_case("fomod") || name.eq_ignore_ascii_case("__MACOSX")
}

/// Checks whether a directory depth (relative segments from `extract_dir`) matches the accepted
/// layouts from `#286`:
/// - `manifest.json` at root (`[]`)
/// - `<mod_id>/manifest.json` (`[m]`)
/// - `FableExtMods/<mod_id>/manifest.json` (`["FableExtMods", m]`)
/// - up to two wrapper folders above any of those.
fn is_accepted_mod_layout(segments: &[String]) -> bool {
    if segments.is_empty() {
        return true;
    }
    if let Some(pos) = segments
        .iter()
        .position(|s| s.eq_ignore_ascii_case("FableExtMods"))
    {
        // At most 2 wrapper folders before `FableExtMods`, and exactly one `<mod_id>` folder after.
        pos <= 2 && segments.len() == pos + 2
    } else {
        // Root manifest + up to 2 wrappers (<=2), OR `<mod_id>/manifest.json` + up to 2 wrappers (<=3).
        segments.len() <= 3
    }
}

fn find_mod_roots(
    cur_dir: &Path,
    segments: &mut Vec<String>,
    out: &mut Vec<PathBuf>,
) -> Result<(), InstallError> {
    if cur_dir.join("manifest.json").is_file() {
        if is_accepted_mod_layout(segments) {
            out.push(cur_dir.to_path_buf());
        }
        return Ok(());
    }
    if segments.len() >= 4 {
        return Ok(());
    }

    let mut subdirs: Vec<(String, PathBuf)> = Vec::new();
    for entry in fs::read_dir(cur_dir).map_err(|e| InstallError::io(cur_dir, e))? {
        let entry = entry.map_err(|e| InstallError::io(cur_dir, e))?;
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if is_ignored_metadata_dir(name) {
            continue;
        }
        subdirs.push((name.to_owned(), path));
    }
    subdirs.sort_by(|a, b| a.0.cmp(&b.0));

    for (name, path) in subdirs {
        segments.push(name);
        find_mod_roots(&path, segments, out)?;
        segments.pop();
    }
    Ok(())
}

fn find_id_table(dir: &Path, depth: usize) -> Option<PathBuf> {
    if depth > 4 {
        return None;
    }
    let direct = dir.join(fablex_addrlib::ID_TABLE_FILE);
    if direct.is_file() {
        return Some(direct);
    }
    let mut subdirs = BTreeMap::new();
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                if !is_ignored_metadata_dir(name) {
                    subdirs.insert(name.to_owned(), path);
                }
            }
        }
    }
    for sub in subdirs.into_values() {
        if let Some(found) = find_id_table(&sub, depth + 1) {
            return Some(found);
        }
    }
    None
}

/// Returns `true` if `mod_dir/plugins/` exists and contains at least one file (recursively).
pub(crate) fn has_files_under_plugins_dir(mod_dir: &Path) -> bool {
    let plugins_dir = mod_dir.join("plugins");
    if !plugins_dir.is_dir() {
        return false;
    }
    fn has_any_file(dir: &Path) -> bool {
        let Ok(rd) = fs::read_dir(dir) else {
            return false;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            if path.is_file() {
                return true;
            }
            if path.is_dir() && has_any_file(&path) {
                return true;
            }
        }
        false
    }
    has_any_file(&plugins_dir)
}

/// Removes ignored archive metadata folders (`fomod/`, `__MACOSX/`) when a mod lived directly
/// at the extraction root so they are not moved into `FableExtMods/<mod_id>/`.
pub(crate) fn strip_ignored_metadata_dirs(dir: &Path) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                if is_ignored_metadata_dir(name) {
                    let _ = fs::remove_dir_all(&path);
                }
            }
        }
    }
}

/// Peeks inside a `.zip`, `.7z` or `.rar` archive (without unpacking to disk) and returns the raw
/// UTF-8 contents of the first `manifest.json` entry found (capped at `128 KiB`). In a solid
/// archive everything in front of it has to be decoded, so this can take a while.
#[must_use]
pub fn peek_manifest_json(archive: &Path) -> Option<String> {
    const MAX_MANIFEST_BYTES: u64 = 128 * 1024;
    match ArchiveKind::of(archive) {
        None | Some(ArchiveKind::Zip) => peek_zip_manifest_json(archive, MAX_MANIFEST_BYTES),
        Some(kind) => {
            let raw = other_archives::read_one(kind, archive, MAX_MANIFEST_BYTES, |name| {
                name.rsplit(['/', '\\']).next().is_some_and(|n| n.eq_ignore_ascii_case("manifest.json"))
            })?;
            String::from_utf8(raw).ok()
        }
    }
}

fn peek_zip_manifest_json(zip_path: &Path, max_bytes: u64) -> Option<String> {
    let file = File::open(zip_path).ok()?;
    let mut archive = ZipArchive::new(file).ok()?;
    let limit = archive.len().min(256);
    for i in 0..limit {
        let mut entry = archive.by_index(i).ok()?;
        let name = entry.name().ok()?.into_owned();
        let lower = name.to_ascii_lowercase();
        let is_manifest = lower == "manifest.json" || lower.ends_with("/manifest.json");
        if !is_manifest || entry.size() > max_bytes {
            continue;
        }
        let mut raw = String::new();
        entry.read_to_string(&mut raw).ok()?;
        return Some(raw);
    }
    None
}

/// Writes a list of `(archive_entry_path, bytes)` pairs into a new deflated `.zip` archive.
pub fn write_zip_entries(zip_path: &Path, entries: &[(String, Vec<u8>)]) -> Result<(), InstallError> {
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    if let Some(parent) = zip_path.parent() {
        fs::create_dir_all(parent).map_err(|e| InstallError::io(parent, e))?;
    }
    let file = File::create(zip_path).map_err(|e| InstallError::io(zip_path, e))?;
    let mut writer = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, bytes) in entries {
        writer
            .start_file(name, opts)
            .map_err(|e| InstallError::io(zip_path, std::io::Error::other(e.to_string())))?;
        writer
            .write_all(bytes)
            .map_err(|e| InstallError::io(zip_path, e))?;
    }
    writer
        .finish()
        .map_err(|e| InstallError::io(zip_path, std::io::Error::other(e.to_string())))?;
    Ok(())
}

/// Safely extracts files under `prefix` (e.g. `"_cosave_vault/"`) from a `.zip` archive into
/// `target_dir`, blocking any path traversal (`..`, absolute paths, or symlinks).
pub fn extract_zip_prefix(
    zip_path: &Path,
    prefix: &str,
    target_dir: &Path,
) -> Result<usize, InstallError> {
    let file = File::open(zip_path).map_err(|e| InstallError::io(zip_path, e))?;
    let mut archive = ZipArchive::new(file).map_err(|e| InstallError::UnsafeArchive {
        path: zip_path.to_path_buf(),
        reason: e.to_string(),
    })?;
    fs::create_dir_all(target_dir).map_err(|e| InstallError::io(target_dir, e))?;

    let mut extracted = 0usize;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| InstallError::io(zip_path, std::io::Error::other(e.to_string())))?;
        if entry.is_dir() || entry.is_symlink() {
            continue;
        }
        let name = entry
            .name()
            .map_err(|e| InstallError::io(zip_path, std::io::Error::other(e.to_string())))?
            .into_owned();
        let Some(rel) = name.strip_prefix(prefix) else {
            continue;
        };
        if rel.is_empty() || rel.contains("..") || rel.starts_with('/') || rel.starts_with('\\') {
            continue;
        }
        let dest = target_dir.join(rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| InstallError::io(parent, e))?;
        }
        let mut bytes = Vec::new();
        entry
            .read_to_end(&mut bytes)
            .map_err(|e| InstallError::io(zip_path, e))?;
        fs::write(&dest, &bytes).map_err(|e| InstallError::io(&dest, e))?;
        extracted += 1;
    }
    Ok(extracted)
}
