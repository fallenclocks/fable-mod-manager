//! Build the Windows shell resources from the official Fable Mod Manager `FM` emblem.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=crates/fablex-mods-app/src/assets/fm_logo_128.rgba");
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
// Resample the embedded 128x128 Fable Mod Manager FM RGBA logo into crisp shell icon sizes.
const LOGO_SIZE: usize = 128;
const LOGO_RGBA: &[u8] = include_bytes!("crates/fablex-mods-app/src/assets/fm_logo_128.rgba");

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
        for row in (0..size).rev() {
            for col in 0..size {
                images.extend(sample_logo_bgra(size, col, row));
            }
        }
        images.resize(images.len() + mask as usize, 0);
    }
    bytes.extend(images);
    bytes
}

fn sample_logo_bgra(target_size: u32, col: u32, row: u32) -> [u8; 4] {
    if target_size as usize == LOGO_SIZE {
        let idx = (row as usize * LOGO_SIZE + col as usize) * 4;
        return [
            LOGO_RGBA[idx + 2],
            LOGO_RGBA[idx + 1],
            LOGO_RGBA[idx],
            LOGO_RGBA[idx + 3],
        ];
    }
    if (target_size as usize) < LOGO_SIZE {
        // Area-averaged box downsample for crisp small shell icons (16/24/32/48/64).
        let x0 = (col as f32) * (LOGO_SIZE as f32) / (target_size as f32);
        let x1 = ((col + 1) as f32) * (LOGO_SIZE as f32) / (target_size as f32);
        let y0 = (row as f32) * (LOGO_SIZE as f32) / (target_size as f32);
        let y1 = ((row + 1) as f32) * (LOGO_SIZE as f32) / (target_size as f32);
        let ix0 = (x0.floor() as usize).min(LOGO_SIZE - 1);
        let ix1 = (x1.ceil() as usize).clamp(ix0 + 1, LOGO_SIZE);
        let iy0 = (y0.floor() as usize).min(LOGO_SIZE - 1);
        let iy1 = (y1.ceil() as usize).clamp(iy0 + 1, LOGO_SIZE);
        let mut r_sum = 0.0f32;
        let mut g_sum = 0.0f32;
        let mut b_sum = 0.0f32;
        let mut a_sum = 0.0f32;
        let mut w_sum = 0.0f32;
        for sy in iy0..iy1 {
            let wy = ((sy as f32 + 1.0).min(y1) - (sy as f32).max(y0)).max(0.0);
            for sx in ix0..ix1 {
                let wx = ((sx as f32 + 1.0).min(x1) - (sx as f32).max(x0)).max(0.0);
                let w = wx * wy;
                if w <= 0.0 {
                    continue;
                }
                let idx = (sy * LOGO_SIZE + sx) * 4;
                let a = LOGO_RGBA[idx + 3] as f32 / 255.0;
                r_sum += LOGO_RGBA[idx] as f32 * a * w;
                g_sum += LOGO_RGBA[idx + 1] as f32 * a * w;
                b_sum += LOGO_RGBA[idx + 2] as f32 * a * w;
                a_sum += a * w;
                w_sum += w;
            }
        }
        let a_norm = if w_sum > 0.0 { a_sum / w_sum } else { 0.0 };
        if a_sum <= 1e-4 {
            return [0, 0, 0, 0];
        }
        let r = (r_sum / a_sum).round().clamp(0.0, 255.0) as u8;
        let g = (g_sum / a_sum).round().clamp(0.0, 255.0) as u8;
        let b = (b_sum / a_sum).round().clamp(0.0, 255.0) as u8;
        let a = (a_norm * 255.0).round().clamp(0.0, 255.0) as u8;
        return [b, g, r, a];
    }
    // Bilinear upsample for 256x256 Explorer jumbo tile.
    let u = ((col as f32 + 0.5) * (LOGO_SIZE as f32) / (target_size as f32) - 0.5)
        .clamp(0.0, (LOGO_SIZE - 1) as f32);
    let v = ((row as f32 + 0.5) * (LOGO_SIZE as f32) / (target_size as f32) - 0.5)
        .clamp(0.0, (LOGO_SIZE - 1) as f32);
    let x0 = u.floor() as usize;
    let y0 = v.floor() as usize;
    let x1 = (x0 + 1).min(LOGO_SIZE - 1);
    let y1 = (y0 + 1).min(LOGO_SIZE - 1);
    let fx = u - x0 as f32;
    let fy = v - y0 as f32;
    let weights = [
        (x0, y0, (1.0 - fx) * (1.0 - fy)),
        (x1, y0, fx * (1.0 - fy)),
        (x0, y1, (1.0 - fx) * fy),
        (x1, y1, fx * fy),
    ];
    let mut r = 0.0f32;
    let mut g = 0.0f32;
    let mut b = 0.0f32;
    let mut a = 0.0f32;
    for (sx, sy, w) in weights {
        let idx = (sy * LOGO_SIZE + sx) * 4;
        let pa = LOGO_RGBA[idx + 3] as f32 / 255.0;
        r += LOGO_RGBA[idx] as f32 * pa * w;
        g += LOGO_RGBA[idx + 1] as f32 * pa * w;
        b += LOGO_RGBA[idx + 2] as f32 * pa * w;
        a += pa * w;
    }
    if a <= 1e-4 {
        return [0, 0, 0, 0];
    }
    [
        (b / a).round().clamp(0.0, 255.0) as u8,
        (g / a).round().clamp(0.0, 255.0) as u8,
        (r / a).round().clamp(0.0, 255.0) as u8,
        (a * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}
