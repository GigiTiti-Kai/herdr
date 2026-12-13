//! Lexical link recognition only. Filesystem checks belong to click activation.
use std::path::{Path, PathBuf};

pub(crate) fn path(target: &str) -> Option<PathBuf> {
    let path = if let Some(uri_path) = target.strip_prefix("file://") {
        if !uri_path.starts_with('/') || uri_path.contains(['?', '#']) {
            return None;
        }
        PathBuf::from(crate::pane::percent_decode_utf8(uri_path)?)
    } else {
        PathBuf::from(target)
    };
    let text = path.to_str()?;
    (text.starts_with('/')
        && !text.starts_with("//")
        && !text
            .chars()
            .any(|ch| ch.is_control() || "\\:<>\"|?*".contains(ch))
        && has_media_extension(&path))
    .then_some(path)
}

fn has_media_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "png"
                    | "jpg"
                    | "jpeg"
                    | "gif"
                    | "webp"
                    | "bmp"
                    | "tif"
                    | "tiff"
                    | "avif"
                    | "heic"
                    | "mp4"
                    | "m4v"
                    | "mov"
                    | "webm"
                    | "mkv"
                    | "avi"
                    | "mpeg"
                    | "mpg"
            )
        })
}

pub(crate) fn byte_range(text: &str, clicked: usize) -> Option<std::ops::Range<usize>> {
    // The terminal supplies one whitespace-delimited token, joined across soft wraps.
    let start = text
        .find('/')
        .filter(|&start| text[..start].chars().all(|ch| "([\"'`".contains(ch)))?;
    let end = text
        .trim_end_matches([')', ']', '"', '\'', '`', ',', '.'])
        .len();
    (start <= clicked && clicked < end && path(text.get(start..end)?).is_some())
        .then_some(start..end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_media_paths_are_lexical_and_narrow() {
        for target in [
            "/home/me/動画 space.PNG",
            "file:///home/me/%E5%8B%95%E7%94%BB%20space.mp4",
        ] {
            assert!(path(target).is_some(), "{target}");
        }
        for target in [
            "https://host/a.png",
            "file://host/a.png",
            "file://%2Fhome/me/a.png",
            "//host/a.png",
            "file:////host/a.png",
            "C:\\a.png",
            "/tmp/a.exe",
            "/tmp/a.svg",
            "/tmp/a.png:evil",
            "/tmp/a\n.png",
            "file:///tmp/a%00.png",
            "file:///tmp/a.png?q=1",
            "relative.png",
        ] {
            assert!(path(target).is_none(), "{target}");
        }
        assert_eq!(byte_range("`/home/me/動画.mp4`", 10), Some(1..20));
        assert!(byte_range("https://host/a.png", 15).is_none());
        assert!(byte_range("/home/me/a.png", 14).is_none());
    }
}
