use super::*;
use crate::{peek_manifest_json, prepare_install, prepare_install_with, PlannedPayload};
use sevenz_rust2::encoder_options::Lzma2Options;
use sevenz_rust2::ArchiveWriter;
use tempfile::TempDir;

const MANIFEST: &str = r#"{"schema_version":1,"mod_id":"evil_mod","name":"Evil","version":"1.0.0","author":"Test"}"#;

fn sample(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/archives").join(name)
}

/// An empty `FableExtMods` folder with room for archives next to it.
fn setup() -> (TempDir, PathBuf) {
    let tmp = TempDir::new().unwrap();
    let mods = tmp.path().join("FableExtMods");
    fs::create_dir_all(&mods).unwrap();
    (tmp, mods)
}

/// Everything below `dir`, without the empty staging folder.
fn files_below(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files_below(&path));
        } else {
            found.push(path);
        }
    }
    found
}

/// The error for an archive that must be refused without leaving a file behind.
fn refused(archive: &Path, limits: &ArchiveLimits) -> InstallError {
    let (_tmp, mods) = setup();
    let err = prepare_install(&mods, archive, limits).expect_err(&archive.display().to_string());
    assert_eq!(files_below(&mods), Vec::<PathBuf>::new(), "{}", archive.display());
    err
}

fn refused_sample(name: &str) -> InstallError {
    refused(&sample(name), &ArchiveLimits::default())
}

#[test]
fn archives_from_other_programs_install_like_a_zip() {
    let lua: String = {
        use sha2::{Digest, Sha256};
        (0..400)
            .map(|i: u32| {
                let hash = Sha256::digest(i.to_string());
                let hex: String = hash.iter().take(6).map(|b| format!("{b:02x}")).collect();
                format!("-- step {i}: {hex} moves the lantern\n")
            })
            .collect()
    };
    for name in [
        "rar5.rar", "rar5-solid.rar", "rar4.rar", "lzma2.7z", "lzma1.7z", "ppmd.7z", "deflate.7z",
        "store.7z",
    ] {
        let (_tmp, mods) = setup();
        let progress = UnpackProgress::default();
        let plan =
            prepare_install_with(&mods, &sample(name), &ArchiveLimits::default(), &progress)
                .unwrap_or_else(|err| panic!("{name}: {err}"));
        assert_eq!(progress.fraction(), Some(1.0), "{name}");
        let PlannedPayload::Mods { mods: planned, .. } = &plan.payload else {
            panic!("{name}: no mod");
        };
        assert_eq!(planned[0].manifest.mod_id, "reader_mod");
        crate::commit_install(plan, crate::CommitOptions::default()).unwrap();
        let folder = mods.join("reader_mod");
        assert_eq!(fs::read_to_string(folder.join("scripts/main.lua")).unwrap(), lua, "{name}");
        assert_eq!(fs::read_to_string(folder.join("scripts/Größe.txt")).unwrap(), "umlauts\n");
        assert_eq!(fs::read(folder.join("none.txt")).unwrap(), b"");
        assert!(folder.join("empty").is_dir(), "{name}");
        // The original file is what is remembered, whatever its format.
        let marker = fs::read_to_string(folder.join(".fablex-install.json")).unwrap();
        let sha256 = {
            use sha2::{Digest, Sha256};
            let digest = Sha256::digest(fs::read(sample(name)).unwrap());
            digest.iter().map(|b| format!("{b:02x}")).collect::<String>()
        };
        assert!(marker.contains(&sha256) && marker.contains(name), "{marker}");
        assert!(peek_manifest_json(&sample(name)).unwrap().contains("reader_mod"), "{name}");
    }
}

#[test]
fn the_content_counts_and_not_the_ending() {
    let (tmp, mods) = setup();
    for (from, to) in [("rar5.rar", "a.zip"), ("lzma2.7z", "b.rar"), ("rar4.rar", "c")] {
        let renamed = tmp.path().join(to);
        fs::copy(sample(from), &renamed).unwrap();
        prepare_install(&mods, &renamed, &ArchiveLimits::default()).unwrap();
    }
    for (name, says) in
        [("fake.7z", "damaged"), ("fake.rar", "damaged"), ("fake.zip", "damaged"), ("notes.txt", "not a .zip, .7z or .rar")]
    {
        let fake = tmp.path().join(name);
        fs::write(&fake, "just some text").unwrap();
        let text = refused(&fake, &ArchiveLimits::default()).to_string();
        assert!(text.contains(says) && text.starts_with(name), "{text}");
    }
}

