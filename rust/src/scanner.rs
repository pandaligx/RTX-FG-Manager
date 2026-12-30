use crate::core;
use crate::platform::MetadataExt;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};
const SKIP: &[&str] = &[
    "windows",
    "$recycle.bin",
    "system volume information",
    "recovery",
    "perflogs",
    "windowsapps",
    "node_modules",
    "_commonredist",
    "redist",
    "redistributables",
    "prerequisites",
    "thirdparty",
    "tools",
    "tool",
    "support",
    "supportfiles",
    "support_files",
    "__installer",
    "editors",
    "sdk",
    ".git",
    "__pycache__",
    core::OWN,
    "dlssg_sm75_cache",
    "dlssg_sm75_cache_r2",
    "dlssg_sm75_logs",
    "dlssg_sm75_logs_r2",
    "mfgunlock-helper64",
    "mfgunlock-streamline",
];
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Game {
    pub exe: String,
    /// Explicit plugin folder; the real EXE still supplies identity and process guards.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub deployment_dir: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub root: String,
    /// Verified rendering EXEs, one representative per deployment directory.
    #[serde(default)]
    pub targets: Vec<String>,
    /// Old deployments outside the current scan remain removable, never install targets.
    #[serde(default)]
    pub cleanup_only: Vec<String>,
    #[serde(default)]
    pub rank: i32,
    #[serde(default)]
    pub reasons: Vec<String>,
    #[serde(default)]
    pub anti: bool,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}
impl Game {
    fn replace_renderer(&mut self, new: String) {
        for exe in &mut self.targets {
            if exe.eq_ignore_ascii_case(&self.exe) {
                new.clone_into(exe);
            }
        }
        let mut seen = BTreeSet::new();
        self.targets
            .retain(|exe| seen.insert(core::key(Path::new(exe))));
        self.exe = new;
    }

    /// An old runtime journal records the exact EXE used by the old scanner.
    /// Preserve that owner on rescan until its original components are restored.
    pub fn preserve_reporter_owner(&mut self, previous: &Game) {
        let old = Path::new(&previous.exe);
        if is_nixxes_reporter(old)
            && previous.deployment_dir.is_empty()
            && old.parent().is_some_and(has_deployment_files)
            && miles_for_reporter(old)
                .is_some_and(|p| core::key(&p) == core::key(Path::new(&self.exe)))
        {
            self.replace_renderer(previous.exe.clone());
        }
    }

    /// Repair known bootstrap/compiler false positives in saved libraries without a
    /// disk-wide rescan. Old owned paths remain available only for cleanup.
    pub fn repair_renderer(&mut self) {
        if !self.deployment_dir.is_empty() {
            return;
        }
        if is_nixxes_reporter(Path::new(&self.exe)) {
            let old = Path::new(&self.exe);
            if old.parent().is_some_and(|dir| !has_deployment_files(dir))
                && let Some(renderer) = miles_for_reporter(old)
            {
                self.replace_renderer(renderer.to_string_lossy().into_owned());
            }
            return;
        }
        let root = installation_root(Path::new(&self.exe));
        let dx12 = root.join("bin/x64_dx12/witcher3.exe");
        let pbz = root.join("platform/steam/PBZ.exe");
        let preferred = if is_name(&root, &["The Witcher 3"]) {
            Some(dx12)
        } else if is_name(&root, &["PBZ"])
            && is_name(Path::new(&self.exe), &["PBZ.exe"])
            && root.join("Engine").is_dir()
        {
            Some(pbz)
        } else {
            None
        };
        if let Some(preferred) = preferred
            .filter(|p| p.is_file() && core::pe64(p, false).is_ok())
            .and_then(|p| core::no_links(&p).ok())
        {
            let old = std::iter::once(self.exe.clone())
                .chain(self.targets.clone())
                .collect::<Vec<_>>();
            for p in old {
                if let Some(dir) = Path::new(&p).parent()
                    && core::key(dir) != core::key(preferred.parent().unwrap())
                    && (dir.join(core::OWN).is_dir() || dir.join(".rtx-fg-runtimes").is_dir())
                    && !self
                        .cleanup_only
                        .iter()
                        .any(|old| core::key(Path::new(old)) == core::key(Path::new(&p)))
                {
                    self.cleanup_only.push(p);
                }
            }
            self.exe = preferred.to_string_lossy().into();
            self.targets = vec![self.exe.clone()];
            self.root = root.to_string_lossy().into();
        }
    }
    pub fn deployment_target(&self, exe: &Path) -> core::DeploymentTarget {
        let mut target = if self.deployment_dir.is_empty() {
            core::DeploymentTarget::for_game(exe)
        } else {
            core::DeploymentTarget::custom(exe, Path::new(&self.deployment_dir))
        };
        let mut guards = BTreeMap::new();
        for path in std::iter::once(&self.exe)
            .chain(&self.targets)
            .chain(&self.cleanup_only)
        {
            if core::key(Path::new(path)) != core::key(exe) {
                guards.insert(core::key(Path::new(path)), PathBuf::from(path));
            }
        }
        target.guard_exes = guards.into_values().collect();
        target.mfg_host_entry = self.mfg_host_entry();
        target.mfg_menu_language = self.mfg_menu_language();
        target
    }
    pub fn mfg_host_entry(&self) -> &'static str {
        self.extra
            .get("mfg_host_entry")
            .and_then(|value| value.as_str())
            .and_then(|entry| {
                if entry == crate::mfg_nightly::EXISTING_ONLY {
                    Some(crate::mfg_nightly::EXISTING_ONLY)
                } else {
                    crate::mfg_nightly::host_entry(entry)
                }
            })
            .unwrap_or(crate::mfg_nightly::DEFAULT_HOST)
    }
    pub fn mfg_menu_language(&self) -> Option<&'static str> {
        match self.extra.get("mfg_menu_language").and_then(|v| v.as_str()) {
            Some("zh-CN") => Some("zh-CN"),
            Some("en") => Some("en"),
            Some("region") => Some("region"),
            _ => None,
        }
    }
    pub fn deployment_directory(&self) -> PathBuf {
        self.deployment_target(Path::new(&self.exe)).directory
    }
    pub fn deployment_executables(&self) -> Vec<String> {
        if !self.deployment_dir.is_empty() || self.targets.is_empty() {
            vec![self.exe.clone()]
        } else {
            self.targets.clone()
        }
    }
    /// One current target per directory, in library order. Cleanup-only paths
    /// remain process guards, never installation destinations.
    pub fn deployment_targets(&self) -> Vec<core::DeploymentTarget> {
        let mut seen = BTreeSet::new();
        self.deployment_executables()
            .iter()
            .map(|exe| self.deployment_target(Path::new(exe)))
            .filter(|target| seen.insert(core::key(&target.directory)))
            .collect()
    }
}
#[derive(Debug, Serialize, Default)]
pub struct Report {
    pub directories: u64,
    pub skipped: u64,
    pub candidates: usize,
    pub cancelled: bool,
    pub seconds: f64,
    pub rows: Vec<Game>,
    pub skipped_details: Vec<SkipDetail>,
}
#[derive(Clone, Debug, Serialize)]
pub struct SkipDetail {
    pub path: String,
    pub reason: String,
}
pub const MAX_SKIP_DETAILS: usize = 32;
impl Report {
    fn skip(&mut self, path: &Path, reason: &str) {
        self.skipped += 1;
        if self.skipped_details.len() < MAX_SKIP_DETAILS {
            self.skipped_details.push(SkipDetail {
                path: path.to_string_lossy().chars().take(512).collect(),
                reason: reason.into(),
            });
        }
    }
}

