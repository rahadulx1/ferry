use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
    pub id: i64,
    pub name: String,
    /// Space-separated lowercase extensions without dots.
    pub extensions: String,
    pub folder: String,
}

impl Category {
    pub fn matches(&self, file_name: &str) -> bool {
        let ext = file_name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
        match ext {
            Some(e) => self.extensions.split_whitespace().any(|x| x == e),
            None => false,
        }
    }
}

/// Default categories (name, extensions); folders are `<download_dir>/<name>`.
pub const DEFAULTS: &[(&str, &str)] = &[
    ("Compressed", "zip rar 7z gz tgz tar bz2 xz zst iso"),
    ("Documents", "pdf doc docx xls xlsx ppt pptx txt rtf odt epub csv"),
    ("Music", "mp3 flac wav aac m4a ogg opus wma"),
    ("Programs", "exe msi dmg pkg deb rpm appimage apk"),
    ("Video", "mp4 mkv avi mov webm flv wmv m4v ts"),
];

pub fn classify<'a>(cats: &'a [Category], file_name: &str) -> Option<&'a Category> {
    cats.iter().find(|c| c.matches(file_name))
}