#[test]
fn archives_that_cannot_be_read_say_why() {
    for name in [
        "password.7z", "hidden-names.7z", "password.zip", "rar5-password.rar",
        "rar5-hidden-names.rar", "rar4-password.rar",
    ] {
        let err = refused_sample(name);
        assert!(matches!(err, InstallError::PasswordProtected(_)), "{name}: {err}");
    }
    for name in ["split.part01.rar", "split.part02.rar"] {
        let err = refused_sample(name);
        assert!(matches!(err, InstallError::SplitArchive(_)), "{name}: {err}");
    }
    for (name, says) in
        [("rar4-solid.rar", "older \"solid\""), ("rar2.rar", "very old"), ("bzip2.7z", "BZIP2")]
    {
        let err = refused_sample(name);
        assert!(matches!(err, InstallError::UnsupportedArchiveFormat { .. }), "{name}: {err}");
        assert!(err.to_string().contains(says), "{name}: {err}");
        assert!(err.to_string().ends_with("then add the unpacked folder."), "{err}");
    }
    for part in ["mod.7z.001", "mod.zip.002", "mod.r00", "mod.z01"] {
        assert!(is_split_part(Path::new(part)), "{part}");
    }
    for whole in ["mod.7z", "mod.1.001", "mod.rar", "mod v1.200", "r00"] {
        assert!(!is_split_part(Path::new(whole)), "{whole}");
    }
}

#[test]
fn an_archive_in_an_archive_is_named() {
    let tmp = TempDir::new().unwrap();
    let outer = tmp.path().join("outer.7z");
    let inner = fs::read(sample("rar5.rar")).unwrap();
    seven_zip(&outer, &[("files/Real Mod.rar", &inner, 0)]);
    let text = refused(&outer, &ArchiveLimits::default()).to_string();
    assert!(text.contains("another archive in it: Real Mod.rar"), "{text}");
}

/// Writes a 7z with exactly these names. The number is the entry's Windows attributes.
fn seven_zip(path: &Path, entries: &[(&str, &[u8], u32)]) {
    let mut writer = ArchiveWriter::create(path).unwrap();
    writer.set_content_methods(vec![Lzma2Options::from_level(1).into()]);
    for (name, body, attributes) in entries {
        let mut entry = ArchiveEntry::new_file(name);
        entry.has_windows_attributes = *attributes != 0;
        entry.windows_attributes = *attributes;
        writer.push_archive_entry(entry, Some(*body)).unwrap();
    }
    writer.finish().unwrap();
}

fn vint(mut value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
    out
}

struct RarEntry<'a> {
    name: &'a str,
    body: &'a [u8],
    /// Unpacked size that the header claims.
    size: u64,
    /// RAR 5 compression information: 0 is stored.
    packing: u64,
    link_to: Option<&'a str>,
}

fn stored<'a>(name: &'a str, body: &'a [u8]) -> RarEntry<'a> {
    RarEntry { name, body, size: body.len() as u64, packing: 0, link_to: None }
}

