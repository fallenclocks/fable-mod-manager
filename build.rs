//! Build the Windows shell resources from the Fable Mod Manager logo.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

#[path = "crates/fablex-mods-app/src/logo.rs"]
mod logo;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=crates/fablex-mods-app/src/assets/logo_256.rgba");
    println!("cargo:rerun-if-changed=crates/fablex-mods-app/src/logo.rs");
    println!("cargo:rerun-if-env-changed=RC");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc")
    {
        return;
    }

    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("manager.ico"), icon()).unwrap();
    let version = env!("CARGO_PKG_VERSION");
    let numeric = format!(
        "{},{},{},0",
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR"),
        env!("CARGO_PKG_VERSION_PATCH")
    );
    // The numbers have no room for `-alpha.1`. This is how Windows marks a pre-release (VS_FF_PRERELEASE).
    let flags = if env!("CARGO_PKG_VERSION_PRE").is_empty() { "0x0" } else { "0x2" };
    let source = format!(
        r#"
1 ICON "manager.ico"
1 VERSIONINFO
FILEVERSION {numeric}
PRODUCTVERSION {numeric}
FILEFLAGSMASK 0x3f
FILEFLAGS {flags}
FILEOS 0x40004
FILETYPE 1
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "FileDescription", "Fable Mod Manager\0"
            VALUE "FileVersion", "{version}\0"
            VALUE "InternalName", "fable-mod-manager\0"
            VALUE "OriginalFilename", "fable-mod-manager.exe\0"
            VALUE "ProductName", "Fable Mod Manager\0"
            VALUE "ProductVersion", "{version}\0"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"#
    );
    fs::write(out.join("manager.rc"), source).unwrap();
    let status = Command::new(resource_compiler())
        .current_dir(&out)
        .args(["/nologo", "/fo", "manager.res", "manager.rc"])
        .status()
        .expect("Install the Windows SDK or set RC to the full path of rc.exe");
    assert!(status.success(), "Windows resource compilation failed");
    println!(
        "cargo:rustc-link-arg-bin=fable-mod-manager={}",
        out.join("manager.res").display()
    );
}

fn resource_compiler() -> PathBuf {
    if let Some(path) = env::var_os("RC") {
        return path.into();
    }
    // Normal PowerShell sessions do not always inherit the SDK developer prompt.
    let sdk = env::var_os("WindowsSdkDir").map(PathBuf::from).or_else(|| {
        env::var_os("ProgramFiles(x86)").map(|root| PathBuf::from(root).join("Windows Kits/10"))
    });
    sdk.and_then(|root| fs::read_dir(root.join("bin")).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path().join("x64/rc.exe"))
        .filter(|path| path.is_file())
        .max()
        .unwrap_or_else(|| "rc.exe".into())
}

// Each ICO image is a bottom-up 32-bit BGRA DIB followed by its AND mask.
fn icon() -> Vec<u8> {
    let sizes = [16u32, 24, 32, 48, 64, 128, 256];
    let mut bytes = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut images = Vec::new();
    for size in sizes {
        let offset = 6 + 16 * sizes.len() + images.len();
        let mask = size.div_ceil(32) * 4 * size;
        let length = 40 + 4 * size * size + mask;
        bytes.extend([size as u8, size as u8, 0, 0, 1, 0, 32, 0]);
        bytes.extend(length.to_le_bytes());
        bytes.extend((offset as u32).to_le_bytes());
        for field in [
            40,
            size,
            2 * size,
            0x0020_0001,
            0,
            4 * size * size,
            0,
            0,
            0,
            0,
        ] {
            images.extend(field.to_le_bytes());
        }
        let pixels = logo::logo_rgba(size as usize);
        for row in (0..size).rev() {
            for col in 0..size {
                let at = ((row * size + col) * 4) as usize;
                let [r, g, b, a] = pixels[at..at + 4] else { unreachable!() };
                images.extend([b, g, r, a]);
            }
        }
        images.resize(images.len() + mask as usize, 0);
    }
    bytes.extend(images);
    bytes
}