/// Strip only conventional terminal build/platform suffixes. Keep original case
/// so role boundaries such as GameServer remain distinct from a title like Observer.
fn executable_role(name: &str) -> &str {
    let mut role = name
        .rsplit_once('.')
        .filter(|(_, extension)| extension.eq_ignore_ascii_case("exe"))
        .map_or(name, |(stem, _)| stem);
    for suffixes in [
        &["-shipping", "-development", "-debuggame", "-debug", "-test"][..],
        &["-win64", "-win32", "-x64", "-x86"][..],
    ] {
        if let Some(prefix) = suffixes.iter().find_map(|suffix| {
            role.len()
                .checked_sub(suffix.len())
                .and_then(|start| role.get(start..).map(|tail| (start, tail)))
                .filter(|(_, tail)| tail.eq_ignore_ascii_case(suffix))
                .and_then(|(start, _)| role.get(..start))
        }) {
            role = prefix;
        }
    }
    role
}
fn role_suffix(name: &str, suffix: &str) -> bool {
    let Some(start) = name.len().checked_sub(suffix.len()) else {
        return false;
    };
    let Some(tail) = name.get(start..) else {
        return false;
    };
    if !tail.eq_ignore_ascii_case(suffix) {
        return false;
    }
    start == 0
        || name[..start]
            .chars()
            .next_back()
            .is_some_and(|c| !c.is_alphanumeric())
        || (tail.starts_with(|c: char| c.is_ascii_uppercase())
            && name[..start]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit()))
}
/// Exact utility basenames only: NVIDIA/Vulkan words in a game's title are not evidence.
pub fn is_gpu_diagnostic_tool(exe: &Path) -> bool {
    exe.file_name().is_some_and(|name| {
        matches!(
            executable_role(&name.to_string_lossy())
                .to_ascii_lowercase()
                .as_str(),
            "vulkaninfo"
                | "vulkaninfo32"
                | "vulkaninfo64"
                | "nvidia-smi"
                | "nvidia-debugdump"
                | "d3d12stateobjectcompiler"
                | "d3d12warpcompiler"
        )
    })
}
fn auxiliary_exe(name: &str) -> bool {
    let path = Path::new(name);
    if name.eq_ignore_ascii_case("MFGUnlockHelper64.exe")
        || is_nixxes_reporter(path)
        || is_gpu_diagnostic_tool(path)
    {
        return true;
    }
    let role = executable_role(name);
    if [
        "launcher",
        "bootstrap",
        "bootstrapper",
        "crashhandler",
        "dedicatedserver",
        "shadercompiler",
        "workshoptool",
        "workshoputility",
        "updater",
        "downloader",
        "webhelper",
        "subprocess",
        "helper",
        "patcher",
        "crashreporter",
        "uninstaller",
        "installer",
    ]
    .iter()
    .any(|suffix| role_suffix(role, suffix))
    {
        return true;
    }
    static TOOL: OnceLock<regex::Regex> = OnceLock::new();
    // Match known tool basenames, not game-name fragments such as "Crash".
    let tool = TOOL.get_or_init(|| {
        regex::Regex::new(concat!(
            "(?i)^(?:crashreportclient(?:editor)?(?:-(?:win64|win32)-(?:shipping|development|debug))?|",
            "crashpad_handler|crashsender[0-9]*|unitycrashhandler(?:32|64)?|",
            "unins[0-9]*|uninstall|uninstaller|",
            "setup(?:32|64)?|install|installer|launcher|launchergame|updater|",
            "benchmarkreport|reporter|helper|cefsubprocess|epicwebhelper|qtwebengineprocess|",
            "steamcmd|hlmv|hammer|vpk|vvis|vrad|vbsp|srcds(?:_win64)?|",
            "sandbox|shadercachegen|rc|crysbsrenderapp|gameserver|",
            "iipshostapp|fixdownload|",
            "easyanticheat(?:_eos)?(?:_setup)?|beservice(?:_x64)?|",
            "start_protected_game|startprotectedgame|eaanticheat(?:_game_service_launcher)?|",
            "steamservice|steamerrorreporter|steamwebhelper|",
            "battleye|ue(?:4)?prereqsetup_x(?:64|86)|",
            "(?:unrealeditor|ue4editor|unrealpak|shadercompileworker|",
            "unrealversionselector|unrealfrontend|unrealinsights|",
            "unrealtraceserver|unreallightmass|swarmagent|",
            "swarmcoordinator|bootstrap)(?:-cmd|-win64-(?:shipping|development))?)\\.exe$"
        ))
        .expect("constant scanner tool pattern")
    });
    // Protected launchers also appear with Unreal's Shipping suffix. Match
    // both their original filename and the normalized role above.
    tool.is_match(name) || tool.is_match(&format!("{role}.exe"))
}

