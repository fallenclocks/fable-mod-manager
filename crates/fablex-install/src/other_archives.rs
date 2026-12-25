//! Reading `.7z` and `.rar` mod archives with the same rules as zips.
//!
//! Both readers are Rust code with limits of their own: `sevenz-rust2` for 7z and `rar-reader`,
//! which has no `unsafe` code at all, for RAR 4 and RAR 5. They only decode here. Every name goes
//! through [`validate_entry_path`], and this module opens every file that is written.
//!
//! An archive is checked as a whole before its first file is written: names, links, clashing
//! names, the number of files, the unpacked size, and how much smaller the archive is than that.
//! In a solid archive one file has no packed size of its own, so the last one is checked for the
//! archive as a whole.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use rar_reader::{Error as RarError, LimitKind, Unsupported};
use sevenz_rust2::{Archive as SevenZipIndex, ArchiveEntry, ArchiveReader, Error as SevenZipError, Password};

use crate::archive::{
    propagate_motw_if_dll, read_motw, register_path_case_check, validate_entry_path, ArchiveLimits,
};
use crate::error::InstallError;
use crate::unpack_progress::UnpackProgress;

/// Most memory a dictionary may take. 7-Zip and WinRAR use at most 256 MiB unless told otherwise.
const MAX_DICTIONARY: u64 = 512 << 20;
/// Most memory the file list of a 7z may take.
const MAX_LIST_KB: usize = 64 << 10;

/// What a file is, going by its first bytes and not by its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArchiveKind {
    Zip,
    SevenZip,
    Rar,
}

impl ArchiveKind {
    pub(crate) fn of(path: &Path) -> Option<Self> {
        let mut start = Vec::with_capacity(8);
        File::open(path).ok()?.take(8).read_to_end(&mut start).ok()?;
        if start.starts_with(b"7z\xBC\xAF\x27\x1C") {
            Some(Self::SevenZip)
        } else if start.starts_with(b"Rar!\x1A\x07") {
            Some(Self::Rar)
        } else if start.starts_with(b"PK\x03\x04") || start.starts_with(b"PK\x05\x06") {
            Some(Self::Zip)
        } else {
            None
        }
    }
}

/// Whether the name says that this is one part of an archive split over several files.
pub(crate) fn is_split_part(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    let Some((stem, ending)) = name.rsplit_once('.') else {
        return false;
    };
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let numbered = [".7z", ".zip", ".rar"].iter().any(|kind| stem.ends_with(kind));
    (numbered && ending.len() == 3 && digits(ending))
        || (ending.len() == 3 && ending.starts_with(['r', 'z']) && digits(&ending[1..]))
}

/// One archive being checked and unpacked.
struct Job<'a> {
    archive: &'a Path,
    limits: &'a ArchiveLimits,
    progress: &'a UnpackProgress,
}