/// Writes a RAR 5 archive by hand, following RARLAB's public description of the format.
fn rar(path: &Path, entries: &[RarEntry<'_>]) {
    let block = |fields: Vec<u8>| {
        let mut sized = vint(fields.len() as u64);
        sized.extend(fields);
        let mut out = crc32fast::hash(&sized).to_le_bytes().to_vec();
        out.extend(sized);
        out
    };
    let mut file = b"Rar!\x1A\x07\x01\x00".to_vec();
    file.extend(block(vec![1, 0, 0]));
    for entry in entries {
        let extra = entry.link_to.map_or_else(Vec::new, |target| {
            let mut record = vec![5, 2, 0];
            record.extend(vint(target.len() as u64));
            record.extend(target.as_bytes());
            let mut sized = vint(record.len() as u64);
            sized.extend(record);
            sized
        });
        let mut fields = vec![2, if extra.is_empty() { 2 } else { 3 }];
        if !extra.is_empty() {
            fields.extend(vint(extra.len() as u64));
        }
        fields.extend(vint(entry.body.len() as u64));
        fields.push(4);
        fields.extend(vint(entry.size));
        fields.push(0x20);
        fields.extend(crc32fast::hash(entry.body).to_le_bytes());
        fields.extend(vint(entry.packing));
        fields.push(0);
        fields.extend(vint(entry.name.len() as u64));
        fields.extend(entry.name.as_bytes());
        fields.extend(extra);
        file.extend(block(fields));
        file.extend(entry.body);
    }
    file.extend(block(vec![5, 0, 0]));
    fs::write(path, file).unwrap();
}

#[test]
fn hostile_names_are_refused_in_every_format() {
    let tmp = TempDir::new().unwrap();
    let manifest = ("evil_mod/manifest.json", MANIFEST.as_bytes());
    // The same archive with harmless names works, so the names are what is refused below.
    let (_other, mods) = setup();
    let good = tmp.path().join("good.rar");
    rar(&good, &[stored(manifest.0, manifest.1), stored("evil_mod/ok.txt", b"ok")]);
    prepare_install(&mods, &good, &ArchiveLimits::default()).unwrap();

    for name in [
        "../escape.txt", "evil_mod/../../escape.txt", "..\\escape.txt", "/etc/evil.txt",
        "\\Windows\\evil.dll", "C:/evil.txt", "\\\\server\\share\\x", "evil_mod/readme.txt:hidden",
        "evil_mod/NUL.txt", "evil_mod/file.", "evil_mod/file ", "evil_mod/a?b", "evil_mod/a\u{1}b",
        "evil_mod/MANIFEST.json", "evil_mod/manifest.json", "EVIL_MOD/extra.txt",
        "evil_mod/manifest.json/x",
    ] {
        let z = tmp.path().join("evil.7z");
        seven_zip(&z, &[(manifest.0, manifest.1, 0), (name, b"boom", 0)]);
        let err = refused(&z, &ArchiveLimits::default());
        assert!(matches!(err, InstallError::UnsafeArchive { .. }), "7z {name:?}: {err}");

        let r = tmp.path().join("evil.rar");
        rar(&r, &[stored(manifest.0, manifest.1), stored(name, b"boom")]);
        let err = refused(&r, &ArchiveLimits::default());
        assert!(matches!(err, InstallError::UnsafeArchive { .. }), "rar {name:?}: {err}");
    }
    assert_eq!(files_below(tmp.path()).len(), 3, "only the archives themselves");
}

#[test]
fn links_are_refused() {
    let tmp = TempDir::new().unwrap();
    let z = tmp.path().join("link.7z");
    for attributes in [0x400, (0o120_777 << 16) | 0x8000] {
        seven_zip(&z, &[("m/manifest.json", MANIFEST.as_bytes(), 0), ("m/link", b"C:\\", attributes)]);
        let text = refused(&z, &ArchiveLimits::default()).to_string();
        assert!(text.contains("link entry 'm/link'"), "{text}");
    }
    let r = tmp.path().join("link.rar");
    let link = RarEntry { link_to: Some("C:\\"), ..stored("m/link", b"") };
    rar(&r, &[stored("m/manifest.json", MANIFEST.as_bytes()), link]);
    let text = refused(&r, &ArchiveLimits::default()).to_string();
    assert!(text.contains("link entry 'm/link'"), "{text}");
}

#[test]
fn bombs_are_refused_before_anything_is_unpacked() {
    let tmp = TempDir::new().unwrap();
    let zeros = vec![0u8; 8 << 20];
    let z = tmp.path().join("bomb.7z");
    seven_zip(&z, &[("m/zeros.bin", &zeros, 0)]);
    let r = tmp.path().join("bomb.rar");
    rar(&r, &[RarEntry { size: 1 << 40, packing: 1 << 7, ..stored("m/zeros.bin", b"x") }]);

    let text = refused(&z, &ArchiveLimits::default()).to_string();
    assert!(text.contains("compression ratio"), "{text}");
    let text = refused(&r, &ArchiveLimits::default()).to_string();
    assert!(text.contains("exceeds limit of 2147483648 bytes"), "{text}");

    let few = ArchiveLimits { max_entries: 2, ..ArchiveLimits::default() };
    let small = ArchiveLimits { max_unpacked_bytes: 1000, ..ArchiveLimits::default() };
    for name in ["lzma2.7z", "rar5.rar"] {
        assert!(refused(&sample(name), &few).to_string().contains("limit of 2 entries"), "{name}");
        assert!(refused(&sample(name), &small).to_string().contains("limit of 1000 bytes"), "{name}");
    }

    // A RAR that asks for a dictionary of 4 GiB (15 doublings of 128 KiB).
    rar(&r, &[RarEntry { size: 1000, packing: (15 << 10) | (1 << 7), ..stored("m/a.bin", b"abc") }]);
    let text = refused(&r, &ArchiveLimits::default()).to_string();
    assert!(text.contains("512 MB of memory"), "{text}");
}

#[test]
fn a_file_that_holds_more_than_it_says_is_not_added() {
    let tmp = TempDir::new().unwrap();
    let r = tmp.path().join("liar.rar");
    rar(&r, &[RarEntry { size: 3, ..stored("m/a.txt", b"much longer") }]);
    let err = refused(&r, &ArchiveLimits::default());
    assert!(matches!(err, InstallError::DamagedArchive { .. }), "{err}");
}

/// Cuts and changes good archives in many places. Each must unpack or be refused, never panic.
#[test]
fn damaged_archives_never_get_through_or_crash() {
    let tmp = TempDir::new().unwrap();
    let mut seed: u32 = 7;
    let mut random = move |below: usize| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as usize % below
    };
    for name in ["rar5-solid.rar", "rar4.rar", "lzma2.7z", "ppmd.7z"] {
        let good = fs::read(sample(name)).unwrap();
        let path = tmp.path().join(name);
        for round in 0..40 {
            let mut bad = good.clone();
            if round % 2 == 0 {
                bad.truncate(random(good.len() - 40));
            } else {
                let at = random(good.len());
                bad[at] ^= 1 << random(8);
            }
            fs::write(&path, &bad).unwrap();
            let Some(kind) = ArchiveKind::of(&path) else {
                continue;
            };
            let folder = TempDir::new_in(tmp.path()).unwrap();
            let progress = UnpackProgress::default();
            let result =
                unpack(kind, &path, folder.path(), &ArchiveLimits::default(), &progress);
            assert!(round % 2 == 1 || result.is_err(), "{name}: a cut archive was read");
        }
    }
}