#[cfg(test)]
mod engine_scan_tests {
    use super::*;
    use crate::game_installations::{self as installs, Install};
    use serde_json::json;
    fn exe(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut bytes = vec![0u8; 512];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[60..64].copy_from_slice(&128u32.to_le_bytes());
        bytes[128..132].copy_from_slice(b"PE\0\0");
        bytes[132..134].copy_from_slice(&0x8664u16.to_le_bytes());
        fs::write(path, bytes).unwrap();
    }
    #[test]
    fn mixed_renderers_keep_old_dxvk_install_for_cleanup_only() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let apps = temp.path().join("steamapps");
        let game = apps.join("common").join("Orchid");
        let legacy = game.join("win32").join("Orchid.exe");
        let modern = game.join("win64").join("Orchid.exe");
        exe(&legacy);
        let mut pe = fs::read(&legacy)?;
        pe[132..134].copy_from_slice(&0x14cu16.to_le_bytes());
        fs::write(&legacy, pe)?;
        let win32 = legacy.parent().unwrap();
        fs::create_dir(win32.join(core::OWN))?;
        let helper = win32.join(crate::mfg_unlock::x86::HELPER);
        exe(&helper.join("MFGUnlockHelper64.exe"));
        fs::write(helper.join("libxess_fg.dll"), b"x64 helper")?;
        fs::write(helper.join("sl.dlss_g.dll"), b"private runtime")?;
        fs::write(
            apps.join("appmanifest_123.acf"),
            "\"appid\" \"123\"\n\"name\" \"Orchid\"\n\"installdir\" \"Orchid\"",
        )?;
        let rescan = || {
            scan_with_records(
                std::slice::from_ref(&game),
                &AtomicBool::new(false),
                |_, _, _| {},
                vec![Install::new(game.clone(), "Steam", "Orchid")],
            )
        };
        let first = rescan()?;
        assert_eq!(first.rows.len(), 1);
        assert_eq!(first.rows[0].targets, [legacy.to_string_lossy()]);
        assert!(!inspect(&legacy).frame_generation);
        exe(&modern);
        let after = rescan()?;
        assert_eq!(after.rows.len(), 1);
        assert_eq!(after.rows[0].targets, [modern.to_string_lossy()]);
        assert_eq!(after.rows[0].cleanup_only, [legacy.to_string_lossy()]);
        assert_eq!(after.rows[0].deployment_targets().len(), 1);
        Ok(())
    }

    #[test]
    fn scan_keeps_mixed_case_markers_among_unrelated_assets() -> Result<()> {
        let t = tempfile::tempdir()?;
        for (title, marker) in [("Orchid", "BattlEye"), ("Willow", "ACE-BASE.SYS")] {
            let dir = t.path().join(title);
            let game = dir.join(format!("{title}.ExE"));
            exe(&game);
            for i in 0..128 {
                fs::write(dir.join(format!("texture_{i}.bin")), [])?;
            }
            fs::create_dir(dir.join(format!("{title}_DaTa")))?;
            fs::write(dir.join("UnityPlayer.DLL"), [])?;
            fs::write(dir.join("SL.DLSS_G.Dll"), [])?;
            if marker == "BattlEye" {
                fs::create_dir(dir.join(marker))?;
            } else {
                fs::write(dir.join(marker), [])?;
            }
        }
        let report = scan_with_records(
            &[t.path().into()],
            &AtomicBool::new(false),
            |_, _, _| {},
            vec![],
        )?;
        assert_eq!(report.rows.len(), 2);
        for game in report.rows {
            assert!(game.anti);
            assert!(game.exe.ends_with(".ExE"));
            assert!(game.reasons.iter().any(|r| r.contains("Unity 游戏本体")));
            assert!(game.reasons.iter().any(|r| r == "同目录有 DLSS 帧生成组件"));
        }
        Ok(())
    }

    #[test]
    fn embedded_unity_is_discovered_on_rescan_without_launcher_registration() -> Result<()> {
        let t = tempfile::tempdir()?;
        let launcher = t.path().join("miHoYo Launcher");
        let root = launcher.join("games").join("Genshin Impact Game");
        let game = root.join("YuanShen.exe");
        let data = root.join("YuanShen_Data");
        exe(&launcher.join("launcher.exe"));
        exe(&game);
        exe(&data.join("upload_crash.exe"));
        fs::write(
            root.join("config.ini"),
            "[General]\ngame_version=7.3.0\nchannel=1\n",
        )?;
        fs::write(root.join("HoYoKProtect.sys"), b"marker")?;
        fs::write(data.join("app.info"), "miHoYo\r\n原神\r\n")?;
        let scan = || {
            scan_with_records(
                std::slice::from_ref(&launcher),
                &AtomicBool::new(false),
                |_, _, _| {},
                vec![],
            )
        };
        assert!(scan()?.rows.is_empty());
        for name in [
            "globalgamemanagers",
            "globalgamemanagers.assets",
            "boot.config",
        ] {
            fs::write(data.join(name), b"asset")?;
        }
        let report = scan()?;
        assert_eq!(report.rows.len(), 1);
        let row = &report.rows[0];
        assert_eq!(row.exe, game.display().to_string());
        assert_eq!(row.targets.as_slice(), std::slice::from_ref(&row.exe));
        assert_eq!(row.root, root.display().to_string());
        assert_eq!(row.title, "原神");
        assert!(row.anti);
        let evidence = inspect_for_installation(&game);
        assert!(evidence.anti_cheat);
        assert_eq!(
            evidence.anti_cheat_vendors.iter().next().unwrap().name(),
            "HoYoProtect"
        );
        assert!(!evidence.frame_generation && !evidence.super_resolution);
        Ok(())
    }

    #[test]
    fn embedded_unity_requires_a_matching_complete_data_directory_and_real_entry() -> Result<()> {
        let t = tempfile::tempdir()?;
        for (folder, file, title) in [
            ("International", "GenshinImpact", "Genshin Impact"),
            ("AnotherGame", "Orchid", "兰花"),
            ("WrongStem", "Other", "误匹配"),
            ("Tool", "OrchidLauncher", "启动器"),
            ("BadTitle", "Broken", "bad\u{202e}title"),
            ("MissingInfo", "Blank", ""),
            ("Incomplete", "Unfinished", "安装中"),
        ] {
            let dir = t.path().join(folder);
            exe(&dir.join(format!("{file}.exe")));
            let stem = if folder == "WrongStem" {
                "Another"
            } else {
                file
            };
            let data = dir.join(format!("{stem}_DaTa"));
            fs::create_dir(&data)?;
            if !title.is_empty() {
                fs::write(data.join("app.info"), format!("Studio\n{title}"))?;
            }
            fs::write(data.join("globalgamemanagers"), b"asset")?;
            fs::write(data.join("boot.config"), b"config")?;
            if folder != "Incomplete" {
                fs::write(data.join("globalgamemanagers.assets"), b"asset")?;
            }
        }
        let report = scan_with_records(
            &[t.path().into()],
            &AtomicBool::new(false),
            |_, _, _| {},
            vec![],
        )?;
        let titles = report
            .rows
            .iter()
            .map(|g| g.title.as_str())
            .collect::<BTreeSet<_>>();
        assert_eq!(titles, BTreeSet::from(["Genshin Impact", "兰花"]));
        assert_eq!(report.rows.len(), 2);
        assert!(report.rows.iter().all(|g| !g.anti && g.targets.len() == 1));
        Ok(())
    }

    #[test]
    fn epic_declared_entry_does_not_require_engine_or_dlss_and_rejects_helper() {
        let t = tempfile::tempdir().unwrap();
        let game = t.path().join("Unusual client/bin/Render.exe");
        exe(&game);
        let manifest = t
            .path()
            .join("ProgramData/Epic/EpicGamesLauncher/Data/Manifests/game.item");
        let root = game.parent().unwrap().parent().unwrap();
        let mut value = json!({"InstallLocation":root,"DisplayName":"Epic Test",
            "AppName":"title","MainGameAppName":"title","CatalogNamespace":"test","CatalogItemId":"42",
            "LaunchExecutable":"bin/Render.exe"});
        core::atomic_json(&manifest, &value).unwrap();
        let cancel = AtomicBool::new(false);
        let records = installs::epic(&t.path().join("ProgramData"), &cancel);
        let report = scan_with_records(&[root.into()], &cancel, |_, _, _| {}, records).unwrap();
        assert_eq!(report.rows.len(), 1);
        assert_eq!(core::key(Path::new(&report.rows[0].exe)), core::key(&game));
        assert_eq!(report.rows[0].title, "Epic Test");
        let helper = root.join("RenderHelper.exe");
        exe(&helper);
        value["LaunchExecutable"] = json!("RenderHelper.exe");
        core::atomic_json(&manifest, &value).unwrap();
        let records = installs::epic(&t.path().join("ProgramData"), &cancel);
        assert!(
            scan_with_records(&[root.into()], &cancel, |_, _, _| {}, records)
                .unwrap()
                .rows
                .is_empty()
        );
    }
    #[test]
    fn netease_registered_game_does_not_select_the_distribution_launcher() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Naraka");
        let renderer = root.join("program/NarakaBladepoint.exe");
        exe(&renderer);
        exe(&root.join("LauncherGame.exe"));
        fs::create_dir_all(renderer.parent().unwrap().join("NarakaBladepoint_Data")).unwrap();
        fs::write(renderer.parent().unwrap().join("UnityPlayer.dll"), []).unwrap();
        let registration = Install::new(root.clone(), "NetEase", "永劫无间");
        let report = scan_with_records(
            &[root],
            &AtomicBool::new(false),
            |_, _, _| {},
            vec![registration],
        )
        .unwrap();
        assert_eq!(report.rows.len(), 1);
        assert_eq!(
            core::key(Path::new(&report.rows[0].exe)),
            core::key(&renderer)
        );
    }
    #[test]
    fn declared_root_bootstrap_does_not_replace_nested_unreal_renderer() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Epic Game");
        let launcher = root.join("Start.exe");
        let game = root.join("Project/Binaries/Win64/Real-Win64-Shipping.exe");
        exe(&launcher);
        exe(&game);
        fs::create_dir(root.join("Engine")).unwrap();
        let mut record = Install::new(root.clone(), "Epic", "Epic Game");
        record.executable = Some(launcher);
        let report =
            scan_with_records(&[root], &AtomicBool::new(false), |_, _, _| {}, vec![record])
                .unwrap();
        assert_eq!(report.rows.len(), 1);
        assert_eq!(report.rows[0].targets.len(), 1);
        assert_eq!(core::key(Path::new(&report.rows[0].exe)), core::key(&game));
    }
    #[test]
    fn pbz_prefers_platform_renderer_and_keeps_old_runtime_cleanup() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("steamapps/common/PBZ");
        let renderer = root.join("platform/steam/PBZ.exe");
        let bootstrap = root.join("steam/PBZ.exe");
        exe(&renderer);
        exe(&bootstrap);
        fs::create_dir_all(root.join("Engine")).unwrap();
        fs::write(root.join("nvngx_dlssg.dll"), b"FG evidence").unwrap();
        fs::create_dir_all(bootstrap.parent().unwrap().join(".rtx-fg-runtimes")).unwrap();
        let report = scan_with_records(
            std::slice::from_ref(&root),
            &AtomicBool::new(false),
            |_, _, _| {},
            vec![],
        )
        .unwrap();
        assert_eq!(report.rows.len(), 1);
        let mut game = report.rows[0].clone();
        assert_eq!(game.targets.len(), 1);
        assert_eq!(core::key(Path::new(&game.targets[0])), core::key(&renderer));
        assert_eq!(game.cleanup_only.len(), 1);
        assert_eq!(
            core::key(Path::new(&game.cleanup_only[0])),
            core::key(&bootstrap)
        );
        // Repair libraries saved by older managers on startup, without a rescan.
        game.exe = bootstrap.display().to_string();
        game.targets = vec![game.exe.clone(), renderer.display().to_string()];
        game.repair_renderer();
        assert_eq!(core::key(Path::new(&game.exe)), core::key(&renderer));
        assert_eq!(game.targets.len(), 1);
        assert_eq!(game.cleanup_only.len(), 1);
    }
    #[test]
    fn miles_crash_reporter_migrates_only_after_legacy_restoration() {
        let temp = tempfile::tempdir().unwrap();
        let apps = temp.path().join("steamapps");
        let game = apps.join("common/Miles");
        let renderer = game.join("MilesMorales.exe");
        exe(&renderer);
        let reporters = [game.join("CRS-handler.exe"), game.join("crs-video.exe")];
        for reporter in &reporters {
            exe(reporter);
            assert!(
                auxiliary_exe(reporter.file_name().unwrap().to_str().unwrap()),
                "{}",
                reporter.display()
            );
            assert!(miles_for_reporter(reporter).is_none());
        }
        fs::write(
            apps.join("appmanifest_1817190.acf"),
            "\"appid\" \"1817190\"\n\"installdir\" \"Miles\"",
        )
        .unwrap();
        fs::write(game.join("nvngx_dlssg.dll"), b"FG").unwrap();
        let report = scan_with_records(
            std::slice::from_ref(&game),
            &AtomicBool::new(false),
            |_, _, _| {},
            vec![Install::new(game.clone(), "Steam", "Miles Morales")],
        )
        .unwrap();
        assert_eq!(report.rows.len(), 1);
        assert_eq!(Path::new(&report.rows[0].exe), renderer);
        let journal = game.join(".rtx-fg-runtimes");
        for reporter in &reporters {
            assert_eq!(miles_for_reporter(reporter).unwrap(), renderer);
            let mut saved: Game = serde_json::from_value(
                json!({"exe": reporter, "targets": [reporter, renderer], "nickname":"保存的游戏名"}),
            )
            .unwrap();
            fs::create_dir(&journal).unwrap();
            saved.repair_renderer();
            assert_eq!(Path::new(&saved.exe), reporter);
            let mut rescan: Game =
                serde_json::from_value(json!({"exe": renderer, "targets":[renderer]})).unwrap();
            rescan.preserve_reporter_owner(&saved);
            assert_eq!(Path::new(&rescan.targets[0]), reporter);
            fs::remove_dir(&journal).unwrap();
            saved.repair_renderer();
            assert_eq!(Path::new(&saved.exe), renderer);
            assert_eq!(saved.targets, [saved.exe.clone()]);
            assert_eq!(saved.extra["nickname"], "保存的游戏名");
        }
    }
    #[test]
    fn pbz_repair_requires_valid_renderer_and_preserves_custom_targets() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("steamapps/common/PBZ");
        let bootstrap = root.join("steam/PBZ.exe");
        let renderer = root.join("platform/steam/PBZ.exe");
        exe(&bootstrap);
        fs::create_dir_all(root.join("Engine")).unwrap();
        let mut game: Game =
            serde_json::from_value(json!({"exe":bootstrap,"title":"PBZ"})).unwrap();
        game.repair_renderer();
        assert_eq!(core::key(Path::new(&game.exe)), core::key(&bootstrap));
        fs::create_dir_all(renderer.parent().unwrap()).unwrap();
        fs::write(&renderer, b"not an executable").unwrap();
        game.repair_renderer();
        assert_eq!(core::key(Path::new(&game.exe)), core::key(&bootstrap));
        exe(&renderer);
        game.deployment_dir = root.join("plugins").display().to_string();
        game.repair_renderer();
        assert_eq!(core::key(Path::new(&game.exe)), core::key(&bootstrap));
    }
    #[test]
    fn platform_directory_only_admits_matching_game_not_unrelated_programs() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("EA Title");
        let game = root.join("EATitle.exe");
        exe(&game);
        exe(&root.join("Other.exe"));
        exe(&root.join("EATitleUpdater.exe"));
        let records = vec![Install::new(root.clone(), "EA", "EA Title")];
        let report =
            scan_with_records(&[root], &AtomicBool::new(false), |_, _, _| {}, records).unwrap();
        assert_eq!(report.rows.len(), 1);
        assert_eq!(report.rows[0].targets.len(), 1);
        assert_eq!(core::key(Path::new(&report.rows[0].exe)), core::key(&game));
    }
}