impl Job<'_> {
    fn unsafe_archive(&self, reason: String) -> InstallError {
        InstallError::UnsafeArchive { path: self.archive.to_path_buf(), reason }
    }

    fn damaged(&self, reason: impl ToString) -> InstallError {
        InstallError::DamagedArchive {
            path: self.archive.to_path_buf(),
            reason: reason.to_string(),
        }
    }

    fn unsupported(&self, reason: impl Into<String>) -> InstallError {
        InstallError::UnsupportedArchiveFormat {
            path: self.archive.to_path_buf(),
            reason: reason.into(),
        }
    }

    fn too_much_memory(&self) -> InstallError {
        self.unsupported(format!("it needs more than {} MB of memory to unpack", MAX_DICTIONARY >> 20))
    }

    /// Checks everything the archive says about its files. The result has the place of each entry
    /// in order. It is empty for the archive's own top folder.
    fn check<'e>(
        &self,
        entries: impl ExactSizeIterator<Item = Listed<'e>>,
    ) -> Result<Vec<Vec<String>>, InstallError> {
        if entries.len() > self.limits.max_entries {
            return Err(self.unsafe_archive(format!(
                "archive has {} entries, exceeding the limit of {} entries",
                entries.len(),
                self.limits.max_entries
            )));
        }
        let mut seen = HashMap::with_capacity(entries.len());
        let mut places = Vec::with_capacity(entries.len());
        let mut total: u64 = 0;
        for entry in entries {
            let name = entry.name;
            if entry.is_special {
                return Err(self.unsafe_archive(format!(
                    "symlink / link entry '{name}' is not allowed in mod archives"
                )));
            }
            if entry.is_dir && matches!(name, "" | "." | "./" | ".\\") {
                places.push(Vec::new());
                continue;
            }
            let place = validate_entry_path(name).map_err(|reason| self.unsafe_archive(reason))?;
            register_path_case_check(&mut seen, &place, entry.is_dir)
                .map_err(|reason| self.unsafe_archive(reason))?;
            places.push(place);
            if !entry.is_dir {
                total = total.saturating_add(entry.size);
            }
        }
        if total > self.limits.max_unpacked_bytes {
            return Err(self.unsafe_archive(format!(
                "unpacked archive size ({total} bytes) exceeds limit of {} bytes",
                self.limits.max_unpacked_bytes
            )));
        }
        let packed = fs::metadata(self.archive)
            .map_err(|e| InstallError::io(self.archive, e))?
            .len();
        let ratio = total as f64 / packed.max(1) as f64;
        if total >= self.limits.ratio_min_bytes && ratio > self.limits.max_compression_ratio {
            return Err(self.unsafe_archive(format!(
                "compression ratio ({ratio:.1}x; {total} unpacked / {packed} compressed bytes) exceeds limit of {:.1}x",
                self.limits.max_compression_ratio
            )));
        }
        self.progress.set_total(total);
        Ok(places)
    }
}

/// What an archive says about one of its entries.
struct Listed<'e> {
    name: &'e str,
    is_dir: bool,
    /// A link, or an instruction to delete a file.
    is_special: bool,
    size: u64,
}

/// Writes checked files below one folder, and never more than the limit in all.
struct Output<'a> {
    job: &'a Job<'a>,
    folder: &'a Path,
    motw: Option<Vec<u8>>,
    written: u64,
}

impl<'a> Output<'a> {
    fn new(job: &'a Job<'a>, folder: &'a Path) -> Self {
        Self { job, folder, motw: read_motw(job.archive), written: 0 }
    }

    fn place(&self, segments: &[String]) -> PathBuf {
        segments.iter().fold(self.folder.to_path_buf(), |path, segment| path.join(segment))
    }

    fn make_dir(&self, segments: &[String]) -> Result<(), InstallError> {
        let dir = self.place(segments);
        fs::create_dir_all(&dir).map_err(|e| InstallError::io(&dir, e))
    }

    /// Creates the file at `segments` and lets `fill` write it.
    fn write_file(
        &mut self,
        segments: &[String],
        fill: impl FnOnce(&mut dyn Write) -> Result<(), InstallError>,
    ) -> Result<(), InstallError> {
        self.job.progress.check()?;
        if let Some((_, parents)) = segments.split_last() {
            self.make_dir(parents)?;
        }
        let dest = self.place(segments);
        let file = File::options()
            .write(true)
            .create_new(true)
            .open(&dest)
            .map_err(|e| InstallError::io(&dest, e))?;
        let mut out = OutputFile {
            file: BufWriter::with_capacity(64 * 1024, file),
            progress: self.job.progress,
            left: self.job.limits.max_unpacked_bytes.saturating_sub(self.written),
            written: 0,
            failed: None,
        };
        let filled = fill(&mut out);
        self.written += out.written;
        // Why nothing more could be written says more than what the reader made of it.
        self.job.progress.check()?;
        if let Some(err) = out.failed.take() {
            return Err(if err.kind() == io::ErrorKind::FileTooLarge {
                self.job.unsafe_archive(format!(
                    "actual unpacked archive size exceeds limit of {} bytes",
                    self.job.limits.max_unpacked_bytes
                ))
            } else {
                InstallError::io(&dest, err)
            });
        }
        filled?;
        out.file.flush().map_err(|e| InstallError::io(&dest, e))?;
        drop(out);
        propagate_motw_if_dll(&dest, self.motw.as_deref());
        Ok(())
    }
}

