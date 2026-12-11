//! Embedded Lucide SVG icons (`lucide-static`, ISC license) rendered via GPUI's native `svg()`.

use gpui::{AssetSource, Hsla, Result, SharedString, Styled, Svg, px, svg};
use std::borrow::Cow;

/// All bundled Lucide icons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    House,
    Library,
    Search,
    RefreshCw,
    Play,
    Pause,
    SkipBack,
    SkipForward,
    Lyrics,
    Queue,
    VolumeMute,
    VolumeLow,
    VolumeHigh,
    Close,
    Shuffle,
    Repeat,
    RepeatOne,
    Heart,
    HeartFilled,
    Plus,
    Ellipsis,
    Infinity,
    Dices,
    Trash,
    ListPlus,
}

impl Icon {
    pub const fn path(self) -> &'static str {
        match self {
            Self::House => "icons/house.svg",
            Self::Library => "icons/library.svg",
            Self::Search => "icons/search.svg",
            Self::RefreshCw => "icons/refresh-cw.svg",
            Self::Play => "icons/play.svg",
            Self::Pause => "icons/pause.svg",
            Self::SkipBack => "icons/skip-back.svg",
            Self::SkipForward => "icons/skip-forward.svg",
            Self::Lyrics => "icons/message-square-quote.svg",
            Self::Queue => "icons/list-music.svg",
            Self::VolumeMute => "icons/volume-x.svg",
            Self::VolumeLow => "icons/volume-1.svg",
            Self::VolumeHigh => "icons/volume-2.svg",
            Self::Close => "icons/x.svg",
            Self::Shuffle => "icons/shuffle.svg",
            Self::Repeat => "icons/repeat.svg",
            Self::RepeatOne => "icons/repeat-1.svg",
            Self::Heart => "icons/heart.svg",
            Self::HeartFilled => "icons/heart-filled.svg",
            Self::Plus => "icons/plus.svg",
            Self::Ellipsis => "icons/ellipsis.svg",
            Self::Infinity => "icons/infinity.svg",
            Self::Dices => "icons/dices.svg",
            Self::Trash => "icons/trash-2.svg",
            Self::ListPlus => "icons/list-plus.svg",
        }
    }
}

/// Render a crisp Lucide SVG icon tinted with `color`.
pub fn icon(kind: Icon, size: f32, color: Hsla) -> Svg {
    svg().path(kind.path()).size(px(size)).text_color(color)
}

/// Self-contained GPUI asset source serving the embedded Lucide SVGs.
pub struct EmbeddedAssets;

impl AssetSource for EmbeddedAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let bytes: Option<&'static [u8]> = match path {
            "icons/house.svg" => Some(include_bytes!("../../assets/icons/house.svg")),
            "icons/library.svg" => Some(include_bytes!("../../assets/icons/library.svg")),
            "icons/search.svg" => Some(include_bytes!("../../assets/icons/search.svg")),
            "icons/refresh-cw.svg" => Some(include_bytes!("../../assets/icons/refresh-cw.svg")),
            "icons/play.svg" => Some(include_bytes!("../../assets/icons/play.svg")),
            "icons/pause.svg" => Some(include_bytes!("../../assets/icons/pause.svg")),
            "icons/skip-back.svg" => Some(include_bytes!("../../assets/icons/skip-back.svg")),
            "icons/skip-forward.svg" => Some(include_bytes!("../../assets/icons/skip-forward.svg")),
            "icons/message-square-quote.svg" => {
                Some(include_bytes!("../../assets/icons/message-square-quote.svg"))
            }
            "icons/list-music.svg" => Some(include_bytes!("../../assets/icons/list-music.svg")),
            "icons/volume-x.svg" => Some(include_bytes!("../../assets/icons/volume-x.svg")),
            "icons/volume-1.svg" => Some(include_bytes!("../../assets/icons/volume-1.svg")),
            "icons/volume-2.svg" => Some(include_bytes!("../../assets/icons/volume-2.svg")),
            "icons/x.svg" => Some(include_bytes!("../../assets/icons/x.svg")),
            "icons/shuffle.svg" => Some(include_bytes!("../../assets/icons/shuffle.svg")),
            "icons/repeat.svg" => Some(include_bytes!("../../assets/icons/repeat.svg")),
            "icons/repeat-1.svg" => Some(include_bytes!("../../assets/icons/repeat-1.svg")),
            "icons/heart.svg" => Some(include_bytes!("../../assets/icons/heart.svg")),
            "icons/heart-filled.svg" => Some(include_bytes!("../../assets/icons/heart-filled.svg")),
            "icons/plus.svg" => Some(include_bytes!("../../assets/icons/plus.svg")),
            "icons/ellipsis.svg" => Some(include_bytes!("../../assets/icons/ellipsis.svg")),
            "icons/infinity.svg" => Some(include_bytes!("../../assets/icons/infinity.svg")),
            "icons/dices.svg" => Some(include_bytes!("../../assets/icons/dices.svg")),
            "icons/trash-2.svg" => Some(include_bytes!("../../assets/icons/trash-2.svg")),
            "icons/list-plus.svg" => Some(include_bytes!("../../assets/icons/list-plus.svg")),
            _ => None,
        };
        Ok(bytes.map(Cow::Borrowed))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        if path.is_empty() || path == "icons" {
            Ok(vec![
                "icons/house.svg".into(),
                "icons/library.svg".into(),
                "icons/search.svg".into(),
                "icons/refresh-cw.svg".into(),
                "icons/play.svg".into(),
                "icons/pause.svg".into(),
                "icons/skip-back.svg".into(),
                "icons/skip-forward.svg".into(),
                "icons/message-square-quote.svg".into(),
                "icons/list-music.svg".into(),
                "icons/volume-x.svg".into(),
                "icons/volume-1.svg".into(),
                "icons/volume-2.svg".into(),
                "icons/x.svg".into(),
                "icons/shuffle.svg".into(),
                "icons/repeat.svg".into(),
                "icons/repeat-1.svg".into(),
                "icons/heart.svg".into(),
                "icons/heart-filled.svg".into(),
                "icons/plus.svg".into(),
                "icons/ellipsis.svg".into(),
                "icons/infinity.svg".into(),
                "icons/dices.svg".into(),
                "icons/trash-2.svg".into(),
                "icons/list-plus.svg".into(),
            ])
        } else {
            Ok(Vec::new())
        }
    }
}
