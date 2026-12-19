//! File-type groups by extension, and the treemap's colours.
//!
//! Each group has a base colour. A file's colour is its group's colour, lighter or darker
//! by a hash of its extension, so `.dll` and `.sys` are both "programs" blue but not the
//! same blue. Extensions no group knows get a muted tint of their own instead of flat grey.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Executable,
    Media,
    Archive,
    Image,
    Document,
    Code,
    Model,
    Game,
    Other,
}

impl Group {
    /// Legend order, which is also the palette's slot order (see [`Group::rgb`]).
    pub const ALL: [Group; 9] = [
        Group::Executable,
        Group::Media,
        Group::Archive,
        Group::Image,
        Group::Document,
        Group::Code,
        Group::Model,
        Group::Game,
        Group::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Group::Executable => "Programs, libraries",
            Group::Media => "Video, audio",
            Group::Archive => "Archives, backups",
            Group::Image => "Images",
            Group::Document => "Documents",
            Group::Code => "Code, text, logs",
            Group::Model => "Models, data",
            Group::Game => "Game data",
            Group::Other => "Other",
        }
    }

    /// Base colour (sRGB).
    ///
    /// A colour-blind-safe categorical palette (dark-surface steps), used in its validated
    /// slot order: each colour is clearly apart from its neighbours under red-green and
    /// blue-yellow colour blindness, and the first three stay apart from *every* other
    /// slot. The three most common kinds of file on a typical drive get those three, since
    /// in a treemap any two types can end up side by side. "Other" is a neutral grey.
    pub fn rgb(self) -> [u8; 3] {
        match self {
            Group::Executable => [0x33, 0x8c, 0xed], // blue
            Group::Media => [0xe7, 0x66, 0x24],      // orange
            Group::Archive => [0x00, 0xa8, 0x88],    // aqua
            Group::Image => [0xd2, 0x8e, 0x05],      // yellow
            Group::Document => [0xe2, 0x4d, 0x8b],   // magenta
            Group::Code => [0x0a, 0xac, 0x23],       // green
            Group::Model => [0x98, 0x87, 0xef],      // violet
            Group::Game => [0xeb, 0x62, 0x63],       // red
            Group::Other => [138, 142, 152],
        }
    }
}

/// A file's extension, lowercased; `None` for no extension or a dot-file like `.gitignore`.
pub fn extension(name: &str) -> Option<String> {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => Some(ext.to_ascii_lowercase()),
        _ => None,
    }
}

/// The group of a file, by its extension (case ignored).
pub fn group_of(name: &str) -> Group {
    extension(name).map_or(Group::Other, |ext| group_of_ext(&ext))
}

/// The group of a lowercase extension.
pub fn group_of_ext(ext: &str) -> Group {
    match ext {
        "mp4" | "mkv" | "mov" | "avi" | "wmv" | "webm" | "m4v" | "mpg" | "mpeg" | "ts" | "m2ts" | "mts" | "flv"
        | "3gp" | "vob" | "ogv" | "bik" | "bk2" | "usm" | "mp3" | "wav" | "flac" | "aac" | "ogg" | "opus" | "m4a"
        | "wma" | "aiff" | "aif" | "ape" | "alac" | "dsf" | "mid" | "midi" | "wem" | "bnk" | "fsb" => Group::Media,
        "jpg" | "jpeg" | "png" | "gif" | "bmp" | "tif" | "tiff" | "webp" | "heic" | "heif" | "avif" | "jxl" | "raw"
        | "cr2" | "cr3" | "nef" | "arw" | "orf" | "rw2" | "raf" | "dng" | "psd" | "xcf" | "kra" | "svg" | "ico"
        | "exr" | "hdr" | "tga" | "dds" => Group::Image,
        "zip" | "zipx" | "7z" | "rar" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "lz4" | "lzma" | "iso"
        | "img" | "dmg" | "vhd" | "vhdx" | "vmdk" | "vdi" | "qcow2" | "wim" | "esd" | "cab" | "whl" | "jar"
        | "nupkg" | "crate" | "bak" | "tib" | "vbk" | "vib" => Group::Archive,
        "safetensors" | "gguf" | "ggml" | "ckpt" | "pt" | "pth" | "bin" | "onnx" | "h5" | "hdf5" | "pb"
        | "tflite" | "npy" | "npz" | "parquet" | "arrow" | "feather" | "jsonl" | "db" | "sqlite" | "sqlite3"
        | "mdb" | "accdb" | "dbf" | "mdf" | "ldf" | "ndf" | "edb" | "ldb" | "csv" | "tsv" | "dat" | "dmp"
        | "mdmp" | "pack" | "idx" | "rlib" | "rmeta" => Group::Model,
        "rs" | "py" | "pyc" | "pyi" | "js" | "mjs" | "cjs" | "tsx" | "jsx" | "vue" | "svelte" | "c" | "h"
        | "cpp" | "hpp" | "cc" | "cs" | "java" | "kt" | "swift" | "go" | "rb" | "php" | "lua" | "r" | "dart"
        | "sql" | "sh" | "ps1" | "psm1" | "bat" | "cmd" | "json" | "toml" | "yaml" | "yml" | "xml" | "xaml"
        | "html" | "css" | "scss" | "md" | "txt" | "log" | "etl" | "evtx" | "ini" | "cfg" | "conf" | "config"
        | "inf" | "reg" | "manifest" | "mum" | "lock" | "map" | "ipynb" | "csproj" | "vcxproj" | "sln"
        | "props" | "targets" => Group::Code,
        "exe" | "dll" | "sys" | "mui" | "efi" | "ocx" | "cpl" | "scr" | "drv" | "ax" | "winmd" | "tlb" | "msi"
        | "msp" | "msix" | "appx" | "so" | "dylib" | "lib" | "a" | "o" | "obj" | "pdb" | "node" | "pyd" => {
            Group::Executable
        }
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "ods" | "odp" | "odg" | "rtf"
        | "epub" | "xps" | "oxps" | "chm" | "one" | "vsdx" | "pst" | "ost" | "msg" | "eml" => Group::Document,
        "pak" | "utoc" | "ucas" | "uasset" | "uexp" | "ubulk" | "umap" | "bundle" | "assets" | "ress"
        | "resource" | "unity3d" | "vpk" | "bsp" | "vtf" | "mdl" | "gcf" | "bsa" | "ba2" | "esm" | "esp"
        | "forge" | "big" | "wad" | "pck" | "rpf" | "sga" | "xnb" | "cpk" | "ggpk" | "rpa" | "acf" | "sav"
        | "dem" => Group::Game,
        _ => Group::Other,
    }
}

