//! Official component icons plus the requested Bilibili brand exception, all offline.
use gpui::{AssetSource, SharedString};
use std::borrow::Cow;
// The default component bundle excludes catalog-only icons.
gpui::assets::icon_assets!(
    RecommendationAssets,
    [
        UsersRound,
        Heart,
        CircleUserRound,
        UserRoundPen,
        Link2,
        HardDriveDownload,
        PackageOpen,
        Joystick,
        UserRoundGroup,
        BadgeCheck,
        Gem,
        TrendingUp,
        Flame,
        Crown,
        ArrowRightLeft,
        LogOut,
        Bold,
        Italic,
        Heading1,
        Heading2,
        ListOrdered,
        List,
        Table2,
        Code,
        ClipboardPaste,
        Type,
        Strikethrough,
        Download,
        Flag,
        CirclePlay,
        Share2,
        PanelRightOpen,
        PanelRightClose,
        SquarePen,
        FolderSearch,
        Gamepad2,
        ChartColumnIncreasing,
        ChartPie,
        CloudDownload,
        Trophy,
        Gpu,
        Layers,
        ArrowUpRight,
        ListChecks,
        SquareMinus,
        SquareCheckBig
    ]
);
pub struct Assets;
// Keep a stable, 1-based index. Existing shares only store the slot, never a URL.
macro_rules! player_avatars {
    ($($slot:literal),+ $(,)?) => {
        [$((concat!("app/player-", stringify!($slot), ".svg"),
            include_bytes!(concat!("../assets/players/", stringify!($slot), ".svg")) as &[u8])),+]
    };
}
pub const PLAYER_AVATARS: [(&str, &[u8]); rtx_fg_manager::recommendations::AVATAR_COUNT as usize] = player_avatars![
    1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26,
    27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50,
    51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74,
    75, 76, 77, 78, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91, 92, 93, 94, 95, 96, 97, 98,
    99, 100, 101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111, 112, 113, 114, 115, 116, 117,
    118, 119, 120, 121, 122, 123, 124, 125, 126, 127, 128, 129, 130, 131, 132, 133, 134, 135, 136,
    137, 138, 139, 140, 141, 142, 143, 144, 145, 146, 147, 148,
];

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, bytes)) = PLAYER_AVATARS.iter().find(|(name, _)| *name == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if let Some(bytes) = RecommendationAssets.load(path)? {
            return Ok(Some(bytes));
        }
        let profile_icon: Option<&'static [u8]> = match path {
            "app/card-view.svg" => Some(include_bytes!("../assets/card-view.svg")),
            "app/card-edit.svg" => Some(include_bytes!("../assets/card-edit.svg")),
            "app/card-remove.svg" => Some(include_bytes!("../assets/card-remove.svg")),
            "app/lgxnglogo.png" => Some(include_bytes!("../assets/lgxnglogo.png")),
            "app/support/alipay.jpg" => Some(include_bytes!("../assets/support/alipay.jpg")),
            "app/support/starry-pumpkin.png" => {
                Some(include_bytes!("../assets/support/starry-pumpkin.png"))
            }
            "app/support/wechat.jpg" => Some(include_bytes!("../assets/support/wechat.jpg")),
            "app/gitcode.svg" => Some(include_bytes!("../assets/gitcode.svg")),
            "app/profile-douyin.svg" => Some(include_bytes!("../assets/profile-douyin.svg")),
            "app/profile-bilibili.svg" => Some(include_bytes!("../assets/profile-bilibili.svg")),
            "app/profile-heybox.svg" => Some(include_bytes!("../assets/profile-heybox.svg")),
            _ => None,
        };
        if let Some(bytes) = profile_icon {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if path == "app/manager-backplate.svg" {
            return Ok(Some(Cow::Borrowed(include_bytes!(
                "../assets/manager-backplate.svg"
            ))));
        }
        if path == "app/manager.png" {
            return Ok(Some(Cow::Borrowed(include_bytes!("../assets/manager.png"))));
        }
        if path == "app/refresh.svg" {
            return Ok(Some(Cow::Borrowed(include_bytes!("../assets/refresh.svg"))));
        }
        if path == "app/trash.svg" {
            return Ok(Some(Cow::Borrowed(include_bytes!("../assets/trash.svg"))));
        }
        if path == "app/bilibili.svg" {
            return Ok(Some(Cow::Borrowed(include_bytes!(
                "../assets/bilibili.svg"
            ))));
        }
        if path == "app/nvidia.svg" {
            return Ok(Some(Cow::Borrowed(include_bytes!("../assets/nvidia.svg"))));
        }
        if path == "app/gpu.svg" {
            return Ok(Some(Cow::Borrowed(include_bytes!("../assets/gpu.svg"))));
        }
        if path == "app/gpu-disguise.svg" {
            return Ok(Some(Cow::Borrowed(include_bytes!(
                "../assets/gpu-disguise.svg"
            ))));
        }
        gpui::assets::Assets.load(path)
    }
    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        let mut files = gpui::assets::Assets.list(path)?;
        files.extend(
            PLAYER_AVATARS
                .iter()
                .filter(|(name, _)| name.starts_with(path))
                .map(|(name, _)| SharedString::from(*name)),
        );
        files.extend(RecommendationAssets.list(path)?);
        for name in [
            "app/card-view.svg",
            "app/card-edit.svg",
            "app/card-remove.svg",
            "app/manager.png",
            "app/lgxnglogo.png",
            "app/support/alipay.jpg",
            "app/support/wechat.jpg",
            "app/support/starry-pumpkin.png",
            "app/gitcode.svg",
            "app/profile-douyin.svg",
            "app/profile-bilibili.svg",
            "app/profile-heybox.svg",
            "app/manager-backplate.svg",
            "app/refresh.svg",
            "app/trash.svg",
            "app/bilibili.svg",
            "app/nvidia.svg",
            "app/gpu.svg",
            "app/gpu-disguise.svg",
        ] {
            if name.starts_with(path) {
                files.push(name.into());
            }
        }
        Ok(files)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn official_icons_and_windows_logo_are_available_offline() {
        for (index, (path, bytes)) in PLAYER_AVATARS.into_iter().enumerate() {
            assert_eq!(path, format!("app/player-{}.svg", index + 1));
            assert_eq!(Assets.load(path).unwrap().unwrap().as_ref(), bytes);
            let svg = std::str::from_utf8(bytes).unwrap();
            assert!(!svg.contains("href") && !svg.contains("<script"));
        }
        let icons = Assets.list("icons/").unwrap();
        assert!(icons.len() > 80);
        for icon in icons {
            let bytes = Assets.load(&icon).unwrap().unwrap();
            let svg = std::str::from_utf8(&bytes).unwrap();
            assert!(svg.contains("<svg"), "{icon}");
            assert!(!svg.contains("Font Awesome"), "{icon}");
        }
        for path in [
            "icons/cpu.svg",
            "app/card-view.svg",
            "app/card-edit.svg",
            "app/card-remove.svg",
            "icons/users-round.svg",
            "icons/link-2.svg",
            "icons/hard-drive-download.svg",
            "icons/package-open.svg",
            "icons/joystick.svg",
            "icons/user-round-group.svg",
            "icons/badge-check.svg",
            "icons/gem.svg",
            "icons/trending-up.svg",
            "icons/flame.svg",
            "icons/crown.svg",
            "app/profile-douyin.svg",
            "app/profile-heybox.svg",
            "icons/flag.svg",
            "icons/circle-play.svg",
            "icons/thumbs-up.svg",
            "icons/thumbs-down.svg",
            "app/trash.svg",
            "icons/github.svg",
            "app/gitcode.svg",
            "app/profile-bilibili.svg",
            "app/lgxnglogo.png",
            "icons/gamepad-2.svg",
            "icons/chart-column-increasing.svg",
            "icons/chart-pie.svg",
            "icons/cloud-download.svg",
            "icons/trophy.svg",
            "icons/gpu.svg",
            "icons/layers.svg",
            "icons/arrow-up-right.svg",
            "icons/triangle-alert.svg",
            "icons/check.svg",
            "icons/close.svg",
        ] {
            assert!(Assets.load(path).unwrap().is_some(), "{path}");
        }
        let logo = Assets.load("app/manager.png").unwrap().unwrap();
        let image = image::load_from_memory(&logo).unwrap();
        assert_eq!((image.width(), image.height()), (256, 256));
        let ico = image::load_from_memory_with_format(
            include_bytes!("../assets/manager.ico"),
            image::ImageFormat::Ico,
        )
        .unwrap();
        assert_eq!((ico.width(), ico.height()), (256, 256));
        assert!(Assets.load("app/nav-games.svg").is_err());
    }
}