fn non_rendering_role(exe: &Path) -> bool {
    let name = exe.file_name().unwrap_or_default().to_string_lossy();
    let role = executable_role(&name);
    if ["server", "editor", "diagnostics", "benchmark", "config"]
        .iter()
        .any(|suffix| role_suffix(role, suffix))
    {
        return true;
    }
    // Lowercase/all-caps concatenated server names have no word boundary. Only
    // exclude them with explicit nearby server-directory evidence.
    role.to_ascii_lowercase().ends_with("server")
        && exe.parent().is_some_and(|dir| {
            dir.ancestors().take(4).any(|p| {
                is_name(
                    p,
                    &["server", "servers", "dedicatedserver", "dedicated_server"],
                )
            })
        })
}

fn steam_root(path: &Path) -> Option<PathBuf> {
    for ancestor in path.ancestors() {
        let parent = ancestor.parent()?;
        if is_name(parent, &["common"])
            && parent.parent().is_some_and(|p| is_name(p, &["steamapps"]))
        {
            return Some(ancestor.to_path_buf());
        }
    }
    None
}

fn steam_apps(path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .find(|p| is_name(p, &["steamapps"]))
        .map(Path::to_path_buf)
}

/// Steam itself and its helpers are never game deployment targets.
pub fn is_steam_client_binary(path: &Path) -> bool {
    if steam_root(path).is_some() {
        return false;
    }
    path.ancestors()
        .any(|p| is_name(p, &["steam"]) && p.join("steamapps").is_dir())
}

