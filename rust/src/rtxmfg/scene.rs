//! MFG 1.8 scene feed. Game evidence is collected before any files are written.
//! The game's Streamline installation is never a deployment target.
use super::{INTERPOSER, INTERPOSER_HASH, PLUGIN_INTERPOSER};
use crate::{core, diagnostics, mfg_nightly, mfg_plugin, runtime_files, scanner};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::Path};

pub(crate) const PRIVATE: [&str; 7] = [
    INTERPOSER,
    PLUGIN_INTERPOSER,
    "OptiScaler/streamline/nvngx_dlssg.dll",
    "OptiScaler/streamline/sl.common.dll",
    "OptiScaler/streamline/sl.dlss_g.dll",
    "OptiScaler/streamline/sl.reflex.dll",
    "OptiScaler/streamline/sl.pcl.dll",
];

pub(crate) const SR: [&str; 3] = [
    "OptiScaler/streamline/nvngx_dlss.dll",
    "OptiScaler/streamline/sl.dlss.dll",
    "OptiScaler/streamline/NVIDIA-LICENSE.txt",
];

/// XeFG does not search the host's Streamline directory. Specify a relative
/// path only for an automatic setting in a manager-created configuration.
pub(crate) fn private_sr_path(bytes: &[u8]) -> Result<Option<Vec<u8>>> {
    let (text, _) = diagnostics::decode_ini(bytes)?;
    if diagnostics::ini_value(&text, "Libraries", "NvngxDlssPath")?
        .is_some_and(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
    {
        return Ok(None);
    }
    diagnostics::edit_ini(bytes, "Libraries", "NvngxDlssPath", SR[0]).map(Some)
}

// Fixed cleanup allowlist. The installation record also has to contain each
// file with its exact bundled digest before cleanup may consider it.
pub(crate) const ALL_PRIVATE: [&str; 20] = [
    PRIVATE[0],
    PRIVATE[1],
    PRIVATE[2],
    PRIVATE[3],
    PRIVATE[4],
    PRIVATE[5],
    PRIVATE[6],
    SR[0],
    SR[1],
    SR[2],
    "OptiScaler/plugins/MFGUnlock-Streamline/sl.interposer.dll",
    "OptiScaler/plugins/MFGUnlock-Streamline/sl.common.dll",
    "OptiScaler/plugins/MFGUnlock-Streamline/sl.dlss_g.dll",
    "OptiScaler/plugins/MFGUnlock-Streamline/sl.reflex.dll",
    "OptiScaler/plugins/MFGUnlock-Streamline/sl.pcl.dll",
    "OptiScaler/plugins/MFGUnlock-Streamline/nvngx_dlssg.dll",
    "OptiScaler/plugins/MFGUnlock-Streamline/RTXFG-Streamline-LICENSE.txt",
    "OptiScaler/plugins/MFGUnlock-Streamline/sl.dlss.dll",
    "OptiScaler/plugins/MFGUnlock-Streamline/nvngx_dlss.dll",
    "OptiScaler/plugins/MFGUnlock-Streamline/NVIDIA-LICENSE.txt",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Input {
    Dlss,
    Nvngx,
    Fsr,
    Xe,
    Upscaler,
    Plugin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Route {
    input: Input,
    rtx: bool,
    vulkan: bool,
    native_dlss: bool,
    // Only needed at deployment, never for replaying the INI recovery log.
    #[serde(skip)]
    native_model: bool,
    #[serde(skip)]
    native_plugin: bool,
    // Recovery reproduces the exact INI edits made by the installing release.
    // Old receipts predate the Vulkan feed and must stay byte-for-byte valid.
    #[serde(default)]
    vulkan_feed: bool,
    // A player may have selected XeFG after the old host was installed.
    // Persist the routing decision, never rewrite the original INI backup.
    #[serde(default)]
    vulkan_xefg: bool,
}
fn has_rtx() -> bool {
    // CUDA names are independent of the display name chosen in the manager.
    let is_rtx = |s: &str| {
        s.to_ascii_uppercase()
            .split_whitespace()
            .any(|w| w == "RTX")
    };
    if let Ok(gpus) = crate::win::gpu_names()
        && !gpus.is_empty()
    {
        return gpus.iter().any(|(name, _)| is_rtx(name));
    }
    crate::gpu_alias::enumerate().is_ok_and(|devices| {
        devices
            .iter()
            .any(|d| is_rtx(d.original_name.as_deref().unwrap_or(&d.name)))
    })
}

impl Route {
    fn choose(e: &scanner::Evidence, rtx: bool, vulkan: bool) -> Result<Self> {
        ensure!(
            !e.limited,
            "无法确认游戏的原生组件，未改动游戏文件。请刷新后重试。"
        );
        let has = |name: &str| {
            e.frame_integration_paths.iter().any(|path| {
                path.file_name()
                    .is_some_and(|n| n.eq_ignore_ascii_case(name))
            })
        };
        let native_dlss = e.has_dlss_input();
        let input = if has("sl.dlss_g.dll") {
            Input::Dlss
        } else if has("nvngx_dlssg.dll") || e.frame_generation {
            Input::Nvngx
        } else if has("libxess_fg.dll") {
            Input::Xe
        } else if e.mfg_fsr_frame_input
            || [
                "amd_fidelityfx_dx12.dll",
                "amd_fidelityfx_vk.dll",
                "ffx_fsr3_x64.dll",
                "ffx_fsr3frameinterpolation_x64.dll",
            ]
            .iter()
            .any(|n| has(n))
        {
            Input::Fsr
        } else if native_dlss || e.mfg_other_upscaler || has("ffx_fsr3upscaler_x64.dll") {
            Input::Upscaler
        } else {
            Input::Plugin
        };
        Ok(Self {
            input,
            rtx,
            vulkan,
            native_dlss,
            native_model: e.super_resolution,
            native_plugin: e.super_resolution_plugin,
            vulkan_feed: false,
            vulkan_xefg: false,
        })
    }
    pub(crate) fn detect(target: &core::DeploymentTarget, version: Option<&str>) -> Result<Self> {
        ensure!(!target.is_custom(), "MFG 1.8 请安装到游戏主程序所在目录");
        let e = scanner::inspect_for_installation(&target.game_exe);
        let vulkan = target
            .game_exe
            .file_stem()
            .is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().contains("vulkan"))
            || e.frame_integration_paths.iter().any(|p| {
                p.file_name()
                    .is_some_and(|n| n.eq_ignore_ascii_case("amd_fidelityfx_vk.dll"))
            }) && !e.frame_integration_paths.iter().any(|p| {
                p.file_name()
                    .is_some_and(|n| n.eq_ignore_ascii_case("amd_fidelityfx_dx12.dll"))
            });
        Ok(Self {
            vulkan_feed: super::vulkan_feed(version),
            ..Self::choose(&e, has_rtx(), vulkan)?
        })
    }

    pub(super) fn supplement(self, plugin: bool) -> super::supplement::Status {
        use super::supplement::{Plan, Status};
        if !plugin {
            return Status::Unsupported;
        }
        if !matches!(self.input, Input::Upscaler | Input::Plugin) {
            return Status::Native;
        }
        if !self.rtx || (self.vulkan && !self.vulkan_feed) {
            return Status::Unsupported;
        }
        Status::Offer(if self.native_dlss {
            Plan::FrameGeneration
        } else {
            Plan::WithSuperResolution
        })
    }
    fn companion(self, plugin: bool) -> Option<&'static str> {
        if !self.rtx || self.native_dlss || (self.vulkan && !self.vulkan_feed) {
            return None;
        }
        if plugin {
            (self.input == Input::Plugin).then_some(PLUGIN_INTERPOSER)
        } else {
            Some(INTERPOSER)
        }
    }
    pub(crate) fn uses_feed(self) -> bool {
        self.input == Input::Plugin && (!self.vulkan || self.vulkan_feed)
    }

    pub(crate) fn needs_model(self) -> bool {
        self.rtx && !self.vulkan && !self.native_model
    }
    pub(crate) fn needs_plugin(self) -> bool {
        self.rtx && !self.vulkan && !self.native_plugin
    }

    pub(crate) fn with_vulkan_feed(self, xefg: bool) -> Self {
        Self {
            vulkan_feed: true,
            vulkan_xefg: self.vulkan && xefg,
            ..self
        }
    }
    pub(crate) fn routes_xefg(self) -> bool {
        self.vulkan && self.vulkan_xefg
    }

    pub(crate) fn edits(self) -> Vec<(&'static str, &'static str)> {
        let mut edits = vec![(
            "FGInput",
            match self.input {
                Input::Dlss => "DLSSG",
                Input::Nvngx => "NvngxFG",
                Input::Fsr => "FSRFG",
                Input::Xe => "XeFG",
                Input::Upscaler => "Upscaler",
                Input::Plugin => "Plugin",
            },
        )];
        if self.input == Input::Plugin {
            edits.push(("CustomFGInput", "MFGUnlocker"));
            edits.push(("Enabled", "true"));
        }
        edits.push((
            "FGOutput",
            if self.rtx || self.vulkan {
                "DLSSG"
            } else {
                "XeFG"
            },
        ));
        if !self.rtx && self.vulkan {
            edits.push(("FGNvngxReplacement", "MFGUnlocker"));
        }
        edits
    }
    pub(crate) fn configure(self, bytes: &[u8]) -> Result<Vec<u8>> {
        let configured = self.configure_with(bytes, diagnostics::IniSyntax::Current)?;
        if self.needs_model()
            && let Some(out) = private_sr_path(&configured)?
        {
            return Ok(out);
        }
        Ok(configured)
    }

    pub(crate) fn configure_with(
        self,
        bytes: &[u8],
        syntax: diagnostics::IniSyntax,
    ) -> Result<Vec<u8>> {
        ensure!(
            self.input != Input::Plugin || self.uses_feed(),
            "无原生输入的游戏请使用 DX11 或 DX12，Vulkan 不支持场景输入"
        );
        let (text, _) = diagnostics::decode_ini(bytes)?;
        let mut out = bytes.to_vec();
        if self.vulkan_feed && self.rtx {
            // Auto can select a third-party FSR provider. Honour a deliberate
            // choice of generator, including the Vulkan XeFG migration below.
            let provider = syntax.value(&text, "FrameGen", "FGNvngxReplacement")?;
            if provider
                .as_deref()
                .is_none_or(|p| p.is_empty() || p.eq_ignore_ascii_case("auto"))
            {
                out = syntax.edit(&out, "FrameGen", "FGNvngxReplacement", "None")?;
            }
        }
        for (key, value) in self.edits() {
            let old = syntax.value(&text, "FrameGen", key)?.unwrap_or_default();
            if self.vulkan
                && key == "FGOutput"
                && (self.routes_xefg() || old.eq_ignore_ascii_case("XeFG"))
            {
                out = syntax.edit(&out, "FrameGen", "FGNvngxReplacement", "MFGUnlocker")?;
            }
            out = syntax.edit(&out, "FrameGen", key, value)?;
        }
        Ok(out)
    }
}

/// Recognise only NVIDIA files already pinned in the manager plus the single
/// interposer published with MFG. Never trust a deletion path from a game INI.
pub(crate) fn validate_private(record: &core::Record, names: &mut Vec<String>) -> Result<()> {
    let plugin = record.proxy == mfg_plugin::ENTRY;
    use runtime_files::renodx;
    let assets = renodx::assets_for(renodx::Route::PrivateWithSr)?;
    for path in PRIVATE.into_iter().chain(SR) {
        let Some(hash) = record.hashes.get(path) else {
            continue;
        };
        let trusted = match path {
            INTERPOSER => !plugin && hash == INTERPOSER_HASH,
            PLUGIN_INTERPOSER if hash == INTERPOSER_HASH => plugin,
            _ => {
                plugin
                    && path
                        .strip_prefix("OptiScaler/streamline/")
                        .and_then(|name| assets.get(name))
                        .is_some_and(|a| a.sha256 == *hash)
            }
        };
        ensure!(trusted, "MFG 配套组件与部署记录不符");
        names.push(path.into());
    }
    super::supplement::validate_private(record, names)
}

fn check_interposer(bytes: &[u8]) -> Result<()> {
    ensure!(
        core::hash(bytes) == INTERPOSER_HASH,
        "MFG 2.14.1 配套组件校验失败"
    );
    #[cfg(windows)]
    {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("sl.interposer.dll");
        fs::write(&path, bytes)?;
        ensure!(
            crate::win::authenticode_thumbprint(&path)?
                == "B66776FC8E70C58ED98199E8391264C827AAC534",
            "MFG 2.14.1 的 NVIDIA 签名无效"
        );
    }
    Ok(())
}

/// Use the host's private output binaries only for DLSSG output. The dedicated
/// 2.14.1 launcher is selected for RTX scene feed, never copied to the game root.
pub(crate) fn prepare(
    target: &core::DeploymentTarget,
    route: Route,
    plugin: bool,
    data: &mut BTreeMap<String, Vec<u8>>,
    existing: Option<&core::Record>,
) -> Result<()> {
    let owned = |name: &str| existing.is_some_and(|r| r.hashes.contains_key(name));
    let interposer = data.remove(INTERPOSER).context("缺少 MFG 2.14.1 组件")?;
    check_interposer(&interposer)?;
    let host = plugin && target.mfg_host_entry != mfg_nightly::EXISTING_ONLY;
    if host {
        runtime_files::opti_streamline::verify_bundle_members(data)?;
        // The download plan is a union across all selected games. Re-check
        // each directory while locked. Never overwrite a game's own SR files.
        for (name, needed) in [
            (SR[0], route.needs_model()),
            (SR[1], route.needs_plugin()),
            (SR[2], route.needs_model()),
        ] {
            if !needed {
                data.remove(name);
            } else {
                ensure!(
                    data.contains_key(name),
                    "缺少 DLSS 超分辨率组件：{name}，请重新安装"
                );
            }
        }
        runtime_files::opti_streamline::verify_mfg_sr(data)?;
        if !route.rtx && !route.vulkan {
            for path in &PRIVATE[1..] {
                data.remove(*path);
            }
        }
    }
    super::supplement::reconcile(target, route, plugin, data, existing)?;
    if let Some(path) = route.companion(plugin) {
        data.insert(path.into(), interposer);
    }
    for name in PRIVATE.into_iter().chain(SR) {
        if !data.contains_key(name) || owned(name) {
            continue;
        }
        let dst = core::no_links(&target.directory.join(name))?;
        if dst.try_exists()? {
            ensure!(
                dst.is_file() && core::digest(&dst)? == core::hash(&data[name]),
                "已有不同版本的 {name}，未覆盖。请先还原原来的补丁。"
            );
            // An identical external dependency can be used without claiming ownership.
            data.remove(name);
        }
    }
    Ok(())
}

/// On first launch MFG consumes files left beside the EXE. Refuse an
/// unowned earlier install instead of letting it clobber the new settings.
pub(crate) fn preflight(dir: &Path, existing: Option<&core::Record>) -> Result<()> {
    if let Some(r) = existing
        && r.backend == super::BACKEND
        && r.config_name() == super::MOD_CONFIG
    {
        return Ok(());
    }
    let folder = core::no_links(&dir.join(super::MOD_FOLDER))?;
    ensure!(
        !folder.try_exists()? || (folder.is_dir() && fs::read_dir(&folder)?.next().is_none()),
        "已有 MFG-Unlocker 配置，请先备份并移走原目录"
    );
    if existing.is_none() {
        for name in super::folder_sidecars().chain([super::CONFIG]) {
            ensure!(
                !core::no_links(&dir.join(name))?.try_exists()?,
                "已有 {name}，请先备份并移走旧版 MFG 文件"
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_model_and_plugin_are_three_different_questions() -> Result<()> {
        for mask in 0..64 {
            let model = mask & 1 != 0;
            let plugin = mask & 2 != 0;
            let vk = mask & 4 != 0;
            let rtx = mask & 8 != 0;
            let fsr = mask & 16 != 0;
            let other = mask & 32 != 0;
            let evidence = scanner::Evidence {
                super_resolution: model,
                super_resolution_plugin: plugin,
                mfg_fsr_frame_input: fsr,
                mfg_other_upscaler: other,
                ..Default::default()
            };
            let route = Route::choose(&evidence, rtx, vk)?;
            assert_eq!(route.needs_model(), rtx && !vk && !model);
            assert_eq!(route.needs_plugin(), rtx && !vk && !plugin);
            let expected = if fsr {
                Input::Fsr
            } else if model || plugin || other {
                Input::Upscaler
            } else {
                Input::Plugin
            };
            assert_eq!(route.input, expected);
            if rtx && !vk {
                let b = route.configure(b"[Player]\nValue=1\n")?;
                let text = std::str::from_utf8(&b)?;
                assert_eq!(text.contains("NvngxDlssPath="), !model, "mask={mask}");
                assert!(text.contains("[Player]\nValue=1\n"));
            }
        }
        Ok(())
    }

    #[test]
    fn sr_plan_unifies_complementary_targets_in_both_orders() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let entries = [mfg_plugin::ENTRY.to_owned()];
        let mut targets = Vec::new();
        // Exercise the actual installation scanner. Fixed RTX / non-RTX inputs are
        // also covered in the routing matrix, including on hosts without a GPU.
        let rtx = has_rtx();
        let plan = |targets: &[core::DeploymentTarget]| {
            mfg_nightly::HostPlan::for_targets(
                crate::rtxmfg_upgrade::SCHEME,
                "1.8.2",
                &entries,
                targets,
            )
        };
        for (i, (model, plugin)) in [(true, false), (false, true), (true, true), (false, false)]
            .into_iter()
            .enumerate()
        {
            let root = dir.path().join(i.to_string());
            fs::create_dir(&root)?;
            let exe = root.join("Game.exe");
            fs::write(&exe, b"fixture")?;
            if model {
                fs::write(root.join("nvngx_dlss.dll"), b"model")?;
            }
            if plugin {
                fs::write(root.join("sl.dlss.dll"), b"plugin")?;
            }
            let target = core::DeploymentTarget::for_game(&exe);
            let single = plan(std::slice::from_ref(&target))?;
            assert_eq!(
                (single.model, single.plugin),
                (rtx && !model, rtx && !plugin)
            );
            targets.push(target);
        }
        for order in [[0, 1], [1, 0]] {
            let pair = order.map(|i| targets[i].clone());
            let combined = plan(&pair)?;
            assert!(combined.managed);
            assert_eq!((combined.model, combined.plugin), (rtx, rtx));
        }
        Ok(())
    }

    #[test]
    fn sr_path_migration_is_repeatable_and_respects_user_overrides() -> Result<()> {
        for ini in [
            "[Libraries]\nNvngxDlssPath=auto\n",
            "[Unrelated]\nKeep=true\n",
        ] {
            let out = private_sr_path(ini.as_bytes())?.unwrap();
            assert!(std::str::from_utf8(&out)?.contains(SR[0]));
            assert_eq!(private_sr_path(&out)?, None);
        }
        assert_eq!(
            private_sr_path(b"[Libraries]\nNvngxDlssPath=other/nvngx_dlss.dll\n")?,
            None
        );
        Ok(())
    }

    #[test]
    fn mfg_supplement_follows_input_api_and_real_gpu() -> Result<()> {
        use super::super::supplement::{Plan, Status};
        let empty = scanner::Evidence::default();
        let sr = scanner::Evidence {
            super_resolution: true,
            ..Default::default()
        };
        let fsr = scanner::Evidence {
            mfg_other_upscaler: true,
            ..Default::default()
        };
        for (game, host) in [
            (&empty, Plan::WithSuperResolution),
            (&sr, Plan::FrameGeneration),
            (&fsr, Plan::WithSuperResolution),
        ] {
            let dx = Route::choose(game, true, false)?;
            assert_eq!(dx.supplement(false), Status::Unsupported);
            assert_eq!(dx.supplement(true), Status::Offer(host));
            for plugin in [true, false] {
                assert_eq!(
                    Route::choose(game, false, false)?.supplement(plugin),
                    Status::Unsupported
                );
                let vk = Route::choose(game, true, true)?;
                assert_eq!(vk.supplement(plugin), Status::Unsupported);
                assert_eq!(
                    vk.with_vulkan_feed(false).supplement(plugin),
                    dx.supplement(plugin)
                );
            }
        }
        for name in [
            "nvngx_dlssg.dll",
            "sl.dlss_g.dll",
            "libxess_fg.dll",
            "ffx_fsr3_x64.dll",
        ] {
            let evidence = scanner::Evidence {
                frame_integration_paths: vec![name.into()],
                ..Default::default()
            };
            let native = Route::choose(&evidence, true, false)?;
            assert_eq!(native.supplement(true), Status::Native);
            assert_eq!(native.supplement(false), Status::Unsupported);
        }
        Ok(())
    }

    #[test]
    fn native_inputs_win_and_the_interposer_is_rtx_only() -> Result<()> {
        for (name, input) in [
            ("sl.dlss_g.dll", "DLSSG"),
            ("nvngx_dlssg.dll", "NvngxFG"),
            ("libxess_fg.dll", "XeFG"),
            ("ffx_fsr3_x64.dll", "FSRFG"),
            ("sl.dlss.dll", "Upscaler"),
            ("nvngx_dlss.dll", "Upscaler"),
            ("", "Plugin"),
        ] {
            let e = scanner::Evidence {
                super_resolution: name == "nvngx_dlss.dll",
                super_resolution_plugin: name == "sl.dlss.dll",
                frame_integration_paths: vec![name.into()],
                ..Default::default()
            };
            for rtx in [true, false] {
                let r = Route::choose(&e, rtx, false)?;
                assert_eq!(r.edits()[0].1, input);
                assert_eq!(r.companion(true).is_some(), rtx && name.is_empty());
                assert_eq!(r.companion(false).is_some(), rtx && !r.native_dlss);
                assert_eq!(r.uses_feed(), name.is_empty());
                let data = r.configure(b"[FrameGen]\r\nFGInput=auto\r\nFGOutput=auto\r\n")?;
                let text = std::str::from_utf8(&data)?;
                assert_eq!(
                    diagnostics::ini_value(text, "FrameGen", "FGOutput")?.as_deref(),
                    Some(if rtx { "DLSSG" } else { "XeFG" })
                );
                assert_eq!(text.contains("CustomFGInput=MFGUnlocker"), name.is_empty());
            }
        }
        assert!(
            Route::choose(
                &scanner::Evidence {
                    limited: true,
                    ..Default::default()
                },
                true,
                false
            )
            .is_err()
        );
        Ok(())
    }
    #[test]
    fn v180_vulkan_does_not_use_scene_feed_or_the_old_xefg_output() -> Result<()> {
        assert!(
            Route::choose(&Default::default(), true, true)?
                .configure(b"")
                .is_err()
        );
        let e = scanner::Evidence {
            super_resolution: true,
            ..Default::default()
        };
        let route = Route::choose(&e, true, true)?;
        let bytes = route.configure(b"[FrameGen]\nFGOutput=XeFG\n")?;
        let text = std::str::from_utf8(&bytes)?;
        assert_eq!(
            diagnostics::ini_value(text, "FrameGen", "FGOutput")?.as_deref(),
            Some("DLSSG")
        );
        assert_eq!(
            diagnostics::ini_value(text, "FrameGen", "FGNvngxReplacement")?.as_deref(),
            Some("MFGUnlocker")
        );
        Ok(())
    }

    #[test]
    fn v181_vulkan_routes_and_v180_receipt_replay() -> Result<()> {
        let legacy: Route = serde_json::from_str(
            r#"{"input":"Plugin","rtx":true,"vulkan":false,"native_dlss":false}"#,
        )?;
        let ini = b"[FrameGen]\nFGNvngxReplacement=auto\n";
        assert!(std::str::from_utf8(&legacy.configure(ini)?)?.contains("FGNvngxReplacement=auto"));
        for rtx in [true, false] {
            for vulkan in [true, false] {
                let route = Route {
                    rtx,
                    vulkan,
                    vulkan_feed: super::super::vulkan_feed(Some("1.8.1")),
                    ..legacy
                };
                assert!(route.uses_feed());
                assert_eq!(route.companion(false).is_some(), rtx);
                assert_eq!(route.companion(true).is_some(), rtx);
                let data = route.configure(ini)?;
                assert_eq!(route.configure(&data)?, data);
                let text = std::str::from_utf8(&data)?;
                let field = |k| {
                    diagnostics::ini_value(text, "FrameGen", k)
                        .unwrap()
                        .unwrap()
                };
                assert_eq!(field("FGInput"), "Plugin");
                assert_eq!(
                    field("FGOutput"),
                    if rtx || vulkan { "DLSSG" } else { "XeFG" }
                );
                assert_eq!(
                    field("FGNvngxReplacement"),
                    if rtx {
                        "None"
                    } else if vulkan {
                        "MFGUnlocker"
                    } else {
                        "auto"
                    }
                );
                let keep = route.configure(b"[FrameGen]\nFGNvngxReplacement=MFGUnlocker\n")?;
                assert!(std::str::from_utf8(&keep)?.contains("FGNvngxReplacement=MFGUnlocker"));
                if vulkan {
                    let migrated = route.configure(b"[FrameGen]\nFGOutput=XeFG\n")?;
                    assert!(
                        std::str::from_utf8(&migrated)?.contains("FGNvngxReplacement=MFGUnlocker")
                    );
                }
                let native = Route {
                    input: Input::Dlss,
                    native_dlss: true,
                    ..route
                };
                assert!(!native.uses_feed());
                assert_eq!(native.companion(false), None);
                assert_eq!(native.companion(true), None);
            }
        }
        Ok(())
    }
}