struct OutputFile<'a> {
    file: BufWriter<File>,
    progress: &'a UnpackProgress,
    left: u64,
    written: u64,
    /// The first thing that went wrong here.
    failed: Option<io::Error>,
}

impl Write for OutputFile<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let stop = || io::Error::other("stopped");
        if self.failed.is_some() || self.progress.is_cancelled() {
            return Err(stop());
        }
        if data.len() as u64 > self.left {
            self.failed = Some(io::ErrorKind::FileTooLarge.into());
            return Err(stop());
        }
        if let Err(err) = self.file.write_all(data) {
            self.failed = Some(err);
            return Err(stop());
        }
        self.left -= data.len() as u64;
        self.written += data.len() as u64;
        self.progress.add(data.len() as u64);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// Checks and unpacks a 7z or RAR archive into `folder`.
pub(crate) fn unpack(
    kind: ArchiveKind,
    archive: &Path,
    folder: &Path,
    limits: &ArchiveLimits,
    progress: &UnpackProgress,
) -> Result<(), InstallError> {
    let job = Job { archive, limits, progress };
    match kind {
        ArchiveKind::SevenZip => SevenZip::open(&job)?.unpack(folder),
        ArchiveKind::Rar => Rar::open(&job)?.unpack(folder),
        ArchiveKind::Zip => unreachable!("zips are unpacked in archive.rs"),
    }
}

/// Reads the first file of the archive whose name `wanted` accepts, if it has at most `max_size`
/// bytes. Nothing is written.
pub(crate) fn read_one(
    kind: ArchiveKind,
    archive: &Path,
    max_size: u64,
    wanted: impl Fn(&str) -> bool,
) -> Option<Vec<u8>> {
    let job = Job {
        archive,
        limits: &ArchiveLimits::default(),
        progress: &UnpackProgress::default(),
    };
    match kind {
        ArchiveKind::SevenZip => {
            let mut open = SevenZip::open(&job).ok()?;
            let entry = open.reader.archive().files.iter().find(|e| {
                e.has_stream && !e.is_directory && e.size <= max_size && wanted(&e.name)
            })?;
            let name = entry.name.clone();
            open.reader.read_file(&name).ok()
        }
        ArchiveKind::Rar => {
            let mut open = Rar::open(&job).ok()?;
            let index = open.reader.entries().iter().position(|e| {
                e.is_file() && e.size <= max_size && wanted(&e.name)
            })?;
            open.reader.extract_to_vec(index).ok()
        }
        ArchiveKind::Zip => None,
    }
}

struct SevenZip<'a> {
    job: &'a Job<'a>,
    reader: ArchiveReader<BufReader<File>>,
    places: Vec<Vec<String>>,
}

impl<'a> SevenZip<'a> {
    fn open(job: &'a Job<'a>) -> Result<Self, InstallError> {
        let file = File::open(job.archive).map_err(|e| InstallError::io(job.archive, e))?;
        let mut file = BufReader::new(file);
        // The list alone first, with little memory, so that a tiny file cannot claim much.
        let index = SevenZipIndex::read_with_memory_limit(&mut file, &Password::empty(), MAX_LIST_KB)
            .map_err(|err| seven_zip_error(job, err))?;
        let places = job.check(index.files.iter().map(|entry| Listed {
            name: &entry.name,
            is_dir: entry.is_directory,
            is_special: entry.is_anti_item || is_seven_zip_link(entry),
            size: entry.size,
        }))?;
        file.seek(SeekFrom::Start(0)).map_err(|e| InstallError::io(job.archive, e))?;
        let reader = ArchiveReader::new_with_memory_limit(
            file,
            Password::empty(),
            (MAX_DICTIONARY >> 10) as usize,
        )
        .map_err(|err| seven_zip_error(job, err))?;
        if reader.archive().files.len() != places.len() {
            return Err(job.damaged("it changed while it was read"));
        }
        Ok(Self { job, reader, places })
    }

