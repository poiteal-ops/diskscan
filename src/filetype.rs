//! File-type groups by extension, for the treemap's colours and legend.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Video,
    Audio,
    Image,
    Archive,
    Model,
    Code,
    Executable,
    Document,
    Other,
}

impl Group {
    pub const ALL: [Group; 9] = [
        Group::Video,
        Group::Audio,
        Group::Image,
        Group::Archive,
        Group::Model,
        Group::Code,
        Group::Executable,
        Group::Document,
        Group::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Group::Video => "Video",
            Group::Audio => "Audio",
            Group::Image => "Images",
            Group::Archive => "Archives, disk images",
            Group::Model => "Models, data",
            Group::Code => "Code, text",
            Group::Executable => "Programs, libraries",
            Group::Document => "Documents",
            Group::Other => "Other",
        }
    }

    /// Base colour (sRGB).
    pub fn rgb(self) -> [u8; 3] {
        match self {
            Group::Video => [214, 82, 82],
            Group::Audio => [222, 140, 60],
            Group::Image => [218, 196, 72],
            Group::Archive => [150, 108, 196],
            Group::Model => [70, 160, 210],
            Group::Code => [92, 184, 116],
            Group::Executable => [196, 96, 160],
            Group::Document => [80, 186, 180],
            Group::Other => [138, 142, 152],
        }
    }
}

/// The group of a file, by its extension (case ignored).
pub fn group_of(name: &str) -> Group {
    let Some((_, ext)) = name.rsplit_once('.') else {
        return Group::Other;
    };
    let ext = ext.to_ascii_lowercase();
    match ext.as_str() {
        "mp4" | "mkv" | "mov" | "avi" | "wmv" | "webm" | "m4v" | "mpg" | "mpeg" | "ts" | "m2ts" | "flv" => Group::Video,
        "mp3" | "wav" | "flac" | "aac" | "ogg" | "opus" | "m4a" | "wma" | "aiff" => Group::Audio,
        "jpg" | "jpeg" | "png" | "gif" | "bmp" | "tif" | "tiff" | "webp" | "heic" | "raw" | "cr2" | "nef" | "dng"
        | "psd" | "svg" | "ico" | "exr" => Group::Image,
        "zip" | "7z" | "rar" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "iso" | "img" | "vhd" | "vhdx"
        | "vmdk" | "wim" | "cab" | "whl" | "jar" | "nupkg" | "crate" => Group::Archive,
        "safetensors" | "gguf" | "ggml" | "ckpt" | "pt" | "pth" | "bin" | "onnx" | "h5" | "pb" | "tflite" | "npy"
        | "npz" | "parquet" | "arrow" | "feather" | "db" | "sqlite" | "sqlite3" | "mdb" | "accdb" | "dbf" | "mdf"
        | "ldf" | "csv" | "tsv" | "pack" | "idx" | "rlib" | "rmeta" => Group::Model,
        "rs" | "py" | "pyc" | "pyi" | "js" | "mjs" | "cjs" | "tsx" | "jsx" | "c" | "h" | "cpp" | "hpp"
        | "cc" | "cs" | "java" | "go" | "rb" | "php" | "sql" | "sh" | "ps1" | "bat" | "cmd" | "json" | "toml"
        | "yaml" | "yml" | "xml" | "html" | "css" | "scss" | "md" | "txt" | "log" | "ini" | "cfg" | "lock"
        | "map" | "ipynb" => Group::Code,
        "exe" | "dll" | "sys" | "msi" | "msix" | "appx" | "so" | "dylib" | "lib" | "a" | "o" | "obj" | "pdb"
        | "node" | "pyd" => Group::Executable,
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "ods" | "odp" | "rtf" | "epub"
        | "pst" | "ost" | "msg" | "eml" => Group::Document,
        _ => Group::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_by_extension_ignoring_case() {
        assert_eq!(group_of("clip.MP4"), Group::Video);
        assert_eq!(group_of("flux1-dev.safetensors"), Group::Model);
        assert_eq!(group_of("python311.dll"), Group::Executable);
        assert_eq!(group_of("backup.tar.gz"), Group::Archive);
        assert_eq!(group_of("README"), Group::Other);
        assert_eq!(group_of(".gitignore"), Group::Other);
    }
}
