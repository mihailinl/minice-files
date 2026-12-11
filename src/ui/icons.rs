//! The icon set (our own SVGs from assets/gen-icons.py), embedded in the binary.
use crate::kind::Kind;
use crate::places::PlaceIcon;
use iced::widget::svg::Handle;

macro_rules! svg {
    ($n:literal) => {
        Handle::from_memory(include_bytes!(concat!("../../assets/icons/", $n, ".svg")) as &'static [u8])
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Special {
    None,
    Home,
    Desktop,
    Documents,
    Downloads,
    Pictures,
    Music,
    Videos,
}

pub struct Icons {
    pub folder: Handle,
    pub folder_open: Handle,
    pub folder_special: [Handle; 7],
    pub kinds: [Handle; 13],
    pub disk: Handle,
    pub sym: Syms,
}

pub struct Syms {
    pub back: Handle,
    pub forward: Handle,
    pub icons: Handle,
    pub list: Handle,
    pub columns: Handle,
    pub sort: Handle,
    pub search: Handle,
    pub sidebar: Handle,
    pub close: Handle,
    pub chevron_up: Handle,
    pub chevron_down: Handle,
    pub check: Handle,
    pub folder_plus: Handle,
    pub jobs: Handle,
    pub places: [Handle; 10],
}

impl Icons {
    pub fn load() -> Self {
        Self {
            folder: svg!("folder"),
            folder_open: svg!("folder-open"),
            folder_special: [svg!("folder-home"), svg!("folder-desktop"), svg!("folder-documents"), svg!("folder-downloads"), svg!("folder-pictures"), svg!("folder-music"), svg!("folder-videos")],
            kinds: [
                svg!("folder"),
                svg!("text"),
                svg!("image"),
                svg!("video"),
                svg!("audio"),
                svg!("archive"),
                svg!("code"),
                svg!("pdf"),
                svg!("executable"),
                svg!("disk"),
                svg!("document"),
                svg!("font"),
                svg!("generic"),
            ],
            disk: svg!("disk"),
            sym: Syms {
                back: svg!("sym-back"),
                forward: svg!("sym-forward"),
                icons: svg!("sym-icons"),
                list: svg!("sym-list"),
                columns: svg!("sym-columns"),
                sort: svg!("sym-sort"),
                search: svg!("sym-search"),
                sidebar: svg!("sym-sidebar"),
                close: svg!("sym-close"),
                chevron_up: svg!("sym-chevron-up"),
                chevron_down: svg!("sym-chevron-down"),
                check: svg!("sym-check"),
                folder_plus: svg!("sym-folder-plus"),
                jobs: svg!("sym-jobs"),
                places: [
                    svg!("sym-home"),
                    svg!("sym-desktop"),
                    svg!("sym-documents"),
                    svg!("sym-downloads"),
                    svg!("sym-pictures"),
                    svg!("sym-music"),
                    svg!("sym-videos"),
                    svg!("sym-root"),
                    svg!("sym-drive"),
                    svg!("sym-trash"),
                ],
            },
        }
    }

    pub fn kind(&self, k: Kind) -> &Handle {
        &self.kinds[k as usize]
    }

    pub fn folder_for(&self, s: Special) -> &Handle {
        match s {
            Special::None => &self.folder,
            s => &self.folder_special[s as usize - 1],
        }
    }

    pub fn place(&self, p: PlaceIcon) -> &Handle {
        &self.sym.places[p as usize]
    }
}
