//! Official component icons plus the requested Bilibili brand exception, all offline.
use gpui::{AssetSource, SharedString};
use std::borrow::Cow;
// The default component bundle excludes catalog-only icons.
gpui::assets::icon_assets!(
    RecommendationAssets,
    [
        UsersRound,
        Download,
        Flag,
        CirclePlay,
        SquarePen,
        FolderSearch,
        Gamepad2,
        ListChecks,
        SquareMinus,
        SquareCheckBig
    ]
);
pub struct Assets;
impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = RecommendationAssets.load(path)? {
            return Ok(Some(bytes));
        }
        let profile_icon: Option<&'static [u8]> = match path {
            "app/lgxnglogo.png" => Some(include_bytes!("../assets/lgxnglogo.png")),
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
        files.extend(RecommendationAssets.list(path)?);
        for name in [
            "app/manager.png",
            "app/lgxnglogo.png",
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
            "icons/users-round.svg",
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