    fn unpack(mut self, folder: &Path) -> Result<(), InstallError> {
        let job = self.job;
        let mut output = Output::new(job, folder);
        // Folders and empty files have no data, so the reader has nothing to hand out for them.
        for (entry, place) in self.reader.archive().files.iter().zip(&self.places) {
            if entry.is_directory {
                output.make_dir(place)?;
            } else if !entry.has_stream {
                output.write_file(place, |_| Ok(()))?;
            }
        }
        let mut failed = None;
        let read = self.reader.for_each_entries(|entry, data| {
            if entry.is_directory || !entry.has_stream {
                return Ok(true);
            }
            let written = validate_entry_path(&entry.name)
                .map_err(|reason| job.unsafe_archive(reason))
                .and_then(|place| {
                    output.write_file(&place, |out| {
                        io::copy(data, out).map(|_| ()).map_err(|e| seven_zip_error(job, e.into()))
                    })
                });
            match written {
                Ok(()) => Ok(true),
                Err(err) => {
                    failed = Some(err);
                    Err(SevenZipError::Other("stopped".into()))
                }
            }
        });
        match (failed, read) {
            (Some(err), _) => Err(err),
            (None, Err(err)) => Err(seven_zip_error(job, err)),
            (None, Ok(())) => Ok(()),
        }
    }
}

/// Whether the entry is a link: a Windows one, or a Unix one in the upper half of the attributes.
fn is_seven_zip_link(entry: &ArchiveEntry) -> bool {
    const REPARSE_POINT: u32 = 0x400;
    const HAS_UNIX_MODE: u32 = 0x8000;
    let attributes = entry.windows_attributes;
    let unix_kind = (attributes >> 16) & 0o170_000;
    entry.has_windows_attributes
        && (attributes & REPARSE_POINT != 0
            || (attributes & HAS_UNIX_MODE != 0 && !matches!(unix_kind, 0 | 0o100_000 | 0o040_000)))
}

fn seven_zip_error(job: &Job<'_>, err: SevenZipError) -> InstallError {
    match err {
        SevenZipError::PasswordRequired | SevenZipError::MaybeBadPassword(_) => {
            InstallError::PasswordProtected(job.archive.to_path_buf())
        }
        SevenZipError::UnsupportedCompressionMethod(method) if method.contains("AES") => {
            InstallError::PasswordProtected(job.archive.to_path_buf())
        }
        SevenZipError::UnsupportedCompressionMethod(method) => {
            job.unsupported(format!("it is packed with a method the manager cannot read ({method})"))
        }
        SevenZipError::Unsupported(what) => {
            job.unsupported(format!("it uses something the manager cannot read ({what})"))
        }
        SevenZipError::ExternalUnsupported => {
            job.unsupported("it uses something the manager cannot read")
        }
        SevenZipError::MaxMemLimited { .. } => job.too_much_memory(),
        other => job.damaged(other),
    }
}

struct Rar<'a> {
    job: &'a Job<'a>,
    reader: rar_reader::Archive<BufReader<File>>,
    places: Vec<Vec<String>>,
}

impl<'a> Rar<'a> {
    fn open(job: &'a Job<'a>) -> Result<Self, InstallError> {
        let file = File::open(job.archive).map_err(|e| InstallError::io(job.archive, e))?;
        let mut limits = rar_reader::Limits::default();
        limits.max_memory = MAX_DICTIONARY;
        limits.max_entry_size = job.limits.max_unpacked_bytes;
        limits.max_total_size = job.limits.max_unpacked_bytes;
        // `Job::check` looks at the archive as a whole. A file in a solid archive may be tiny.
        limits.max_ratio = u64::MAX;
        // Comments and the like count too, so there is room for a few.
        limits.max_entries = u32::try_from(job.limits.max_entries.saturating_add(100)).unwrap_or(u32::MAX);
        limits.max_volumes = 1;
        let reader = rar_reader::Archive::with_limits(BufReader::new(file), limits)
            .map_err(|err| rar_error(job, err))?;
        if reader.is_multi_volume() {
            return Err(InstallError::SplitArchive(job.archive.to_path_buf()));
        }
        if reader.entries().iter().any(|entry| entry.encrypted) {
            return Err(InstallError::PasswordProtected(job.archive.to_path_buf()));
        }
        let places = job.check(reader.entries().iter().map(|entry| Listed {
            name: &entry.name,
            is_dir: entry.is_dir(),
            is_special: !entry.is_dir() && !entry.is_file(),
            size: entry.size,
        }))?;
        Ok(Self { job, reader, places })
    }

