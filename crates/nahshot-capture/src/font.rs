//! System font used to draw text annotations.

use crate::CaptureError;
use std::io;

/// Regular faces, best first.
#[cfg(windows)]
const CANDIDATES: &[&str] = &[
    r"C:\Windows\Fonts\segoeui.ttf",
    r"C:\Windows\Fonts\arial.ttf",
];
#[cfg(windows)]
const BOLD_CANDIDATES: &[&str] = &[
    r"C:\Windows\Fonts\segoeuib.ttf",
    r"C:\Windows\Fonts\arialbd.ttf",
];

#[cfg(target_os = "macos")]
const CANDIDATES: &[&str] = &[
    "/System/Library/Fonts/Supplemental/Arial.ttf",
    "/Library/Fonts/Arial.ttf",
    "/System/Library/Fonts/Geneva.ttf",
];
#[cfg(target_os = "macos")]
const BOLD_CANDIDATES: &[&str] = &[
    "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
    "/Library/Fonts/Arial Bold.ttf",
];

/// The usual places of the common free faces across distributions.
#[cfg(not(any(windows, target_os = "macos")))]
const CANDIDATES: &[&str] = &[
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/usr/share/fonts/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    "/usr/share/fonts/liberation-sans/LiberationSans-Regular.ttf",
    "/usr/share/fonts/TTF/LiberationSans-Regular.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/noto/NotoSans-Regular.ttf",
];
#[cfg(not(any(windows, target_os = "macos")))]
const BOLD_CANDIDATES: &[&str] = &[
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
    "/usr/share/fonts/liberation-sans/LiberationSans-Bold.ttf",
    "/usr/share/fonts/TTF/LiberationSans-Bold.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
    "/usr/share/fonts/noto/NotoSans-Bold.ttf",
];

/// A loaded font face.
pub struct Font(fontdue::Font);

impl Font {
    /// Loads the platform's UI face (Segoe UI on Windows, Arial on macOS, DejaVu Sans
    /// or a common fallback on Linux); errors if none is usable.
    pub fn system() -> Result<Font, CaptureError> {
        first_usable(CANDIDATES)
    }

    /// The bold face matching [`Font::system`]; errors if none is usable.
    pub fn system_bold() -> Result<Font, CaptureError> {
        first_usable(BOLD_CANDIDATES)
    }

    /// Horizontal advance of `text` drawn at `size` pixels.
    pub fn text_width(&self, text: &str, size: f32) -> f32 {
        text.chars()
            .map(|c| self.0.metrics(c, size).advance_width)
            .sum()
    }

    pub(crate) fn raw(&self) -> &fontdue::Font {
        &self.0
    }
}

fn first_usable(paths: &[&str]) -> Result<Font, CaptureError> {
    let mut last = io::Error::new(io::ErrorKind::NotFound, "no system font found");
    for path in paths {
        match load(path) {
            Ok(font) => return Ok(font),
            Err(e) => last = e,
        }
    }
    Err(last.into())
}

fn load(path: &str) -> io::Result<Font> {
    let bytes = std::fs::read(path)?;
    fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default())
        .map(Font)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_font_loads_on_dev_machine() {
        assert!(Font::system().is_ok());
    }

    #[test]
    fn bold_font_loads() {
        assert!(Font::system_bold().is_ok());
    }

    #[test]
    fn text_width_grows_with_text() {
        let f = Font::system().expect("system font");
        assert_eq!(f.text_width("", 20.0), 0.0);
        assert!(f.text_width("ab", 20.0) > f.text_width("a", 20.0));
        assert!(f.text_width("a", 40.0) > f.text_width("a", 20.0));
    }
}
