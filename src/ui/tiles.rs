//! What a file looks like as a tile: a hue and a line glyph per kind (the mockup's `KIND` table), special folders
//! with their place glyph, and the glyph of a place in the sidebar and the location bar.
use crate::kind::Kind;
use crate::places::PlaceIcon;
use minice_glass::glyph as g;

/// Special folders (the XDG user dirs and home) get their place glyph on the folder tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Special {
    None,
    Home,
    Desktop,
    Documents,
    Downloads,
    Pictures,
    Music,
    Videos,
    Projects,
}

/// (hue name, glyph) of an entry.
pub fn tile(kind: Kind, name: &str, is_dir: bool, special: Special) -> (&'static str, &'static str) {
    if is_dir {
        return ("honey", special_glyph(special));
    }
    let ext = crate::kind::ext_of(name).map(|e| e.to_ascii_lowercase());
    if crate::kind::is_3d_model(&ext.as_deref().unwrap_or("").to_ascii_uppercase()) {
        return ("lavender", g::CUBE);
    }
    match kind {
        Kind::Folder => ("honey", g::FOLDER),
        Kind::Code => ("mint", g::CODE),
        Kind::Pdf => ("strawberry", g::DOC),
        Kind::Archive if matches!(ext.as_deref(), Some("apk" | "deb" | "rpm" | "flatpak" | "appimage")) => ("matcha", g::CUBE),
        Kind::Archive => ("peach", g::ZIP),
        Kind::Disk => ("cocoa", g::DISC),
        Kind::Image => ("silver", g::IMAGE),
        Kind::Video => ("sky", g::VIDEO),
        Kind::Audio => ("lavender", g::MUSIC),
        Kind::Executable => ("matcha", g::TERMINAL),
        Kind::Font => ("silver", g::DOC),
        Kind::Text | Kind::Document | Kind::Generic => ("silver", g::DOC),
    }
}

pub fn special_glyph(s: Special) -> &'static str {
    match s {
        Special::None => g::FOLDER,
        Special::Home => g::HOME,
        Special::Desktop => g::DESKTOP,
        Special::Documents => g::DOC,
        Special::Downloads => g::DOWNLOAD,
        Special::Pictures => g::IMAGE,
        Special::Music => g::MUSIC,
        Special::Videos => g::VIDEO,
        Special::Projects => g::CODE,
    }
}

pub fn place_glyph(p: PlaceIcon) -> &'static str {
    match p {
        PlaceIcon::Recent => g::CLOCK,
        PlaceIcon::Home => g::HOME,
        PlaceIcon::Desktop => g::DESKTOP,
        PlaceIcon::Documents => g::DOC,
        PlaceIcon::Downloads => g::DOWNLOAD,
        PlaceIcon::Pictures => g::IMAGE,
        PlaceIcon::Music => g::MUSIC,
        PlaceIcon::Videos => g::VIDEO,
        PlaceIcon::Projects => g::CODE,
        PlaceIcon::Root | PlaceIcon::Drive => g::DRIVE,
        PlaceIcon::Removable => g::USB,
        PlaceIcon::Network => g::SERVER,
        PlaceIcon::Trash => g::TRASH,
    }
}

pub fn special_of(p: PlaceIcon) -> Option<Special> {
    Some(match p {
        PlaceIcon::Home => Special::Home,
        PlaceIcon::Desktop => Special::Desktop,
        PlaceIcon::Documents => Special::Documents,
        PlaceIcon::Downloads => Special::Downloads,
        PlaceIcon::Pictures => Special::Pictures,
        PlaceIcon::Music => Special::Music,
        PlaceIcon::Videos => Special::Videos,
        PlaceIcon::Projects => Special::Projects,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_map_to_the_mockups_tiles() {
        assert_eq!(tile(Kind::Folder, "x", true, Special::None), ("honey", g::FOLDER));
        assert_eq!(tile(Kind::Folder, "Downloads", true, Special::Downloads), ("honey", g::DOWNLOAD));
        assert_eq!(tile(Kind::Code, "Cargo.toml", false, Special::None), ("mint", g::CODE));
        assert_eq!(tile(Kind::Pdf, "a.pdf", false, Special::None).0, "strawberry");
        assert_eq!(tile(Kind::Archive, "Geist.zip", false, Special::None), ("peach", g::ZIP));
        assert_eq!(tile(Kind::Archive, "kdeconnect.apk", false, Special::None), ("matcha", g::CUBE));
        assert_eq!(tile(Kind::Disk, "cachyos.iso", false, Special::None), ("cocoa", g::DISC));
        assert_eq!(tile(Kind::Generic, "astra_v3.vrm", false, Special::None), ("lavender", g::CUBE));
        assert_eq!(tile(Kind::Text, "scene.blend", false, Special::None), ("lavender", g::CUBE));
        assert_eq!(Kind::Text.label_for("astra_v3.vrm", false), "VRM model");
        assert_eq!(tile(Kind::Text, "README.md", false, Special::None), ("silver", g::DOC));
    }
}