    fn unpack(mut self, folder: &Path) -> Result<(), InstallError> {
        let job = self.job;
        let mut output = Output::new(job, folder);
        for (index, place) in self.places.iter().enumerate() {
            if self.reader.entries()[index].is_dir() {
                output.make_dir(place)?;
                continue;
            }
            let reader = &mut self.reader;
            output.write_file(place, |out| {
                reader.extract(index, out).map(|_| ()).map_err(|err| rar_error(job, err))
            })?;
        }
        // The reader takes a file that stops between two entries for a whole archive.
        if !has_rar_end(job.archive).map_err(|e| InstallError::io(job.archive, e))? {
            return Err(job.damaged("its end is missing"));
        }
        Ok(())
    }
}

/// Whether the last part of the file has the block that closes a RAR 4 or RAR 5 archive. RAR has
/// written one since version 3. Something may follow it, such as a signature.
fn has_rar_end(archive: &Path) -> io::Result<bool> {
    const LAST_PART: u64 = 16 * 1024;
    let mut file = File::open(archive)?;
    let start = file.metadata()?.len().saturating_sub(LAST_PART);
    file.seek(SeekFrom::Start(start))?;
    let mut tail = Vec::new();
    file.take(LAST_PART).read_to_end(&mut tail)?;
    Ok((0..tail.len()).any(|at| is_rar5_end(&tail[at..]) || is_rar4_end(&tail[at..])))
}

/// Checksum (4 bytes), size of what follows, kind 5.
fn is_rar5_end(block: &[u8]) -> bool {
    let [a, b, c, d, size @ 1..=0x7F, 5, ..] = *block else {
        return false;
    };
    block
        .get(4..5 + usize::from(size))
        .is_some_and(|fields| crc32fast::hash(fields) == u32::from_le_bytes([a, b, c, d]))
}

/// Checksum (2 bytes), kind 0x7B, flags (2), size of the whole block (2).
fn is_rar4_end(block: &[u8]) -> bool {
    let [a, b, 0x7B, _, _, low, high, ..] = *block else {
        return false;
    };
    block
        .get(2..usize::from(u16::from_le_bytes([low, high])))
        .is_some_and(|fields| crc32fast::hash(fields) as u16 == u16::from_le_bytes([a, b]))
}

fn rar_error(job: &Job<'_>, err: RarError) -> InstallError {
    match err {
        RarError::Unsupported(Unsupported::EncryptedData | Unsupported::EncryptedHeaders) => {
            InstallError::PasswordProtected(job.archive.to_path_buf())
        }
        RarError::MissingVolume(_)
        | RarError::WrongVolume { .. }
        | RarError::NotFirstVolume
        | RarError::Limit(LimitKind::Volumes) => {
            InstallError::SplitArchive(job.archive.to_path_buf())
        }
        RarError::Unsupported(Unsupported::Rar4Solid) => {
            job.unsupported("it is an older \"solid\" .rar, which the manager cannot read")
        }
        RarError::Unsupported(Unsupported::OldCompression(_)) => {
            job.unsupported("it was made with a very old version of RAR")
        }
        RarError::Unsupported(Unsupported::Rar5Version(_) | Unsupported::Dictionary) => {
            job.unsupported("it uses a newer kind of RAR packing that the manager cannot read")
        }
        RarError::Unsupported(what) => {
            job.unsupported(format!("it uses something the manager cannot read ({what})"))
        }
        RarError::Limit(LimitKind::Memory) => job.too_much_memory(),
        RarError::Limit(LimitKind::Entries) => job.unsafe_archive(format!(
            "archive exceeds the limit of {} entries",
            job.limits.max_entries
        )),
        RarError::Limit(what) => job.unsafe_archive(what.to_string()),
        RarError::Io(err) => InstallError::io(job.archive, err),
        other => job.damaged(other),
    }
}

#[cfg(test)]
#[path = "other_archives_tests.rs"]
mod tests;
