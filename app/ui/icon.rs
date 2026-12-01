//! App-owned icons: the Lucide SVGs in `app/assets/icons/` (ISC, see `LICENSE-LUCIDE`
//! there), embedded into the binary and drawn with GPUI's `svg()`.
//!
//! To add an icon, copy its SVG from <https://lucide.dev> into `app/assets/icons/` and add
//! a line to `icons!` below.

use gpui::prelude::*;
use gpui::*;
use std::borrow::Cow;

macro_rules! icons {
    ($($name:ident => $file:literal,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub(crate) enum IconName {
            $($name,)*
        }

        impl IconName {
            pub(crate) const ALL: &'static [IconName] = &[$(IconName::$name,)*];

            /// The asset path `Assets` serves this icon from.
            pub(crate) fn path(self) -> &'static str {
                match self {
                    $(IconName::$name => concat!("rev/icons/", $file),)*
                }
            }

            fn svg(self) -> &'static [u8] {
                match self {
                    $(IconName::$name => include_bytes!(concat!("../assets/icons/", $file)),)*
                }
            }
        }
    };
}

icons! {
    ArrowDown => "arrow-down.svg",
    ArrowLeft => "arrow-left.svg",
    ArrowUp => "arrow-up.svg",
    Check => "check.svg",
    ChevronDown => "chevron-down.svg",
    ChevronRight => "chevron-right.svg",
    ChevronUp => "chevron-up.svg",
    ChevronsUpDown => "chevrons-up-down.svg",
    Close => "close.svg",
    CloudDownload => "cloud-download.svg",
    Columns2 => "columns-2.svg",
    Copy => "copy.svg",
    File => "file.svg",
    FileExclamationPoint => "file-exclamation-point.svg",
    FileMinus => "file-minus.svg",
    FilePenLine => "file-pen-line.svg",
    FilePlus => "file-plus.svg",
    FileQuestionMark => "file-question-mark.svg",
    FileSymlink => "file-symlink.svg",
    FileType => "file-type.svg",
    Files => "files.svg",
    Folder => "folder.svg",
    FolderClosed => "folder-closed.svg",
    FolderOpen => "folder-open.svg",
    GitBranch => "git-branch.svg",
    MonitorDot => "monitor-dot.svg",
    PanelLeftClose => "panel-left-close.svg",
    PanelLeftOpen => "panel-left-open.svg",
    Plus => "plus.svg",
    RefreshCw => "refresh-cw.svg",
    Rows2 => "rows-2.svg",
    Search => "search.svg",
    TextWrap => "text-wrap.svg",
}

/// An icon drawn at the current text size and colour unless sized or coloured with
/// `Styled` methods.
#[derive(IntoElement)]
pub(crate) struct Icon {
    name: IconName,
    style: StyleRefinement,
}

impl Icon {
    pub(crate) fn new(name: IconName) -> Self {
        Self {
            name,
            style: StyleRefinement::default(),
        }
    }
}

impl Styled for Icon {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Icon {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let text = window.text_style();
        let mut svg = svg()
            .path(self.name.path())
            .flex_shrink_0()
            .size(text.font_size.to_pixels(window.rem_size()))
            .text_color(text.color);
        svg.style().refine(&self.style);
        svg
    }
}

/// The app's asset source: its own icons, then gpui_kit's bundled icons, which kit
/// components (and the diff) still draw.
pub(crate) struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(icon) = IconName::ALL.iter().find(|icon| icon.path() == path) {
            return Ok(Some(Cow::Borrowed(icon.svg())));
        }
        gpui_kit::assets::AllAssets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths: Vec<SharedString> = IconName::ALL
            .iter()
            .map(|icon| icon.path())
            .filter(|icon| icon.starts_with(path))
            .map(SharedString::from)
            .collect();
        paths.extend(gpui_kit::assets::AllAssets.list(path)?);
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use super::{Assets, IconName};
    use gpui::AssetSource as _;

    #[test]
    fn every_icon_is_served_as_an_svg() {
        for icon in IconName::ALL {
            let bytes = Assets.load(icon.path()).unwrap().unwrap();
            assert!(bytes.starts_with(b"<svg"), "{icon:?}");
        }
    }
}