/// The treemap colour of a file (sRGB): its group's colour, varied by extension.
pub fn file_rgb(name: &str) -> [u8; 3] {
    let Some(ext) = extension(name) else {
        return Group::Other.rgb();
    };
    let group = group_of_ext(&ext);
    let seed = hash(&ext);
    if group == Group::Other {
        // An unknown extension: a muted tint with a hue of its own, so a folder full of
        // unrecognised files isn't one flat grey. Low saturation keeps it apart from the
        // named groups' strong colours.
        let hue = (seed % 360) as f32;
        let light = 0.50 + spread(seed >> 9, 0.08);
        return hsl_to_rgb(hue, 0.15, light);
    }
    // Lightness only: hue shifts would blur the palette's colour-blind-safe spacing,
    // while lighter and darker shades stay visible with any colour vision.
    vary(group.rgb(), seed, 0.0, 0.10)
}

/// Shift a colour's hue by up to `hue` degrees and its lightness by up to `light`
/// (0..1 scale), by amounts taken from `seed`. Used to tell extensions, or items,
/// apart within one colour family.
pub fn vary(rgb: [u8; 3], seed: u32, hue: f32, light: f32) -> [u8; 3] {
    let (h, s, l) = rgb_to_hsl(rgb);
    let h = (h + spread(seed, hue)).rem_euclid(360.0);
    let l = (l + spread(seed >> 11, light)).clamp(0.2, 0.8);
    hsl_to_rgb(h, s, l)
}

/// A value in -max..=max, from the low bits of `seed`.
fn spread(seed: u32, max: f32) -> f32 {
    ((seed & 0x3FF) as f32 / 1023.0 * 2.0 - 1.0) * max
}

/// FNV-1a, so the same extension gets the same colour on every run.
pub fn hash(s: &str) -> u32 {
    s.bytes().fold(0x811c_9dc5_u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193))
}

/// sRGB to (hue 0..360, saturation 0..1, lightness 0..1).
fn rgb_to_hsl([r, g, b]: [u8; 3]) -> (f32, f32, f32) {
    let (r, g, b) = (f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d == 0.0 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h, s, l)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [u8; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let to8 = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    [to8(r), to8(g), to8(b)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_by_extension_ignoring_case() {
        assert_eq!(group_of("clip.MP4"), Group::Media);
        assert_eq!(group_of("song.flac"), Group::Media);
        assert_eq!(group_of("flux1-dev.safetensors"), Group::Model);
        assert_eq!(group_of("python311.dll"), Group::Executable);
        assert_eq!(group_of("backup.tar.gz"), Group::Archive);
        assert_eq!(group_of("pakchunk0-Windows.pak"), Group::Game);
        assert_eq!(group_of("README"), Group::Other);
        assert_eq!(group_of(".gitignore"), Group::Other);
        assert_eq!(group_of("trailing."), Group::Other);
    }

    #[test]
    fn hsl_round_trips() {
        for g in Group::ALL {
            let (h, s, l) = rgb_to_hsl(g.rgb());
            let back = hsl_to_rgb(h, s, l);
            for (a, b) in back.iter().zip(g.rgb()) {
                assert!(a.abs_diff(b) <= 1, "{g:?}: {back:?} vs {:?}", g.rgb());
            }
        }
    }

    #[test]
    fn extensions_get_stable_distinct_shades_of_their_group() {
        let dll = file_rgb("a.dll");
        let sys = file_rgb("b.SYS");
        assert_eq!(dll, file_rgb("other.DLL"), "same extension, same colour");
        assert_ne!(dll, sys, "different extensions differ");
        // ...but keep the group's hue: only lightness varies.
        let (base_h, _, _) = rgb_to_hsl(Group::Executable.rgb());
        for c in [dll, sys] {
            let (h, _, _) = rgb_to_hsl(c);
            let d = (h - base_h).abs().min(360.0 - (h - base_h).abs());
            assert!(d <= 2.0, "hue {h} moved away from {base_h}");
        }
    }

    #[test]
    fn unknown_extensions_are_tinted_not_flat_grey() {
        let a = file_rgb("x.qqq");
        let b = file_rgb("y.zzz");
        assert_ne!(a, b);
        assert_ne!(a, Group::Other.rgb());
        let (_, s, _) = rgb_to_hsl(a);
        assert!(s > 0.05 && s < 0.25, "muted tint, got saturation {s}");
        assert_eq!(file_rgb("no_extension"), Group::Other.rgb());
    }
}