#[test]
fn a_download_that_stopped_between_two_files_is_not_a_smaller_mod() {
    let tmp = TempDir::new().unwrap();
    // Places where one entry has ended and the next has not begun, the last just before the end.
    for (name, cuts) in [("rar5.rar", [283, 424, 3857]), ("rar4.rar", [314, 485, 4188])] {
        let good = fs::read(sample(name)).unwrap();
        let path = tmp.path().join(name);
        for cut in cuts {
            fs::write(&path, &good[..cut]).unwrap();
            let err = refused(&path, &ArchiveLimits::default());
            assert!(err.to_string().contains("damaged or incomplete"), "{name} at {cut}: {err}");
        }
    }
}

#[test]
fn cancelling_leaves_nothing() {
    for name in ["rar5.rar", "lzma2.7z"] {
        let (_tmp, mods) = setup();
        let progress = UnpackProgress::default();
        progress.cancel();
        let err = prepare_install_with(&mods, &sample(name), &ArchiveLimits::default(), &progress)
            .unwrap_err();
        assert!(matches!(err, InstallError::Cancelled), "{name}: {err}");
        assert_eq!(files_below(&mods), Vec::<PathBuf>::new());

        // In the middle of the files too, however far the reader is.
        let limits = ArchiveLimits::default();
        let progress = UnpackProgress::default();
        let archive = sample(name);
        let job = Job { archive: &archive, limits: &limits, progress: &progress };
        let folder = TempDir::new().unwrap();
        let mut output = Output::new(&job, folder.path());
        let err = output.write_file(&["a".to_owned()], |out| {
            out.write_all(b"first").unwrap();
            progress.cancel();
            out.write_all(b"second").map_err(|e| job.damaged(e))
        });
        assert!(matches!(err, Err(InstallError::Cancelled)));
    }
}