fn steam_manifests(dirs: &HashSet<PathBuf>) -> HashMap<String, String> {
    static FIELD: OnceLock<regex::Regex> = OnceLock::new();
    let field = FIELD
        .get_or_init(|| regex::Regex::new(r#"(?m)^\s*"([A-Za-z]+)"\s*"([^"\r\n]*)""#).unwrap());
    let mut installs = HashMap::new();
    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.take(4096).flatten() {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if !name.starts_with("appmanifest_") || !name.ends_with(".acf") {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            if !meta.is_file() || core::is_link(&meta) || meta.len() > 1024 * 1024 {
                continue;
            }
            let Ok(file) = fs::File::open(entry.path()) else {
                continue;
            };
            let mut bytes = Vec::new();
            if file.take(1024 * 1024 + 1).read_to_end(&mut bytes).is_err()
                || bytes.len() > 1024 * 1024
            {
                continue;
            }
            let text = String::from_utf8_lossy(&bytes);
            let mut title = None;
            let mut folder = None;
            for captures in field.captures_iter(&text) {
                if captures[1].eq_ignore_ascii_case("name") {
                    title = Some(captures[2].to_string());
                }
                if captures[1].eq_ignore_ascii_case("installdir") {
                    folder = Some(captures[2].to_string());
                }
            }
            let (Some(title), Some(folder)) = (title, folder) else {
                continue;
            };
            if title.is_empty()
                || title.chars().count() > 160
                || title.chars().any(char::is_control)
                || folder.is_empty()
                || folder.chars().count() > 255
                || folder == "."
                || folder == ".."
                || folder.contains(['/', '\\', ':'])
                || folder.chars().any(char::is_control)
            {
                continue;
            }
            let root = dir.join("common").join(folder);
            if root.is_dir() && core::no_links(&root).is_ok() {
                installs.insert(core::key(&root), title);
            }
        }
    }
    installs
}

fn renderer_name(path: &Path, root: &Path) -> bool {
    let stem = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    let folder = root
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    let compact = |s: &str| {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
    };
    let stem = compact(&stem);
    let folder = compact(&folder);
    stem == folder
        || (stem == "witcher3" && folder == "thewitcher3")
        || (!folder.is_empty() && stem.starts_with(&folder))
        || (stem.len() >= 4 && folder.starts_with(&stem))
        || stem.contains("dx12")
        || stem.contains("d3d12")
        || stem.contains("vulkan")
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum AntiCheat {
    EasyAntiCheat,
    BattlEye,
    Ace,
    HoYoProtect,
}
impl AntiCheat {
    pub fn name(self) -> &'static str {
        match self {
            Self::EasyAntiCheat => "Easy Anti-Cheat",
            Self::BattlEye => "BattlEye",
            Self::Ace => "ACE (Anti-Cheat Expert)",
            Self::HoYoProtect => "HoYoProtect",
        }
    }

    /// Local installation markers only; not a query of running security software.
    fn from_lowercase_filename(name: &str) -> Option<Self> {
        if name.starts_with("easyanticheat") {
            Some(Self::EasyAntiCheat)
        } else if name == "battleye"
            || name.starts_with("battleye.")
            || matches!(
                name,
                "beservice.exe" | "beservice_x64.exe" | "beclient.dll" | "beclient_x64.dll"
            )
        {
            Some(Self::BattlEye)
        } else if matches!(name, "ace-base.sys" | "acesafe.sys" | "anticheatexpert") {
            Some(Self::Ace)
        } else if name == "hoyokprotect.sys" {
            Some(Self::HoYoProtect)
        } else {
            None
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Evidence {
    pub frame_generation: bool,
    pub super_resolution: bool,
    /// Streamline SR wrapper alone is a clue, not a complete SR runtime.
    pub super_resolution_plugin: bool,
    /// Alternative frame/upscaling inputs for MFG. Not evidence of NVIDIA FG.
    pub mfg_fsr_frame_input: bool,
    pub mfg_other_upscaler: bool,
    /// A versioned game-side XeSS SR runtime. DX12 and actual Tensor
    /// compatibility still need to be checked by Encore in the running game.
    pub native_xess: bool,
    pub component_paths: Vec<PathBuf>,
    /// Display-only: a game folder contains both the Streamline NR plugin and its runtime.
    pub native_neural_runtimes: Vec<PathBuf>,
    /// Native FG/Streamline evidence, also used to keep added FG separate from
    /// a game's existing integration. Patch-private folders remain excluded.
    pub frame_integration_paths: Vec<PathBuf>,
    pub anti_cheat: bool,
    pub anti_cheat_vendors: std::collections::BTreeSet<AntiCheat>,
    pub limited: bool,
}
impl Evidence {
    /// SR wrappers and shared Streamline helpers alone do not prove native FG.
    /// Ambiguous FidelityFX integrations remain protected conservatively.
    pub fn native_frame_generation(&self) -> bool {
        self.frame_generation
            || self.frame_integration_paths.iter().any(|p| {
                p.file_name().is_some_and(|n| {
                    [
                        "nvngx_dlssg.dll",
                        "sl.dlss_g.dll",
                        "libxess_fg.dll",
                        "amd_fidelityfx_dx12.dll",
                        "amd_fidelityfx_vk.dll",
                        "ffx_fsr3_x64.dll",
                        "ffx_fsr3frameinterpolation_x64.dll",
                    ]
                    .iter()
                    .any(|expected| n.eq_ignore_ascii_case(expected))
                })
            })
    }
    /// MFG's optional RTX scene-feed loader is only for games without DLSS.
    /// An interposer by itself can belong to e.g. Reflex and is insufficient.
    pub fn has_dlss_input(&self) -> bool {
        self.neural_input()
            || self.super_resolution_plugin
            || self.frame_generation
            || self.frame_integration_paths.iter().any(|p| {
                p.file_name().is_some_and(|n| {
                    n.eq_ignore_ascii_case("sl.dlss_g.dll")
                        || n.eq_ignore_ascii_case("nvngx_dlssg.dll")
                })
            })
    }
    pub fn neural_input(&self) -> bool {
        self.super_resolution
            || self.component_paths.iter().any(|p| {
                p.file_name()
                    .is_some_and(|n| n.eq_ignore_ascii_case("nvngx_dlssd.dll"))
            })
    }
}
/// Bounded, read-only component discovery, called only in a background worker.
pub(crate) fn patch_runtime_directory(name: &str) -> bool {
    [
        "dlssg_sm86",
        "rtx-encore-runtimes",
        "rtxmfg-xess",
        "rtxmfg-streamline",
        "mfgunlock-streamline",
        "mfgunlock-helper64",
        "mfg-unlocker",
        "optiscaler",
        ".rtx-fg-nr",
        ".rtx-fg-runtimes",
        ".rtx-fg-v3",
        "backup",
        "backups",
    ]
    .contains(&name.to_ascii_lowercase().as_str())
}
pub fn inspect(exe: &Path) -> Evidence {
    inspect_with_limits(exe, 1024, 50_000, 1000)
}

/// Installation runs in a worker and needs a complete inventory, including
/// large asset trees that exceed the lightweight UI scan. Limits still fail
/// closed; reaching one must never be interpreted as a missing integration.
pub fn inspect_for_installation(exe: &Path) -> Evidence {
    inspect_with_limits(exe, 32_768, 500_000, 15_000)
}

fn inspect_with_limits(
    exe: &Path,
    max_directories: usize,
    max_entries: usize,
    max_millis: u128,
) -> Evidence {
    use std::{
        cmp::Reverse,
        collections::{BinaryHeap, HashSet},
    };
    let mut result = Evidence::default();
    let Ok(root) = core::no_links(&installation_root(exe)) else {
        result.limited = true;
        return result;
    };
    // Component discovery differs from EXE discovery: ThirdParty contains the
    // actual Unreal DLSS DLLs and must never inherit the launcher's exclusion.
    // Prioritize executable/plugin paths, then search other folders within this
    // installation. No title-specific paths and no traversal into other games.
    let mut pending = BinaryHeap::from([Reverse((0u32, 0u32, root.clone()))]);
    if let Some(dir) = exe.parent()
        && let Ok(dir) = core::no_links(dir)
        && dir.starts_with(&root)
    {
        pending.push(Reverse((0, 0, dir)));
    }
    let started = Instant::now();
    let mut visited = HashSet::new();
    let mut entries = 0;
    while let Some(Reverse((cost, depth, dir))) = pending.pop() {
        if !visited.insert(core::key(&dir)) {
            continue;
        }
        if visited.len() > max_directories || started.elapsed().as_millis() > max_millis {
            result.limited = true;
            break;
        }
        let Ok(rows) = fs::read_dir(dir) else {
            result.limited = true;
            continue;
        };
        let mut has_nr_plugin = false;
        let mut nr_runtime = None;
        for row in rows {
            entries += 1;
            if entries > max_entries || started.elapsed().as_millis() > max_millis {
                result.limited = true;
                return result;
            }
            let Ok(row) = row else {
                result.limited = true;
                continue;
            };
            let name = row.file_name().to_string_lossy().to_lowercase();
            let Ok(meta) = row.metadata() else {
                result.limited = true;
                continue;
            };
            if meta.file_attributes() & 0x400 != 0 {
                continue;
            }
            if let Some(vendor) = AntiCheat::from_lowercase_filename(&name) {
                result.anti_cheat = true;
                result.anti_cheat_vendors.insert(vendor);
            }
            if meta.is_file() {
                match name.as_str() {
                    "sl.dlss_nr.dll" => has_nr_plugin = true,
                    "nvngx_dlssnr.dll" => nr_runtime = Some(row.path()),
                    "amd_fidelityfx_framegeneration_dx12.dll"
                    | "amd_fidelityfx_framegeneration_vk.dll"
                    | "ffx_fsr3frameinterpolation_x64.dll" => result.mfg_fsr_frame_input = true,
                    "libxess.dll" => {
                        result.mfg_other_upscaler = true;
                        result.native_xess |= (1024..=256 * 1024 * 1024).contains(&meta.len())
                            && crate::win::file_version(&row.path()).is_ok_and(|(v, n)| {
                                n.eq_ignore_ascii_case("libxess.dll")
                                    && v.split('.')
                                        .next()
                                        .and_then(|s| s.parse::<u32>().ok())
                                        .is_some_and(|major| major > 0)
                            });
                    }
                    "libxess_dx11.dll"
                    | "ffx_fsr3upscaler_x64.dll"
                    | "amd_fidelityfx_upscaler_dx12.dll"
                    | "amd_fidelityfx_upscaler_vk.dll" => result.mfg_other_upscaler = true,
                    _ => {}
                }
                if [
                    "nvngx_dlssg.dll",
                    "sl.interposer.dll",
                    "sl.common.dll",
                    "sl.dlss_g.dll",
                    "sl.reflex.dll",
                    "sl.pcl.dll",
                    "libxess_fg.dll",
                    "amd_fidelityfx_dx12.dll",
                    "amd_fidelityfx_vk.dll",
                    "ffx_fsr3_x64.dll",
                    "ffx_fsr3upscaler_x64.dll",
                    "ffx_fsr3frameinterpolation_x64.dll",
                    "sl.dlss.dll",
                ]
                .contains(&name.as_str())
                {
                    if result.frame_integration_paths.len() < 128 {
                        result.frame_integration_paths.push(row.path());
                    } else {
                        result.limited = true;
                    }
                }
                let fg = ["nvngx_dlssg.dll", "sl.dlss_g.dll"].contains(&name.as_str());
                let sr = name == "nvngx_dlss.dll";
                let plugin = name == "sl.dlss.dll";
                result.frame_generation |= fg;
                result.super_resolution |= sr;
                result.super_resolution_plugin |= plugin;
                if fg || sr || plugin || name == "nvngx_dlssd.dll" {
                    if result.component_paths.len() < 32 {
                        result.component_paths.push(row.path());
                    } else {
                        result.limited = true;
                    }
                }
            } else if meta.is_dir()
                && (name == "thirdparty" || !SKIP.contains(&name.as_str()))
                && !patch_runtime_directory(&name)
            {
                if depth < 16 {
                    let priority = if [
                        "engine",
                        "plugins",
                        "plugin",
                        "binaries",
                        "bin",
                        "bin64",
                        "x64",
                        "x86_64",
                        "win64",
                        "x64_dx12",
                        "thirdparty",
                        "nvidia",
                        "dlss",
                        "streamline",
                        "streamlinecore",
                        "marketplace",
                        "runtime",
                    ]
                    .contains(&name.as_str())
                        || name.ends_with("_data")
                    {
                        0
                    } else if ["content", "paks", "movies", "videos", "audio", "textures"]
                        .contains(&name.as_str())
                    {
                        32
                    } else {
                        1
                    };
                    pending.push(Reverse((cost + priority, depth + 1, row.path())));
                } else {
                    result.limited = true;
                }
            }
        }
        if has_nr_plugin && let Some(path) = nr_runtime {
            result.native_neural_runtimes.push(path);
        }
    }
    result
}

#[cfg(test)]
mod component_inventory_tests {
    use super::*;

    #[test]
    fn native_neural_inventory_requires_a_pair_outside_patch_and_backup_folders() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let exe = tmp.path().join("Game.exe");
        fs::write(&exe, b"test")?;
        for dir in [
            "Streamline",
            "plugin_only",
            "runtime_only",
            "backup",
            "dlssg_sm86",
        ] {
            let path = tmp.path().join(dir);
            fs::create_dir(&path)?;
            if dir != "runtime_only" {
                fs::write(path.join("sl.dlss_nr.dll"), b"plugin")?;
            }
            if dir != "plugin_only" {
                fs::write(path.join("nvngx_dlssnr.dll"), b"runtime")?;
            }
        }
        let evidence = inspect(&exe);
        assert_eq!(
            evidence.native_neural_runtimes,
            [tmp.path().join("Streamline/nvngx_dlssnr.dll")]
        );
        assert!(!evidence.neural_input() && !evidence.native_frame_generation());
        Ok(())
    }

    #[test]
    fn installation_inventory_completes_a_truncated_preview_without_crossing_games() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("Game");
        let exe = root.join("Game.exe");
        let runtime = root.join("render/provider/nvngx_dlssg.dll");
        fs::create_dir_all(runtime.parent().unwrap())?;
        fs::write(&exe, b"fixture")?;
        fs::write(&runtime, b"native runtime")?;
        let backup = root.join(".rtx-fg-runtimes/fg");
        fs::create_dir_all(&backup)?;
        fs::write(backup.join("nvngx_dlss.dll"), b"backup")?;
        let neighbor = tmp.path().join("OtherGame");
        fs::create_dir(&neighbor)?;
        fs::write(neighbor.join("nvngx_dlss.dll"), b"other game")?;
        let preview = inspect_with_limits(&exe, 1, 50_000, 15_000);
        assert!(preview.limited);
        assert!(!preview.frame_generation);
        let installed = inspect_for_installation(&exe);
        assert!(!installed.limited);
        assert_eq!(installed.component_paths, vec![runtime]);
        assert!(!installed.super_resolution);
        Ok(())
    }

    #[test]
    fn component_capacity_is_reported_as_incomplete_not_a_complete_subset() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let exe = tmp.path().join("Game.exe");
        fs::write(&exe, b"fixture")?;
        for i in 0..33 {
            let dir = tmp.path().join(format!("provider{i}"));
            fs::create_dir(&dir)?;
            fs::write(dir.join("nvngx_dlss.dll"), b"native runtime")?;
        }
        let evidence = inspect_for_installation(&exe);
        assert_eq!(evidence.component_paths.len(), 32);
        assert!(evidence.limited);
        Ok(())
    }
}

fn is_name(p: &Path, names: &[&str]) -> bool {
    p.file_name()
        .is_some_and(|n| names.iter().any(|s| n.eq_ignore_ascii_case(s)))
}
fn has_deployment_files(dir: &Path) -> bool {
    [
        core::OWN,
        ".rtx-fg-runtimes",
        ".rtx-fg-nr",
        ".rtx-fg-v3-legacy.json",
    ]
    .iter()
    .any(|name| dir.join(name).try_exists().unwrap_or(true))
}

pub(crate) fn is_nixxes_reporter(exe: &Path) -> bool {
    is_name(exe, &["crs-handler.exe", "crs-video.exe"])
}

pub fn is_steam_miles(exe: &Path) -> bool {
    (is_name(exe, &["MilesMorales.exe"])
        && crate::game_identity::SteamArtworkIndex::default()
            .lookup(exe)
            .is_some_and(|(_, id)| id == "1817190"))
        || miles_for_reporter(exe).is_some()
}

/// Resolve a crash reporter only inside the verified Steam title, beside its renderer.
pub(crate) fn miles_for_reporter(exe: &Path) -> Option<PathBuf> {
    if !is_nixxes_reporter(exe) {
        return None;
    }
    let renderer = core::no_links(&exe.with_file_name("MilesMorales.exe")).ok()?;
    if !renderer.is_file() || core::pe64(&renderer, false).is_err() {
        return None;
    }
    let mut steam = crate::game_identity::SteamArtworkIndex::default();
    (steam.lookup(&renderer)?.1 == "1817190").then_some(renderer)
}
fn unreal_binary_dir(dir: &Path) -> bool {
    is_name(
        dir,
        &[
            "win64",
            "win64r",
            "win64h",
            "win64rh",
            "win64hr",
            "wingdk",
            "win64_shipping",
        ],
    ) && dir.parent().is_some_and(|p| is_name(p, &["binaries"]))
}
pub fn game_root(exe: &Path) -> PathBuf {
    let Some(d) = exe.parent() else {
        return exe.to_path_buf();
    };
    if let Some(install) = crate::game_installations::wegame_renderer(exe) {
        return install.root;
    }
    if unreal_binary_dir(d) {
        let project = d.parent().unwrap().parent().unwrap();
        return if project.parent().is_some_and(|p| p.join("Engine").is_dir()) {
            project.parent().unwrap().into()
        } else {
            project.into()
        };
    }
    if is_name(
        d,
        &["x64", "x64_dx12", "win64", "win_x64", "win_x64_release"],
    ) && d.parent().is_some_and(|p| is_name(p, &["bin"]))
    {
        let root = d.parent().unwrap().parent().unwrap();
        return if is_name(root, &["game"])
            && d.join("engine2.dll").is_file()
            && d.join("tier0.dll").is_file()
        {
            root.parent().unwrap_or(root).into()
        } else {
            root.into()
        };
    }
    if is_name(d, &["bin", "bin64", "x64", "win64"]) {
        return d.parent().unwrap_or(d).into();
    }
    d.into()
}
/// One Steam manifest or a shared Engine folder can contain separate Unreal
/// projects. Only collapse their binaries when there is a single project.
fn shared_unreal_projects(project: &Path) -> bool {
    let Some(parent) = project.parent() else {
        return false;
    };
    let Ok(entries) = fs::read_dir(parent) else {
        return true;
    };
    let mut checked = 0;
    for entry in entries {
        checked += 1;
        if checked > 1024 {
            return true;
        }
        let Ok(entry) = entry else {
            return true;
        };
        let sibling = entry.path();
        if core::key(&sibling) == core::key(project)
            || (is_name(&sibling, &["Engine"]) && !is_name(project, &["Engine"]))
        {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&sibling) else {
            return true;
        };
        if core::is_link(&meta) || !meta.is_dir() {
            continue;
        }
        let binary = sibling.join("Binaries");
        if [
            "Win64",
            "Win64r",
            "Win64h",
            "Win64rh",
            "Win64hr",
            "Win64_shipping",
        ]
        .iter()
        .any(|name| binary.join(name).is_dir())
        {
            return true;
        }
    }
    false
}
pub fn installation_root(exe: &Path) -> PathBuf {
    if let Some(dir) = exe.parent()
        && unreal_binary_dir(dir)
        && let Some(project) = dir.parent().and_then(Path::parent)
        && shared_unreal_projects(project)
    {
        return project.to_path_buf();
    }
    steam_root(exe).unwrap_or_else(|| game_root(exe))
}
fn ancestors_into(p: &Path, set: &mut HashSet<String>) {
    for parent in p.ancestors() {
        set.insert(core::key(parent));
    }
}
pub fn scan(
    roots: &[PathBuf],
    cancel: &AtomicBool,
    progress: impl FnMut(u64, u64, &Path),
) -> Result<Report> {
    let records = if cancel.load(Ordering::Relaxed) {
        vec![]
    } else {
        crate::game_installations::scan_records(cancel)
    };
    scan_with_records(roots, cancel, progress, records)
}
fn scan_with_records(
    roots: &[PathBuf],
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64, u64, &Path),
    mut records: Vec<crate::game_installations::Install>,
) -> Result<Report> {
    let start = Instant::now();
    let mut report = Report::default();
    let mut seen = HashSet::new();
    let mut evidence = HashSet::new();
    let mut sr_evidence = HashSet::new();
    let mut anti = HashSet::new();
    let mut candidates = Vec::new();
    let mut steam_dirs = HashSet::new();
    let mut engine_entries = HashSet::new();
    let mut platform_entries = HashSet::new();
    let mut dxvk_games = HashSet::new();
    for root in roots {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let root = match core::no_links(root) {
            Ok(p) if p.is_dir() => p,
            _ => {
                report.skip(root, "目录不可访问或属于目录联接");
                continue;
            }
        };
        if let Some(dir) = steam_apps(&root) {
            steam_dirs.insert(dir);
        }
        let mut stack = vec![root];
        while let Some(dir) = stack.pop() {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            if !seen.insert(core::key(&dir)) {
                continue;
            }
            if is_name(&dir, &["steamapps"]) {
                steam_dirs.insert(dir.clone());
            }
            report.directories += 1;
            // Only root ancestors are checked repeatedly. Every discovered entry is
            // checked for reparse points before traversal. No link is followed.
            let entries = match fs::read_dir(&dir) {
                Ok(e) => e,
                Err(_) => {
                    report.skip(&dir, "无法读取目录");
                    continue;
                }
            };
            // Keep only paths we will open. Asset-heavy directories can contain
            // thousands of unrelated files; engine probes only use DLL names.
            let mut executables = Vec::new();
            let mut gog_manifests = Vec::new();
            let mut dlls = HashSet::new();
            let mut data_dirs = HashMap::new();
            let mut has_installer = false;
            let mut has_build_info = false;
            let mut has_anti = false;
            for entry in entries {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(entry) = entry else {
                    report.skip(&dir, "无法读取目录条目");
                    continue;
                };
                let meta = match entry.metadata() {
                    Ok(m) => m,
                    Err(_) => {
                        report.skip(&entry.path(), "无法读取文件信息");
                        continue;
                    }
                };
                if core::is_link(&meta) {
                    report.skip(&entry.path(), "已跳过符号链接或目录联接");
                    continue;
                }
                let name = entry.file_name();
                let name = name.to_string_lossy();
                let lower = name.to_lowercase();
                has_anti = has_anti || AntiCheat::from_lowercase_filename(&lower).is_some();
                if meta.is_dir() {
                    has_installer |= lower == "__installer";
                    if !SKIP.contains(&lower.as_str()) {
                        stack.push(entry.path());
                    } else {
                        report.skip(&entry.path(), "已跳过系统或缓存目录");
                    }
                    if let Some(stem) = lower.strip_suffix("_data") {
                        data_dirs.insert(stem.to_owned(), entry.path());
                    }
                } else if lower.ends_with(".exe") {
                    executables.push((name.into_owned(), entry.path()));
                } else if lower.ends_with(".dll") {
                    dlls.insert(lower);
                } else if lower == ".build.info" {
                    has_build_info = true;
                } else if lower.ends_with(".info")
                    && (lower.starts_with("goggame-") || lower.starts_with("goggame_"))
                {
                    gog_manifests.push(entry.path());
                }
            }
            let local_fg = dlls.contains("nvngx_dlssg.dll") || dlls.contains("sl.dlss_g.dll");
            if local_fg {
                ancestors_into(&dir, &mut evidence);
            }
            if dlls.contains("nvngx_dlss.dll") || dlls.contains("sl.dlss.dll") {
                ancestors_into(&dir, &mut sr_evidence);
            }
            if has_anti {
                ancestors_into(&dir, &mut anti);
            }
            if report.directories % 100 == 0 {
                progress(report.directories, report.skipped, &dir);
            }
            if has_installer && let Some(record) = crate::game_installations::ea(&dir) {
                records.push(record);
            }
            if has_build_info && let Some(record) = crate::game_installations::build_info(&dir) {
                records.push(record);
            }
            for path in gog_manifests {
                records.extend(crate::game_installations::gog_entries(&path));
            }
            for (name, path) in executables {
                // Crytek's canonical GameLauncher is the renderer itself, but
                // only when its project/asset/engine layout is verified.
                let cry = name
                    .eq_ignore_ascii_case("GameLauncher.exe")
                    .then(|| crate::game_engines::cryengine(&path))
                    .flatten();
                if auxiliary_exe(&name) && cry.is_none() || is_steam_client_binary(&path) {
                    continue;
                }
                if let Err(error) = core::pe64(&path, false) {
                    if core::is_x86_game(&path)
                        && (crate::game_engines::dxvk_entry(&path).is_some()
                            || dir.join(core::OWN).is_dir())
                    {
                        dxvk_games.insert(core::key(&path));
                    } else {
                        if error.chain().any(|e| {
                            e.downcast_ref::<std::io::Error>()
                                .is_some_and(|io| io.kind() == std::io::ErrorKind::PermissionDenied)
                        }) {
                            report.skip(&path, &crate::xbox::access_hint(&path));
                        }
                        continue;
                    }
                }
                let xbox = crate::xbox::identified(&path);
                let wegame = crate::game_installations::wegame_renderer(&path);
                let engine = cry.or_else(|| crate::game_engines::probe(&path, &dlls));
                let mut row = Game {
                    exe: path.to_string_lossy().into(),
                    root: xbox
                        .as_ref()
                        .map(|g| g.root.clone())
                        .unwrap_or_else(|| installation_root(&path))
                        .to_string_lossy()
                        .into(),
                    title: xbox.as_ref().map(|g| g.title.clone()).unwrap_or_default(),
                    ..Default::default()
                };
                if xbox.is_some() {
                    row.rank += 40;
                    row.reasons.push("Xbox PC 安装信息已确认入口".into());
                }
                if let Some(install) = wegame {
                    row.root = install.root.display().to_string();
                    row.title = install.title;
                    row.rank += 40;
                    row.reasons.push("WeGame 安装信息已确认游戏本体".into());
                }
                if let Some(entry) = engine {
                    row.root = entry.root.display().to_string();
                    if !entry.title.is_empty() {
                        row.title = entry.title;
                    }
                    row.rank += 30;
                    row.reasons
                        .push(format!("{} 游戏结构已确认（兼容性待确认）", entry.engine));
                    engine_entries.insert(core::key(&path));
                }
                if local_fg {
                    row.rank += 80;
                    row.reasons.push("同目录有 DLSS 帧生成组件".into());
                }
                if path
                    .file_stem()
                    .is_some_and(|s| s.to_string_lossy().to_lowercase().contains("shipping"))
                {
                    row.rank += 25;
                    row.reasons.push("Unreal Shipping 本体".into());
                } else if unreal_binary_dir(&dir) {
                    row.rank += 20;
                    row.reasons
                        .push("Unreal 游戏目录候选（兼容性待确认）".into());
                }
                if !data_dirs.is_empty()
                    && let Some(data) = path
                        .file_stem()
                        .and_then(|stem| data_dirs.get(&stem.to_string_lossy().to_lowercase()))
                    && let Some(title) = if dlls.contains("unityplayer.dll") {
                        Some(String::new())
                    } else {
                        crate::game_engines::embedded_unity_title(data)
                    }
                {
                    if row.title.is_empty() {
                        row.title = title;
                    }
                    row.rank += 20;
                    row.reasons
                        .push("Unity 游戏本体候选（兼容性待确认）".into());
                }
                if unreal_binary_dir(&dir) || is_name(&dir, &["win64", "x64", "bin64"]) {
                    row.rank += 5;
                }
                candidates.push(row);
            }
        }
    }
    let manifests = steam_manifests(&steam_dirs);
    let mut groups: BTreeMap<String, Vec<Game>> = BTreeMap::new();
    for mut row in candidates {
        if let Some((record, _)) = crate::game_installations::scan_match(&row, &records) {
            row.root = record.root.display().to_string();
            if !record.title.is_empty() {
                row.title = record.title.clone();
            }
            row.rank += 40;
            row.reasons
                .push(format!("{} 安装记录已确认游戏入口", record.source));
            platform_entries.insert(core::key(Path::new(&row.exe)));
        }
        let base = Path::new(&row.root);
        let exe = Path::new(&row.exe);
        if let Some((steam, title)) = steam_root(exe).and_then(|steam| {
            manifests
                .get(&core::key(&steam))
                .map(|title| (steam, title))
        }) {
            row.title = if core::key(base) == core::key(&steam) {
                title.clone()
            } else {
                format!(
                    "{} · {}",
                    title,
                    base.file_name().unwrap_or_default().to_string_lossy()
                )
            };
            row.rank += 35;
            row.reasons.push("Steam 已安装游戏".into());
            if !renderer_name(exe, base)
                && crate::game_engines::graphics_import(exe)
                && crate::game_name_windows::products(exe)
                    .iter()
                    .any(|product| {
                        crate::game_engines::normalized(product)
                            == crate::game_engines::normalized(title)
                    })
            {
                platform_entries.insert(core::key(exe));
                row.reasons.push("游戏产品信息与图形入口已确认".into());
            }
        }
        if base.parent().is_some()
            && evidence.contains(&core::key(base))
            && !row.reasons.iter().any(|r| r.contains("DLSS"))
        {
            row.rank += 60;
            row.reasons.push("游戏目录内有 DLSS 帧生成组件".into());
        }
        if base.parent().is_some()
            && sr_evidence.contains(&core::key(base))
            && !row.reasons.iter().any(|r| r.contains("DLSS"))
        {
            row.rank += 30;
            row.reasons
                .push("发现 DLSS 超分组件（不代表支持帧生成）".into());
        }
        if row.reasons.is_empty() && !exe.parent().unwrap().join(core::OWN).exists() {
            continue;
        }
        let name = exe
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        if non_rendering_role(exe) {
            continue;
        }
        if renderer_name(exe, base) {
            row.rank += 15;
        }
        if name.contains("dx12")
            || name.contains("d3d12")
            || exe.parent().is_some_and(|dir| is_name(dir, &["x64_dx12"]))
        {
            row.rank += 10;
        }
        row.anti = anti.contains(&core::key(base));
        if row.anti {
            row.reasons.push("发现反作弊组件，兼容性需确认".into());
        }
        groups.entry(core::key(base)).or_default().push(row);
    }
    for mut rows in groups.into_values() {
        rows.sort_by(|a, b| {
            b.rank
                .cmp(&a.rank)
                .then_with(|| core::key(Path::new(&a.exe)).cmp(&core::key(Path::new(&b.exe))))
        });
        let has_unreal = rows.iter().any(|g| {
            let p = Path::new(&g.exe);
            unreal_binary_dir(p.parent().unwrap())
                && p.file_stem()
                    .is_some_and(|s| s.to_string_lossy().to_lowercase().contains("shipping"))
        });
        let has_named = rows
            .iter()
            .any(|g| renderer_name(Path::new(&g.exe), Path::new(&g.root)));
        let has_unity = rows
            .iter()
            .any(|g| g.reasons.iter().any(|r| r.contains("Unity 游戏本体")));
        let has_engine = rows
            .iter()
            .any(|g| engine_entries.contains(&core::key(Path::new(&g.exe))));
        let owned = rows.iter().any(|g| {
            Path::new(&g.exe)
                .parent()
                .is_some_and(|p| p.join(core::OWN).is_dir())
        });
        if rows[0].title.is_empty()
            && !has_unreal
            && !has_unity
            && !has_engine
            && !has_named
            && !owned
            && !rows
                .iter()
                .any(|g| platform_entries.contains(&core::key(Path::new(&g.exe))))
        {
            report.skip(
                Path::new(&rows[0].root),
                "缺少可确认的游戏身份线索，仍可手动添加",
            );
            continue;
        }
        let mut targets = Vec::new();
        let mut directories = HashSet::new();
        let mut legacy_targets = Vec::new();
        let mut legacy_dirs = HashSet::new();
        for row in &rows {
            let path = Path::new(&row.exe);
            let unreal = unreal_binary_dir(path.parent().unwrap())
                && path
                    .file_stem()
                    .is_some_and(|s| s.to_string_lossy().to_lowercase().contains("shipping"));
            let unity = row.reasons.iter().any(|r| r.contains("Unity 游戏本体"));
            let local_fg = row.reasons.iter().any(|r| r == "同目录有 DLSS 帧生成组件");
            let owned = path.parent().unwrap().join(core::OWN).is_dir();
            let xbox = row
                .reasons
                .iter()
                .any(|r| r == "Xbox PC 安装信息已确认入口");
            let wegame = row
                .reasons
                .iter()
                .any(|r| r == "WeGame 安装信息已确认游戏本体");
            let engine = engine_entries.contains(&core::key(path));
            let platform = platform_entries.contains(&core::key(path));
            // A Steam manifest identifies the installation, not every EXE in
            // it. Root-wide DLSS evidence likewise cannot identify a sidecar
            // utility in another directory as a rendering process.
            if (has_unreal && !unreal && !xbox && !wegame)
                || ((has_engine || has_unity) && !engine && !unity && !unreal && !owned)
                || (!unreal
                    && !unity
                    && !engine
                    && !platform
                    && !renderer_name(path, Path::new(&row.root))
                    && !local_fg
                    && !xbox
                    && !wegame
                    && !owned)
            {
                continue;
            }
            let directory = core::key(path.parent().unwrap());
            if dxvk_games.contains(&core::key(path)) {
                if legacy_dirs.insert(directory) {
                    legacy_targets.push(row.exe.clone());
                }
            } else if directories.insert(directory) {
                targets.push(row.exe.clone());
            }
        }
        // A launcher with both architectures must never receive a mixed deployment.
        if targets.is_empty() {
            targets = std::mem::take(&mut legacy_targets);
        }
        if targets.is_empty() {
            continue;
        }
        let mut primary = rows
            .into_iter()
            .find(|row| row.exe == targets[0])
            .expect("first deployment target belongs to scan group");
        // The first surviving renderer is the display icon and parameter target.
        primary.targets = targets;
        // Preserve the recovery path if a game gains a 64-bit renderer after
        // the user installed the 32-bit helper in a separate subdirectory.
        primary
            .cleanup_only
            .extend(legacy_targets.into_iter().filter(|exe| {
                Path::new(exe).parent().is_some_and(|dir| {
                    !directories.contains(&core::key(dir)) && has_deployment_files(dir)
                })
            }));
        primary.repair_renderer();
        report.rows.push(primary);
    }
    report.rows.sort_by(|a, b| {
        b.rank
            .cmp(&a.rank)
            .then_with(|| a.exe.to_lowercase().cmp(&b.exe.to_lowercase()))
    });
    report.candidates = report.rows.len();
    report.cancelled = cancel.load(Ordering::Relaxed);
    report.seconds = start.elapsed().as_secs_f64();
    Ok(report)
}
