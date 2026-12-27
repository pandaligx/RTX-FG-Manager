use crate::{assets, win};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};
pub const OWN: &str = ".rtx-fg-v3";
pub const MARKER: &str = "install.json";
pub const INI: &str = "dlssg_sm86.ini";
pub const PROXIES: [&str; 23] = [
    "version.dll",
    "winmm.dll",
    "dinput8.dll",
    "winhttp.dll",
    "dxgi.dll",
    "dbghelp.dll",
    "d3d12.dll",
    "d3d9.dll",
    "d3d10.dll",
    "d3d11.dll",
    "dsound.dll",
    "wininet.dll",
    "binkw64.dll",
    "bink2w64.dll",
    "xinput1_1.dll",
    "xinput1_2.dll",
    "xinput1_3.dll",
    "xinput1_4.dll",
    "xinput9_1_0.dll",
    "xinputuap.dll",
    crate::mfg_plugin::ENTRY,
    "rtx-encore.asi",
    "OptiScaler.asi",
];
pub const BACKENDS: [&str; 15] = [
    crate::mfg_unlock::x86::BACKEND,
    crate::optiscaler_nr::BACKEND,
    crate::anr::BACKEND,
    crate::mfg_unlock::BACKEND,
    "native20",
    "native30",
    "native_x6_20",
    "native_x6_30",
    "rtx20",
    "rtx30",
    "upstream_sm86",
    crate::upstream040::BACKEND,
    crate::rtxmfg::BACKEND,
    crate::transfusion::BACKEND,
    crate::encore::BACKEND,
];
pub const SCHEMES: [&str; 3] = [
    "0.2.6 · DX12/Vulkan（正式）",
    "0.2.6 · 5X/6X · DX12/Vulkan（实验）",
    "初始方案 · GitHub 第一版",
];
pub const LEGACY: [(&str, &str); 2] = [
    (
        "14e10c5d16bf41372985f2e2b30e55b74f9cf8f848dadca26cc25d15eb825f4f",
        "106b4877495b6329bf2a085b7c01268a812e45996a140a3bafa27b8a19e8fb45",
    ),
    (
        "2a2bf3176c3f7f12c923828bbacb1335dc93d66173c38a7073acdffe89dea229",
        "3040ae0e8f6625c0ca541db64d3b4b6c4e38cf21768eb73897bc23971fcf0378",
    ),
];
pub fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub fn digest(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}
pub fn valid_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub fn key(p: &Path) -> String {
    if cfg!(windows) {
        p.to_string_lossy().replace('/', "\\").to_lowercase()
    } else {
        // Host paths are case-sensitive; a backslash is a filename character.
        p.to_string_lossy().into_owned()
    }
}
pub fn within(p: &Path, root: &Path) -> bool {
    if !cfg!(windows) {
        return p.starts_with(root);
    }
    let p = key(p);
    let r = key(root).trim_end_matches('\\').to_owned();
    p == r || p.starts_with(&(r + "\\"))
}
pub fn is_link(meta: &fs::Metadata) -> bool {
    use crate::platform::MetadataExt;
    meta.file_type().is_symlink() || meta.file_attributes() & 0x400 != 0
}
pub fn no_links(path: &Path) -> Result<PathBuf> {
    let p = std::path::absolute(path)?;
    for q in p.ancestors() {
        match fs::symlink_metadata(q) {
            Ok(m) => ensure!(!is_link(&m), "拒绝操作链接或目录联接：{}", q.display()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(p)
}
fn pe_machine(path: &Path, dll: bool) -> Result<u16> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) => return unreadable_pe_machine(path, dll, error),
    };
    let size = file.metadata()?.len();
    let mut h = [0; 64];
    file.read_exact(&mut h).context("EXE 文件头不完整")?;
    ensure!(&h[..2] == b"MZ", "不是 Windows EXE 文件");
    let off = u32::from_le_bytes(h[60..64].try_into()?) as u64;
    ensure!(
        off.checked_add(24).is_some_and(|n| n <= size),
        "EXE 文件头不完整"
    );
    file.seek(SeekFrom::Start(off))?;
    let mut h = [0; 24];
    file.read_exact(&mut h)?;
    ensure!(&h[..4] == b"PE\0\0", "不是 Windows EXE 文件");
    ensure!(
        (u16::from_le_bytes([h[22], h[23]]) & 0x2000 != 0) == dll,
        "EXE / DLL 类型不匹配"
    );
    Ok(u16::from_le_bytes([h[4], h[5]]))
}
fn unreadable_pe_machine(path: &Path, dll: bool, error: std::io::Error) -> Result<u16> {
    if !dll && error.kind() == std::io::ErrorKind::PermissionDenied {
        // GDK flat installs can expose writable game folders while a declared
        // EXE remains encrypted. Require an exact declaration or a bounded,
        // package-specific renderer rule; never substitute a launcher path.
        no_links(path)?;
        if fs::metadata(path)?.is_file()
            && let Some(game) = crate::xbox::identified(path)
        {
            return Ok(game.machine);
        }
        return Err(error).context(crate::xbox::access_hint(path));
    }
    Err(error).with_context(|| format!("无法读取文件：{}", path.display()))
}

#[cfg(test)]
mod protected_exe_tests {
    use super::*;

    #[test]
    fn xbox_protected_nested_exe_requires_its_own_declaration() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("Xbox/Call of Duty/Content");
        fs::create_dir_all(root.join("sp26")).unwrap();
        let main = root.join("cod.exe");
        let game = root.join("sp26/sp26-cod.exe");
        for exe in [&main, &game] {
            fs::write(exe, b"synthetic protected bytes").unwrap();
        }
        let config = root.join("MicrosoftGame.config");
        fs::write(&config, r#"<Game><ExecutableList><Executable Name="cod.exe" TargetDeviceFamily="PC"/></ExecutableList></Game>"#).unwrap();
        let denied = || std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert_eq!(
            unreadable_pe_machine(&main, false, denied()).unwrap(),
            0x8664
        );
        assert!(unreadable_pe_machine(&game, false, denied()).is_err());
        fs::write(&config, r#"<Game><ExecutableList><Executable Name="cod.exe" TargetDeviceFamily="PC"/><Executable Name="sp26\sp26-cod.exe" TargetDeviceFamily="PC"/></ExecutableList></Game>"#).unwrap();
        assert_eq!(
            unreadable_pe_machine(&game, false, denied()).unwrap(),
            0x8664
        );
        assert_eq!(crate::xbox::declared(&game).unwrap().exe, game);
        // The declaration never overrides invalid readable bytes or a DLL check.
        assert!(pe_machine(&game, false).is_err());
        assert!(unreadable_pe_machine(&game, true, denied()).is_err());
        assert!(
            unreadable_pe_machine(&game, false, std::io::Error::from_raw_os_error(32)).is_err()
        );
        fs::remove_file(&game).unwrap();
        assert!(unreadable_pe_machine(&game, false, denied()).is_err());
    }

    #[test]
    fn xbox_protected_exe_keeps_manifest_architecture_and_package_boundary() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("Content/sub/game.exe");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, b"synthetic protected bytes").unwrap();
        let config = temp.path().join("Content/MicrosoftGame.config");
        let denied = || std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        fs::write(&config, r#"<Game><ExecutableList><Executable Name="sub\game.exe" TargetDeviceFamily="PC" Architecture="ARM64"/></ExecutableList></Game>"#).unwrap();
        assert_eq!(
            unreadable_pe_machine(&exe, false, denied()).unwrap(),
            0xaa64
        );
        fs::write(
            exe.parent().unwrap().join("MicrosoftGame.config"),
            "<Game/>",
        )
        .unwrap();
        assert!(unreadable_pe_machine(&exe, false, denied()).is_err());
        assert!(unreadable_pe_machine(&config, false, denied()).is_err());
    }

    #[test]
    fn xbox_cod_renderer_rule_handles_denied_read_without_accepting_corrupt_pe() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("Content");
        let exe = root.join("sp26/sp26-cod.exe");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, b"synthetic protected bytes").unwrap();
        fs::write(root.join("bootstrapper.exe"), b"fixture only").unwrap();
        fs::write(root.join("MicrosoftGame.config"), r#"<Game><Identity Name="38985CA0.COREBase" Publisher="CN=07A9AC0F-5502-4D92-BA69-01D5D39D1E92"/><ExecutableList><Executable Name="bootstrapper.exe" TargetDeviceFamily="PC"/></ExecutableList><StoreId>9N201KQXS5BM</StoreId></Game>"#).unwrap();
        let denied = || std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert_eq!(
            unreadable_pe_machine(&exe, false, denied()).unwrap(),
            0x8664
        );
        assert!(unreadable_pe_machine(&exe, true, denied()).is_err());
        assert!(library_location(&exe).is_err());
        assert!(pe64(&exe, false).is_err());
        fs::remove_file(root.join("bootstrapper.exe")).unwrap();
        assert!(unreadable_pe_machine(&exe, false, denied()).is_err());
    }
}
pub fn pe64(path: &Path, dll: bool) -> Result<()> {
    ensure!(
        pe_machine(path, dll)? == 0x8664,
        "此补丁仅支持 Windows x64（64 位）程序，当前文件架构不匹配，无法安装补丁。请确认选择的是游戏本体 EXE。"
    );
    Ok(())
}
/// Adding an EXE to the library does not imply it supports the x64 payload.
pub fn is_x86_game(exe: &Path) -> bool {
    pe_machine(exe, false).is_ok_and(|machine| machine == 0x14c)
}
pub fn library_location(exe: &Path) -> Result<PathBuf> {
    let p = location(exe, false)?;
    pe_machine(&p, false)?;
    Ok(p)
}
pub fn location(exe: &Path, must_exist: bool) -> Result<PathBuf> {
    location_checked(exe, must_exist, true)
}
fn location_checked(exe: &Path, must_exist: bool, require_parent: bool) -> Result<PathBuf> {
    let p = no_links(exe)?;
    let s = p.to_string_lossy();
    ensure!(
        p.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe")),
        "请选择游戏本体 EXE"
    );
    ensure!(
        !s.starts_with("\\\\") && !s.get(2..).unwrap_or_default().contains(':'),
        "不支持网络路径或备用数据流"
    );
    let windows = PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into()));
    ensure!(!within(&p, &windows), "不能部署到 Windows 系统目录");
    ensure!(
        key(&p) != key(&std::env::current_exe()?) && !within(&p, &assets::cache_root()?),
        "不能把管理器或随包运行环境当作游戏部署"
    );
    ensure!(
        p.parent()
            .is_some_and(|parent| !require_parent || parent.is_dir()),
        "游戏目录不存在"
    );
    if must_exist {
        pe64(&p, false)?;
    }
    Ok(p)
}
/// Keep the executable used for compatibility/process checks separate from the
/// directory selected for an OptiScaler plugin or another explicit deployment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeploymentTarget {
    pub game_exe: PathBuf,
    pub directory: PathBuf,
    /// Other rendering/cleanup EXEs in the same library group. They guard
    /// mutations and identify sibling runtime journals during restoration;
    /// they never become implicit patch deployment or cleanup targets.
    pub guard_exes: Vec<PathBuf>,
    /// Used only for a fresh MFG plugin host. Existing hosts keep their filename.
    pub mfg_host_entry: &'static str,
    pub mfg_menu_language: Option<&'static str>,
}
impl DeploymentTarget {
    /// Use the same platform path identity as the primary deployment record.
    pub(crate) fn matches_exe(&self, saved: &str) -> bool {
        key(Path::new(saved)) == key(&self.game_exe)
    }

    pub fn for_game(exe: &Path) -> Self {
        Self {
            game_exe: exe.into(),
            directory: exe.parent().unwrap_or(exe).into(),
            guard_exes: Vec::new(),
            mfg_host_entry: crate::mfg_nightly::DEFAULT_HOST,
            mfg_menu_language: None,
        }
    }
    pub fn custom(exe: &Path, directory: &Path) -> Self {
        Self {
            game_exe: exe.into(),
            directory: directory.into(),
            guard_exes: Vec::new(),
            mfg_host_entry: crate::mfg_nightly::DEFAULT_HOST,
            mfg_menu_language: None,
        }
    }
    pub fn validate(&self, must_exist: bool) -> Result<Self> {
        // An external plugin folder may remain after uninstalling its game.
        // Only inspection/cleanup may use the recorded missing EXE; deployment
        // and parameter writes still require the actual x64 game executable.
        let game_exe =
            location_checked(&self.game_exe, must_exist, must_exist || !self.is_custom())?;
        let directory = deployment_directory(&self.directory)?;
        let mut guards = BTreeMap::new();
        for exe in &self.guard_exes {
            // Old grouped binaries may have disappeared after a game update.
            // Keep their process identity without making them install targets.
            let exe = location_checked(exe, false, false)?;
            if key(&exe) != key(&game_exe) {
                guards.insert(key(&exe), exe);
            }
        }
        Ok(Self {
            game_exe,
            directory,
            guard_exes: guards.into_values().collect(),
            mfg_host_entry: self.mfg_host_entry,
            mfg_menu_language: self.mfg_menu_language,
        })
    }
    pub fn validate_for_scheme(&self, scheme: &str) -> Result<Self> {
        if scheme != crate::mfg_unlock::x86::SCHEME {
            return self.validate(true);
        }
        let target = self.validate(false)?;
        ensure!(
            !target.is_custom() && pe_machine(&target.game_exe, false)? == 0x14c,
            "请选择 32 位游戏主程序，64 位游戏请使用独立版。"
        );
        Ok(target)
    }
    pub fn is_custom(&self) -> bool {
        self.game_exe
            .parent()
            .is_none_or(|p| key(p) != key(&self.directory))
    }
    pub fn record_exe(&self) -> Option<String> {
        self.is_custom()
            .then(|| self.game_exe.to_string_lossy().into_owned())
    }
    pub fn validate_record(&self, record: &Record) -> Result<()> {
        ensure!(
            record
                .game_exe
                .as_ref()
                .is_none_or(|exe| key(Path::new(exe)) == key(&self.game_exe)),
            "此部署目录已关联其他游戏，请先从原游戏条目卸载补丁"
        );
        Ok(())
    }
}
pub fn deployment_directory(directory: &Path) -> Result<PathBuf> {
    let p = no_links(directory)?;
    let s = p.to_string_lossy();
    ensure!(
        !s.starts_with("\\\\") && !s.get(2..).unwrap_or_default().contains(':'),
        "不支持网络路径或备用数据流"
    );
    ensure!(
        p.is_dir() && p.parent().is_some(),
        "请选择已存在的部署文件夹，不能使用磁盘根目录"
    );
    let windows = PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into()));
    ensure!(!within(&p, &windows), "不能部署到 Windows 系统目录");
    ensure!(
        !within(&p, &assets::cache_root()?) && !within(&p, &crate::preferences::directory()),
        "不能部署到管理器缓存或设置目录"
    );
    ensure!(
        !p.components()
            .any(|c| c.as_os_str().eq_ignore_ascii_case(OWN)),
        "不能把补丁内部工作目录作为部署目标"
    );
    Ok(p)
}
pub fn blocking_processes(target: &DeploymentTarget) -> Result<Vec<win::BlockingProcess>> {
    let mut processes = BTreeMap::new();
    for exe in std::iter::once(&target.game_exe).chain(&target.guard_exes) {
        let dir = exe.parent().context("无效游戏路径")?;
        let expected = if exe == &target.game_exe && !target.is_custom() {
            None
        } else {
            Some(exe.as_path())
        };
        for p in win::processes_in_directory(dir, expected)? {
            processes.insert(p.pid, p);
        }
    }
    if target.is_custom() {
        for p in win::processes_in_directory(&target.directory, None)? {
            processes.insert(p.pid, p);
        }
    }
    let helper = target.directory.join(crate::mfg_unlock::x86::HELPER);
    if helper.is_dir() {
        for p in win::processes_in_directory(&no_links(&helper)?, None)? {
            processes.insert(p.pid, p);
        }
    }
    Ok(processes.into_values().collect())
}
pub fn assert_target_stopped(target: &DeploymentTarget) -> Result<()> {
    let processes = blocking_processes(target)?;
    ensure!(
        processes.is_empty(),
        "请先完全退出游戏及同目录程序：{}",
        processes
            .iter()
            .map(|p| format!("{} (PID {})", p.name, p.pid))
            .collect::<Vec<_>>()
            .join(", ")
    );
    Ok(())
}

pub fn normalize_proxies(proxies: &[String]) -> Result<Vec<String>> {
    ensure!(
        !proxies.is_empty() && proxies.len() <= PROXIES.len(),
        "DLL 入口选择无效"
    );
    ensure!(
        proxies.iter().all(|n| PROXIES.contains(&n.as_str()))
            && proxies
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len()
                == proxies.len(),
        "DLL 入口选择无效"
    );
    Ok(PROXIES
        .iter()
        .filter(|p| proxies.iter().any(|n| n == **p))
        .map(|s| (*s).into())
        .collect())
}
pub fn config_name(backend: &str) -> &'static str {
    if backend == crate::optiscaler_nr::BACKEND {
        crate::optiscaler_nr::CONFIG
    } else if backend == crate::mfg_unlock::x86::BACKEND {
        crate::mfg_unlock::x86::CONFIG
    } else if backend == crate::mfg_unlock::BACKEND {
        crate::mfg_unlock::CONFIG
    } else if backend == crate::anr::BACKEND {
        crate::anr::CONFIG
    } else if backend == crate::encore::BACKEND {
        crate::encore::CONFIG
    } else if backend == crate::rtxmfg::BACKEND {
        crate::rtxmfg::CONFIG
    } else if backend == crate::transfusion::BACKEND {
        crate::transfusion::CONFIG
    } else {
        INI
    }
}
/// A stable scheme ID can acquire a new configuration protocol. Never apply
/// that protocol to a previously installed backend merely because its ID matches.
pub fn backend_matches_profile(backend: &str, profile: &str) -> bool {
    match profile {
        crate::anr::PROFILE => backend == crate::anr::BACKEND,
        crate::mfg_unlock::PROFILE => backend == crate::mfg_unlock::BACKEND,
        crate::mfg_unlock::x86::PROFILE => backend == crate::mfg_unlock::x86::BACKEND,
        crate::optiscaler_nr::PROFILE => backend == crate::optiscaler_nr::BACKEND,
        crate::upstream040::PROFILE
        | crate::upstream040::PROFILE_041
        | crate::upstream040::PROFILE_043 => backend == crate::upstream040::BACKEND,
        crate::encore::PROFILE => backend == crate::encore::BACKEND,
        crate::transfusion::PROFILE => backend == crate::transfusion::BACKEND,
        crate::rtxmfg::PROFILE => backend == crate::rtxmfg::BACKEND,
        "upstream035" | "upstream031" | crate::presets::MFG_VULKAN => backend == "upstream_sm86",
        "native026" => backend.starts_with("native"),
        "initial" => matches!(backend, "rtx20" | "rtx30"),
        _ => false,
    }
}
pub fn folder(backend: &str) -> Result<&str> {
    ensure!(
        BACKENDS.contains(&backend) || backend == "manual",
        "未知显卡方案"
    );
    Ok(if backend.starts_with("native_x6") {
        "native-x6"
    } else if backend.starts_with("native") {
        "native"
    } else {
        backend
    })
}
pub fn deployment_names(backend: &str, proxies: &[String]) -> Result<Vec<String>> {
    deployment_names_for_version(backend, proxies, None)
}

pub(crate) fn deployment_names_for_version(
    backend: &str,
    proxies: &[String],
    version: Option<&str>,
) -> Result<Vec<String>> {
    folder(backend)?;
    let mut names = normalize_proxies(proxies)?;
    if backend == crate::optiscaler_nr::BACKEND {
        ensure!(
            names.len() == 1 && crate::optiscaler_nr::ENTRIES.contains(&names[0].as_str()),
            "OptiScaler 每次仅使用一个入口"
        );
        names.push(crate::optiscaler_nr::CONFIG.into());
        names.extend(
            crate::optiscaler_nr::components()
                .iter()
                .copied()
                .map(str::to_owned),
        );
        return Ok(names);
    }
    if backend == crate::mfg_unlock::x86::BACKEND {
        return crate::mfg_unlock::x86::deployment_names(&names, version);
    }
    if backend == crate::mfg_unlock::BACKEND {
        ensure!(
            names.len() == 1 && crate::mfg_unlock::PROXIES.contains(&names[0].as_str()),
            "MFG Unlock 每次只能选择一个独立入口"
        );
        names.extend([
            crate::mfg_unlock::CONFIG.into(),
            crate::mfg_unlock::CORE.into(),
            crate::mfg_unlock::NOTICES.into(),
        ]);
        return Ok(names);
    }
    if backend == crate::anr::BACKEND {
        ensure!(
            names.len() == 1 && crate::anr::PROXIES.contains(&names[0].as_str()),
            "ANR 完整方案每次仅安装一个入口"
        );
        names.push(crate::anr::CONFIG.into());
        names.extend(
            crate::anr::components(version)
                .iter()
                .map(|s| (*s).to_owned()),
        );
        return Ok(names);
    }
    ensure!(
        !names.iter().any(|n| n.ends_with(".asi")) || names.len() == 1,
        "ASI 插件与 DLL 加载入口不能同时安装"
    );
    if backend == crate::upstream040::BACKEND {
        ensure!(
            names
                .iter()
                .all(|n| crate::upstream040::PROXIES.contains(&n.as_str())),
            "0.4.0 不提供所选代理入口"
        );
        names.push(INI.into());
        names.extend(
            crate::upstream040::components(version)
                .iter()
                .map(|s| (*s).to_owned()),
        );
        return Ok(names);
    }
    if backend == crate::encore::BACKEND {
        ensure!(
            names
                .iter()
                .all(|n| crate::encore::ENTRIES.contains(&n.as_str())),
            "RTX Encore 不提供所选入口"
        );
        names.extend([crate::encore::CONFIG.into(), crate::encore::NOTICES.into()]);
        return Ok(names);
    }
    if backend == crate::transfusion::BACKEND {
        ensure!(
            names
                .iter()
                .all(|n| crate::transfusion::PROXIES.contains(&n.as_str())),
            "DLSSG-Transfusion 不提供所选入口"
        );
        names.push(crate::transfusion::CONFIG.into());
        return Ok(names);
    }
    if backend == crate::rtxmfg::BACKEND {
        ensure!(
            names
                .iter()
                .all(|n| crate::rtxmfg::ENTRIES.contains(&n.as_str())),
            "MFG Unlocker 不提供所选入口"
        );
        ensure!(
            !crate::rtxmfg::single_entry(version) || names.len() == 1,
            "此版本 MFG 每次只能选择一个加载入口"
        );
        names.push(crate::rtxmfg::config_for(version).into());
        return Ok(names);
    }
    ensure!(
        names.iter().all(|n| PROXIES[..7].contains(&n.as_str())),
        "此方案没有所选 DLL 入口"
    );
    ensure!(
        !backend.starts_with("native")
            || names
                .iter()
                .all(|n| !["dbghelp.dll", "d3d12.dll"].contains(&n.as_str())),
        "此方案没有所选 DLL 入口"
    );
    ensure!(
        backend != "upstream_sm86" || !names.iter().any(|n| n == "winhttp.dll"),
        "上游方案不提供 winhttp.dll 入口"
    );
    ensure!(
        backend.starts_with("native")
            || backend == "upstream_sm86"
            || backend == "manual"
            || names == ["version.dll"],
        "备用 DLL 入口需使用 Native 方案，现有 R2 不能仅改文件名"
    );
    names.push(INI.into());
    Ok(names)
}
pub fn stage_name(name: &str) -> String {
    format!("{}.stage", name.replace('/', "__"))
}
pub fn package(backend: &str, proxies: &[String]) -> Result<BTreeMap<String, Vec<u8>>> {
    let root = folder(backend)?;
    let mut out = BTreeMap::new();
    for name in deployment_names(backend, proxies)? {
        let bytes = assets::bytes(&format!("payloads/{root}/{name}"))?;
        out.insert(name, bytes);
    }
    configure_package(backend, &mut out)?;
    Ok(out)
}
pub fn configure_package(backend: &str, out: &mut BTreeMap<String, Vec<u8>>) -> Result<()> {
    if matches!(
        backend,
        crate::mfg_unlock::BACKEND
            | crate::mfg_unlock::x86::BACKEND
            | crate::anr::BACKEND
            | crate::optiscaler_nr::BACKEND
    ) {
        return Ok(());
    }
    // Bundled upstream runtimes default to the user cache. Moving their extracted
    // components next to a game changes DLL loading behavior (reported by ZZZ).
    if backend == "upstream_sm86"
        || backend == crate::upstream040::BACKEND
        || backend == crate::rtxmfg::BACKEND
        || backend == crate::transfusion::BACKEND
        || backend == crate::encore::BACKEND
    {
        return Ok(());
    }
    let mut bytes = out[INI].clone();
    let sections = crate::cleanup::parse_ini(std::str::from_utf8(&bytes)?);
    if sections.contains_key("Runtime") {
        bytes = crate::diagnostics::edit_ini(
            &bytes,
            "Runtime",
            "CacheDirectory",
            &format!("{OWN}\\cache"),
        )?;
    }
    if backend.starts_with("native") {
        bytes = crate::diagnostics::edit_ini(
            &bytes,
            "Compatibility",
            "Router",
            if backend.ends_with("20") {
                "SM75"
            } else {
                "SM86"
            },
        )?;
    }
    bytes = crate::diagnostics::edit_ini(&bytes, "Logging", "Directory", &format!("{OWN}\\logs"))?;
    out.insert(INI.into(), bytes);
    Ok(())
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct UpstreamOptions {
    pub optimized: bool,
    pub max_generated_frames: u8,
    pub preset: String,
    pub logging_level: u8,
}
impl Default for UpstreamOptions {
    fn default() -> Self {
        Self {
            optimized: true,
            max_generated_frames: 3,
            preset: "Auto".into(),
            logging_level: 1,
        }
    }
}
impl UpstreamOptions {
    pub fn validate(&self) -> Result<()> {
        ensure!(self.max_generated_frames <= 5, "帧生成倍率上限无效");
        ensure!(
            matches!(self.preset.as_str(), "Auto" | "A" | "B"),
            "DLSSG 预设无效"
        );
        ensure!(self.logging_level <= 3, "日志级别无效");
        Ok(())
    }
}
pub fn configure_upstream_ini(bytes: &[u8], options: &UpstreamOptions) -> Result<Vec<u8>> {
    options.validate()?;
    let edits = [
        (
            "FrameGeneration",
            "Optimized",
            if options.optimized { "1" } else { "0" }.to_string(),
        ),
        (
            "FrameGeneration",
            "MaxGeneratedFrames",
            options.max_generated_frames.to_string(),
        ),
        ("Compatibility", "Preset", options.preset.clone()),
        ("Logging", "Level", options.logging_level.to_string()),
    ];
    let mut output = bytes.to_vec();
    for (section, key, value) in edits {
        output = crate::diagnostics::edit_ini(&output, section, key, &value)?;
    }
    Ok(output)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Record {
    pub schema: u32,
    pub backend: String,
    /// Present only for an explicitly selected deployment directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game_exe: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload_version: Option<String>,
    /// Full upstream release identity, including beta labels; never used for paths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_version: Option<String>,
    #[serde(default = "default_proxy")]
    pub proxy: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proxies: Vec<String>,
    pub hashes: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub cleanup_dirs: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheme_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub delta_cache_ids: Vec<String>,
    #[serde(default)]
    pub delta_legacy_cache: bool,
    #[serde(default)]
    pub cache_pending: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cleanup_pending_reasons: Vec<String>,
}
fn default_proxy() -> String {
    "version.dll".into()
}
impl Record {
    pub fn config_name(&self) -> &'static str {
        if self.backend == crate::rtxmfg::BACKEND {
            crate::rtxmfg::config_for(
                self.upstream_version
                    .as_deref()
                    .or(self.payload_version.as_deref()),
            )
        } else {
            config_name(&self.backend)
        }
    }
    pub fn selected(&self) -> Vec<String> {
        if self.proxies.is_empty() {
            vec![self.proxy.clone()]
        } else {
            self.proxies.clone()
        }
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(self.schema == 3, "部署记录无效");
        ensure!(
            self.game_exe.as_ref().is_none_or(|exe| {
                exe.len() <= 32768
                    && Path::new(exe).is_absolute()
                    && Path::new(exe)
                        .extension()
                        .is_some_and(|x| x.eq_ignore_ascii_case("exe"))
            }),
            "自定义部署的游戏关联记录无效"
        );
        ensure!(
            self.delta_cache_ids.len() <= 8
                && self
                    .delta_cache_ids
                    .iter()
                    .all(|id| crate::delta::valid_id(id)),
            "组件缓存记录无效"
        );
        ensure!(
            self.scheme_id
                .as_ref()
                .is_none_or(|id| !id.is_empty() && id.len() <= 150),
            "方案记录无效"
        );
        ensure!(
            self.payload_version
                .as_ref()
                .is_none_or(|v| crate::updater::version(v).is_ok()),
            "部署记录无效"
        );
        ensure!(
            self.upstream_version.as_ref().is_none_or(|v| {
                !v.is_empty()
                    && v.len() <= 100
                    && v.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b".-+_".contains(&c))
            }),
            "上游版本记录无效"
        );
        let p = normalize_proxies(&self.selected())?;
        ensure!(self.proxy == p[0], "部署记录的 DLL 入口不一致");
        let mut names = deployment_names_for_version(
            &self.backend,
            &p,
            self.upstream_version
                .as_deref()
                .or(self.payload_version.as_deref()),
        )?;
        if self.backend == crate::mfg_unlock::x86::BACKEND {
            use crate::mfg_unlock::x86;
            ensure!(
                self.scheme_id.as_deref() == Some(x86::SCHEME)
                    && self.game_exe.is_none()
                    && self.upstream_version.as_deref() == Some(x86::VERSION)
                    && self.payload_version.as_deref() == Some(x86::VERSION),
                "MFG Unlock 版本不匹配"
            );
            x86::verify_hashes(&self.hashes, &self.proxy)?;
        }
        // Split-package candidates tracked these six files in a separate runtime journal.
        if self.backend == crate::optiscaler_nr::BACKEND
            && !self
                .hashes
                .keys()
                .any(|name| name.starts_with("OptiScaler/streamline/"))
        {
            names.retain(|name| !name.starts_with("OptiScaler/streamline/"));
        }
        if self.backend == crate::encore::BACKEND
            && crate::encore::INTEL_FILES
                .iter()
                .any(|n| self.hashes.contains_key(*n))
        {
            names.extend(crate::encore::INTEL_FILES.iter().map(|n| (*n).to_owned()));
        }
        if self.backend == crate::rtxmfg::BACKEND
            && self.hashes.contains_key(crate::rtxmfg::NOTICES)
        {
            names.push(crate::rtxmfg::NOTICES.into());
        }
        if self.config_name() == crate::rtxmfg::MOD_CONFIG {
            crate::rtxmfg::scene::validate_private(self, &mut names)?;
        }
        ensure!(
            self.hashes.len() == names.len()
                && names
                    .iter()
                    .all(|n| self.hashes.get(n).is_some_and(|h| valid_hash(h))),
            "部署记录的 DLL 文件范围无效"
        );
        Ok(())
    }
}
pub(crate) const CONFIG_LIMIT: u64 = 1024 * 1024;

/// Bound the read itself as well as the size check. Game and cache files can
/// change while a different process is writing them.
pub(crate) fn read_bounded(path: &Path, max: u64) -> Result<Vec<u8>> {
    no_links(path)?;
    let file = File::open(path)?;
    let info = file.metadata()?;
    ensure!(info.is_file() && info.len() <= max, "文件类型或大小异常");
    let mut data = Vec::new();
    data.try_reserve_exact(usize::try_from(info.len().saturating_add(1))?)?;
    file.take(max.saturating_add(1)).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= max, "文件超过大小限制");
    Ok(data)
}
pub(crate) fn read_config(path: &Path) -> Result<Vec<u8>> {
    read_bounded(path, CONFIG_LIMIT)
}
pub fn read_json(path: &Path, max: u64) -> Result<serde_json::Value> {
    let data = read_bounded(path, max)?;
    Ok(serde_json::from_slice(
        data.strip_prefix(&[239, 187, 191]).unwrap_or(&data),
    )?)
}
pub fn record(directory: &Path) -> Result<Option<Record>> {
    let p = no_links(&directory.join(OWN).join(MARKER))?;
    if !p.exists() {
        return Ok(None);
    }
    let data = read_json(&p, 20000)?;
    if let Some(proxies) = data.get("proxies") {
        ensure!(
            proxies.as_array().is_some_and(|a| {
                !a.is_empty()
                    // Older cleanup serialized a legacy single-entry record
                    // with an empty list. The explicit entry and exact owned
                    // file set still pass Record::validate below.
                    || data.get("proxy").and_then(serde_json::Value::as_str).is_some()
            }),
            "部署记录的 DLL 入口无效"
        );
    }
    let r: Record = serde_json::from_value(data)?;
    r.validate()?;
    Ok(Some(r))
}
pub fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    no_links(path)?;
    let mut f = OpenOptions::new().write(true).create_new(true).open(path)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(())
}
pub fn atomic_json(path: &Path, value: &impl Serialize) -> Result<()> {
    no_links(path)?;
    let parent = path.parent().context("无效路径")?;
    no_links(parent)?;
    fs::create_dir_all(parent)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(&mut temp, value)?;
    temp.as_file().sync_all()?;
    no_links(path)?;
    temp.persist(path)?;
    Ok(())
}
pub fn assert_stopped(exe: &Path) -> Result<()> {
    let names = win::running_in_directory(exe.parent().context("无效游戏路径")?)?;
    ensure!(
        names.is_empty(),
        "请先完全退出游戏及同目录程序：{}",
        names.join(", ")
    );
    Ok(())
}
/// Read-only early checks. Deployment must repeat them after acquiring its lock.
pub fn preflight_install(exe: &Path, proxies: &[String]) -> Result<()> {
    preflight_install_at(&DeploymentTarget::for_game(exe), proxies)
}
pub fn preflight_install_at(target: &DeploymentTarget, proxies: &[String]) -> Result<()> {
    preflight_for_scheme(target, proxies, "")
}
pub fn preflight_for_scheme(
    target: &DeploymentTarget,
    proxies: &[String],
    scheme: &str,
) -> Result<()> {
    let target = target.validate_for_scheme(scheme)?;
    assert_target_stopped(&target)?;
    if scheme == crate::mfg_unlock::x86::SCHEME {
        crate::mfg_unlock::x86::deployment_names(proxies, None)?;
        let old = record(&target.directory)?;
        ensure!(
            old.as_ref().is_none_or(
                |r| r.backend == crate::mfg_unlock::x86::BACKEND && r.selected() == proxies
            ),
            "请先卸载当前方案，再安装所选方案"
        );
        crate::mfg_unlock::x86::preflight(&target, old.as_ref())?;
    }
    let dir = &target.directory;
    if crate::encore_upgrade::has_pending(dir)?
        || crate::rtxmfg_upgrade::has_pending(dir)?
        || crate::upstream040_upgrade::has_pending(dir)?
    {
        // A transaction may already have published the new entry while its
        // marker still describes the old one. The locked recovery below must
        // reconcile this state; ordinary collision checks cannot classify it.
        normalize_proxies(proxies)?;
        return Ok(());
    }
    let previous = record(dir)?;
    if let Some(record) = &previous {
        target.validate_record(record)?;
    }
    for name in normalize_proxies(proxies)? {
        let path = no_links(&dir.join(&name))?;
        if path.exists() {
            ensure!(path.is_file(), "DLL 入口被目录占用：{name}");
            ensure!(
                previous
                    .as_ref()
                    .and_then(|r| r.hashes.get(&name))
                    .is_some_and(|expected| digest(&path).is_ok_and(|actual| actual == *expected))
                    || crate::cleanup::known_proxy(&path)?,
                "已有其他文件占用 DLL 入口，请先处理冲突：{name}"
            );
        }
    }
    Ok(())
}
/// Apply only managed INI keys. No package download or proxy replacement occurs.
pub fn apply_parameters(
    exe: &Path,
    context: &crate::presets::Context,
    values: &crate::presets::Values,
) -> Result<()> {
    apply_parameters_at(&DeploymentTarget::for_game(exe), context, values)
}
pub fn apply_parameters_at(
    target: &DeploymentTarget,
    context: &crate::presets::Context,
    values: &crate::presets::Values,
) -> Result<()> {
    let target = target.validate_for_scheme(&context.scheme)?;
    let dir = &target.directory;
    let _lock = win::game_lock(dir)?;
    assert_target_stopped(&target)?;
    crate::encore_upgrade::recover_locked(&target)?;
    crate::rtxmfg_upgrade::recover_locked(&target)?;
    crate::rtxmfg_settings::recover_locked(&target)?;
    crate::upstream040_upgrade::recover_locked(&target)?;
    let record = record(dir)?.context("请先安装当前方案再应用参数")?;
    target.validate_record(&record)?;
    context.validate_installed(
        record
            .upstream_version
            .as_deref()
            .or(record.payload_version.as_deref()),
        values,
    )?;
    if record.backend == crate::upstream040::BACKEND {
        ensure!(
            context.profile
                == crate::upstream040::profile_for_version(
                    record
                        .upstream_version
                        .as_deref()
                        .or(record.payload_version.as_deref())
                ),
            "已安装补丁的参数协议已变化，请刷新后再应用"
        );
    }
    ensure!(
        record.scheme_id.as_deref() == Some(context.scheme.as_str()),
        "已部署方案不同，请先安装当前方案"
    );
    ensure!(
        backend_matches_profile(&record.backend, &context.profile),
        "已部署版本使用旧参数协议，请先升级补丁再应用参数"
    );
    ensure!(
        status_at(&target).starts_with("已部署"),
        "补丁文件已变化，请刷新后检查"
    );
    let ini = no_links(&dir.join(record.config_name()))?;
    let before = read_config(&ini)?;
    let after = if record.backend == crate::mfg_unlock::BACKEND {
        crate::mfg_unlock::configure_for_version(
            &before,
            values,
            false,
            record
                .upstream_version
                .as_deref()
                .or(record.payload_version.as_deref()),
        )?
    } else if record.backend == crate::encore::BACKEND {
        crate::encore::configure_for_version(
            &before,
            values,
            record
                .upstream_version
                .as_deref()
                .or(record.payload_version.as_deref()),
        )?
    } else {
        context.configure(&before, values)?
    };
    ensure!(after.len() as u64 <= CONFIG_LIMIT, "配置文件过大");
    if record.backend == crate::encore::BACKEND
        && crate::encore::supports_200(
            record
                .upstream_version
                .as_deref()
                .or(record.payload_version.as_deref()),
        )
    {
        crate::runtime_files::validate_encore_features(&target, &after)?;
    }
    if crate::mfg_unlock::is_backend(&record.backend) {
        return crate::rtxmfg_settings::apply_standalone_locked(&target, &before, &after, values);
    }
    if record.backend == crate::rtxmfg::BACKEND {
        crate::rtxmfg_settings::preflight(
            &target,
            record
                .upstream_version
                .as_deref()
                .or(record.payload_version.as_deref()),
            values,
        )?;
        return crate::rtxmfg_settings::apply_locked(&target, Some((&before, &after)), values);
    }
    crate::silver_palace::sync_locked(&target, &record, Some(&after), || {
        if before != after {
            let mut temp = tempfile::NamedTempFile::new_in(dir)?;
            temp.write_all(&after)?;
            temp.as_file().sync_all()?;
            no_links(&ini)?;
            ensure!(read_config(&ini)? == before, "INI 已变化，请刷新后重试");
            assert_target_stopped(&target)?;
            temp.persist(&ini)?;
        }
        Ok(())
    })?;
    #[cfg(windows)]
    crate::miles_profile::after_preset_locked(&target)?;
    Ok(())
}
pub fn status(exe: &Path) -> String {
    status_at(&DeploymentTarget::for_game(exe))
}
pub fn status_at(target: &DeploymentTarget) -> String {
    fn inner(target: &DeploymentTarget) -> Result<String> {
        let target = target.validate(false)?;
        let dir = &target.directory;
        if crate::encore_upgrade::has_pending(dir)?
            || crate::rtxmfg_upgrade::has_pending(dir)?
            || crate::upstream040_upgrade::has_pending(dir)?
        {
            return Ok("升级未完成 / 可恢复原安装".into());
        }
        if let Some(r) = record(dir)? {
            target.validate_record(&r)?;
            if r.cache_pending {
                return Ok("补丁已移除，缓存待清理".into());
            }
            let mut edited = false;
            for (n, h) in &r.hashes {
                let q = no_links(&dir.join(n))?;
                if !q.is_file() {
                    if n == &r.proxy && crate::mfg_unlock::numbered_entry(dir, &r)?.is_some() {
                        return Ok(crate::mfg_unlock::RENAMED.into());
                    }
                    return Ok("未完成 / 可清理恢复".into());
                }
                if digest(&q)? != *h {
                    if n == r.config_name()
                        || (r.backend == crate::anr::BACKEND && n == "OptiScaler.ini")
                        || (r.backend == crate::mfg_unlock::BACKEND && n == crate::mfg_unlock::CORE)
                        || (r.backend == crate::mfg_unlock::x86::BACKEND
                            && n == crate::mfg_unlock::x86::CORE)
                        || (r.backend == crate::optiscaler_nr::BACKEND
                            && crate::optiscaler_nr::owned_sm86_ini(n, &q)?)
                    {
                        edited = true
                    } else {
                        return Ok("DLL 已调整 / 卸载会识别本项目文件并保留其他 MOD".into());
                    }
                }
            }
            return Ok(format!(
                "已部署 {}{} / {}{}",
                r.backend.to_uppercase(),
                r.upstream_version
                    .as_ref()
                    .or(r.payload_version.as_ref())
                    .map(|v| format!(" @{v}"))
                    .unwrap_or_default(),
                r.selected().join(", "),
                if matches!(
                    r.backend.as_str(),
                    crate::rtxmfg::BACKEND
                        | crate::mfg_unlock::BACKEND
                        | crate::mfg_unlock::x86::BACKEND
                ) && crate::rtxmfg_settings::has_pending(dir)?
                {
                    " / 参数待恢复，请重新应用或卸载"
                } else if edited {
                    " / 配置已修改，可正常卸载"
                } else {
                    ""
                }
            ));
        }
        for name in &PROXIES[5..] {
            if crate::cleanup::known_proxy(&dir.join(name))? {
                return Ok("已有手动补丁或其他 MOD / 卸载会自动识别本项目文件".into());
            }
        }
        if PROXIES[..5]
            .iter()
            .chain(
                [
                    INI,
                    "rtxfg_vk_bridge.dll",
                    ".rtx-fg-script.json",
                    ".rtx-fg-manager.json",
                    ".rtx-fg-v3-legacy.json",
                ]
                .iter(),
            )
            .any(|n| dir.join(n).exists())
        {
            return Ok("已有手动补丁或其他 MOD / 卸载会自动识别本项目文件".into());
        }
        if crate::cleanup::orphaned_components(dir) {
            return Ok("已有手动补丁或其他 MOD / 发现旧版配套文件，请先卸载清理".into());
        }
        if crate::anr::loader_path(dir).try_exists()? {
            if crate::anr::legacy_loader(dir)?.is_some() {
                return Ok(crate::anr::RESIDUE_STATUS.into());
            }
            return Ok("已有手动补丁或其他 MOD / 卸载会自动识别本项目文件".into());
        }
        Ok("未部署".into())
    }
    inner(target).unwrap_or_else(|e| format!("需检查：{e}"))
}
pub fn deploy(exe: &Path, backend: &str, proxies: &[String]) -> Result<String> {
    deploy_with_level(exe, backend, proxies, None)
}
pub fn deploy_with_level(
    exe: &Path,
    backend: &str,
    proxies: &[String],
    level: Option<u8>,
) -> Result<String> {
    let data = package(backend, proxies)?;
    deploy_prepared(
        exe,
        backend,
        proxies,
        level,
        data,
        backend.starts_with("native").then_some("0.2.6"),
    )
}
pub fn deploy_prepared(
    exe: &Path,
    backend: &str,
    proxies: &[String],
    level: Option<u8>,
    data: BTreeMap<String, Vec<u8>>,
    payload_version: Option<&str>,
) -> Result<String> {
    deploy_prepared_context(exe, backend, proxies, level, data, payload_version, None)
}
pub fn deploy_prepared_context(
    exe: &Path,
    backend: &str,
    proxies: &[String],
    level: Option<u8>,
    data: BTreeMap<String, Vec<u8>>,
    payload_version: Option<&str>,
    context: Option<&crate::presets::Context>,
) -> Result<String> {
    deploy_prepared_context_at(
        &DeploymentTarget::for_game(exe),
        backend,
        proxies,
        level,
        data,
        payload_version,
        context,
    )
}
pub fn deploy_prepared_context_at(
    target: &DeploymentTarget,
    backend: &str,
    proxies: &[String],
    level: Option<u8>,
    data: BTreeMap<String, Vec<u8>>,
    payload_version: Option<&str>,
    context: Option<&crate::presets::Context>,
) -> Result<String> {
    deploy_prepared_context_at_with_overrides(
        target,
        backend,
        proxies,
        level,
        data,
        payload_version,
        context,
        None,
        None,
    )
}

/// Explicit overrides contain only fields edited by the user, not the expanded
/// default preset. JSON runtime updates merge them over the latest disk document.
#[allow(clippy::too_many_arguments)]
pub fn deploy_prepared_context_at_with_overrides(
    target: &DeploymentTarget,
    backend: &str,
    proxies: &[String],
    level: Option<u8>,
    data: BTreeMap<String, Vec<u8>>,
    payload_version: Option<&str>,
    context: Option<&crate::presets::Context>,
    explicit_overrides: Option<&crate::presets::Values>,
    upstream_version: Option<&str>,
) -> Result<String> {
    deploy_with_outcome(
        target,
        backend,
        proxies,
        level,
        data,
        payload_version,
        context,
        explicit_overrides,
        upstream_version,
    )
    .map(|outcome| outcome.message)
}

pub struct DeploymentOutcome {
    pub message: String,
    pub patch_written: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn deploy_with_outcome(
    target: &DeploymentTarget,
    backend: &str,
    proxies: &[String],
    level: Option<u8>,
    data: BTreeMap<String, Vec<u8>>,
    payload_version: Option<&str>,
    context: Option<&crate::presets::Context>,
    explicit_overrides: Option<&crate::presets::Values>,
    upstream_version: Option<&str>,
) -> Result<DeploymentOutcome> {
    let message = deploy_prepared_files(
        target,
        backend,
        proxies,
        level,
        data,
        payload_version,
        context,
        explicit_overrides,
        upstream_version,
    )?;
    #[cfg(windows)]
    crate::miles_profile::after_install(target)?;
    Ok(message)
}

#[allow(clippy::too_many_arguments)]
fn deploy_prepared_files(
    target: &DeploymentTarget,
    backend: &str,
    proxies: &[String],
    level: Option<u8>,
    mut data: BTreeMap<String, Vec<u8>>,
    payload_version: Option<&str>,
    context: Option<&crate::presets::Context>,
    explicit_overrides: Option<&crate::presets::Values>,
    upstream_version: Option<&str>,
) -> Result<DeploymentOutcome> {
    let version = upstream_version.or(payload_version);
    let scene = backend == crate::rtxmfg::BACKEND && crate::rtxmfg::scene_feed(version);
    let scene_host = scene
        && proxies == [crate::mfg_plugin::ENTRY]
        && target.mfg_host_entry != crate::mfg_nightly::EXISTING_ONLY;
    let config = if scene {
        let settings = data
            .remove(crate::rtxmfg::CONFIG)
            .context("缺少 MFG 配置")?;
        ensure!(
            data.insert(crate::rtxmfg::MOD_CONFIG.into(), settings)
                .is_none(),
            "MFG 配置重复"
        );
        if !scene_host {
            let template = data
                .remove("OptiScaler.ini")
                .context("缺少 MFG 1.8 配套模板")?;
            ensure!(
                hash(&template) == crate::rtxmfg::host_ini_hash(version),
                "配套模板校验失败"
            );
        }
        crate::rtxmfg::MOD_CONFIG
    } else {
        config_name(backend)
    };
    let nightly = if backend == crate::rtxmfg::BACKEND
        && crate::rtxmfg::single_entry(version)
        && proxies == [crate::mfg_plugin::ENTRY]
    {
        crate::mfg_nightly::take(&mut data, version)?
    } else {
        BTreeMap::new()
    };
    ensure!(
        !scene_host || !nightly.is_empty(),
        "MFG 1.8 的配套文件不完整"
    );
    let private_sl = if nightly.is_empty() || scene {
        None
    } else {
        Some(crate::runtime_files::opti_streamline::Component::take_verified(&mut data)?)
    };
    let mut expected =
        deployment_names_for_version(backend, proxies, upstream_version.or(payload_version))?;
    if backend == crate::encore::BACKEND
        && crate::encore::INTEL_FILES
            .iter()
            .any(|n| data.contains_key(*n))
    {
        ensure!(
            crate::encore::supports_120(upstream_version),
            "此 Encore 版本不支持 Intel 配套组件"
        );
        expected.extend(crate::encore::INTEL_FILES.iter().map(|n| (*n).to_owned()));
    }
    if backend == crate::rtxmfg::BACKEND && crate::mfg_plugin::supported(upstream_version) {
        expected.push(crate::rtxmfg::NOTICES.into());
    }
    if scene {
        expected.push(crate::rtxmfg::INTERPOSER.into());
        crate::rtxmfg::supplement::extend_expected(&data, &mut expected)?;
        if scene_host {
            expected.extend(crate::rtxmfg::scene::PRIVATE[1..].iter().map(|&n| n.into()));
            expected.extend(
                crate::rtxmfg::scene::SR
                    .into_iter()
                    .filter(|name| data.contains_key(*name))
                    .map(String::from),
            );
        }
    }
    if backend == crate::rtxmfg::BACKEND && data.contains_key(crate::mfg_host::PAYLOAD) {
        ensure!(
            upstream_version
                .and_then(|v| semver::Version::parse(v).ok())
                .is_some_and(|v| v >= semver::Version::new(1, 7, 1)),
            "此版本不支持配套 OptiScaler"
        );
        expected.push(crate::mfg_host::PAYLOAD.into());
    }
    ensure!(
        data.keys()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>()
            == expected.into_iter().collect(),
        "部署文件范围无效"
    );
    // A bundled host is only a candidate for explicit ASI mode, never a game proxy.
    let mfg_host = if backend == crate::rtxmfg::BACKEND {
        data.remove(crate::mfg_host::PAYLOAD)
            .filter(|_| target.mfg_host_entry != crate::mfg_nightly::EXISTING_ONLY)
    } else {
        None
    };
    if let Some(v) = payload_version {
        crate::updater::version(v)?;
    }
    let target = if backend == crate::mfg_unlock::x86::BACKEND {
        use crate::mfg_unlock::x86;
        ensure!(
            context.is_some_and(|c| c.scheme == x86::SCHEME && c.profile == x86::PROFILE),
            "MFG Unlock 版本不匹配"
        );
        target.validate_for_scheme(x86::SCHEME)?
    } else {
        target.validate(true)?
    };
    let p = &target.game_exe;
    let dir = &target.directory;
    let _lock = win::game_lock(dir)?;
    assert_target_stopped(&target)?;
    crate::encore_upgrade::recover_locked(&target)?;
    crate::rtxmfg_upgrade::recover_locked(&target)?;
    crate::rtxmfg_settings::recover_locked(&target)?;
    crate::upstream040_upgrade::recover_locked(&target)?;
    let no_overrides = crate::presets::Values::new();
    if backend == crate::encore::BACKEND {
        data.insert(
            config.into(),
            crate::encore::configure_for_version(
                &data[config],
                explicit_overrides.unwrap_or(&no_overrides),
                upstream_version.or(payload_version),
            )?,
        );
    }
    let mfg_overrides = explicit_overrides.unwrap_or(&no_overrides);
    if backend == crate::rtxmfg::BACKEND {
        crate::rtxmfg_settings::preflight(
            &target,
            upstream_version.or(payload_version),
            mfg_overrides,
        )?;
    }
    let mut existing = record(dir)?;
    if backend == crate::mfg_unlock::x86::BACKEND {
        use crate::mfg_unlock::x86;
        x86::preflight(&target, existing.as_ref())?;
        if existing.is_none() {
            for (name, is_core) in [(x86::CONFIG, false), (x86::CORE, true)] {
                let file = data.get_mut(name).context("MFG Unlock 配置不完整")?;
                *file = x86::configure(file, mfg_overrides, is_core)?;
            }
        }
    }
    if backend == crate::mfg_unlock::BACKEND {
        crate::mfg_unlock::preflight(&target, existing.is_none(), proxies)?;
        if existing.is_none() {
            for (name, is_core) in [
                (crate::mfg_unlock::CONFIG, false),
                (crate::mfg_unlock::CORE, true),
            ] {
                let file = data.get_mut(name).context("MFG Unlock 配置不完整")?;
                *file = crate::mfg_unlock::configure_for_version(
                    file,
                    mfg_overrides,
                    is_core,
                    version,
                )?;
            }
            if version.is_some_and(crate::mfg_unlock::supported)
                && crate::scanner::is_steam_miles(p)
            {
                use crate::mfg_unlock::{CONFIG, CORE, miles_core};
                data.insert(CORE.into(), miles_core(&data[CONFIG], &data[CORE])?);
            }
        }
    }
    let legacy_anr_loader = if backend == crate::optiscaler_nr::BACKEND {
        crate::optiscaler_nr::install_residue(
            &target,
            existing.as_ref().is_some_and(|r| r.backend == backend),
        )?
    } else if backend == crate::anr::BACKEND {
        crate::anr::install_residue(
            &target,
            existing.as_ref().is_some_and(|r| r.backend == backend),
        )?
    } else {
        None
    };
    if let Some(record) = &existing {
        target.validate_record(record)?;
        let next_scheme = context.map(|c| c.scheme.as_str());
        let old_scheme = record.scheme_id.as_deref();
        ensure!(
            old_scheme == next_scheme
                || ![old_scheme, next_scheme].contains(&Some(crate::upstream040::PIPO_SCHEME)),
            "请先卸载当前方案，再安装所选方案"
        );
    }
    let delta_cache_ids = if context.is_some_and(|c| c.delta) {
        ensure!(crate::delta::is_game(p), "三角洲专项目标不匹配");
        let id = crate::delta::cache_id(p);
        data.insert(
            config.into(),
            crate::diagnostics::edit_ini(
                &data[config],
                "Compatibility",
                crate::delta::ID_KEY,
                &id,
            )?,
        );
        crate::delta::register_at(&crate::delta::root()?, p, &id)?;
        vec![id]
    } else {
        Vec::new()
    };
    let selected = normalize_proxies(proxies)?;
    let mfg_plugin = backend == crate::rtxmfg::BACKEND && selected == [crate::mfg_plugin::ENTRY];
    let route = if scene {
        crate::rtxmfg::scene::preflight(dir, existing.as_ref())?;
        let route = crate::rtxmfg::scene::Route::detect(&target, version)?;
        if mfg_plugin {
            ensure!(
                !existing
                    .as_ref()
                    .is_some_and(|r| r.config_name() != crate::rtxmfg::MOD_CONFIG),
                "MFG 1.8 更换了配套 OptiScaler，请先卸载原插件再安装"
            );
            ensure!(
                !route.uses_feed() || mfg_host.is_some(),
                "无原生输入时，请选用随 MFG 1.8 提供的 OptiScaler"
            );
            if let Some(host) = &mfg_host {
                route.configure(nightly.get("OptiScaler.ini").context("缺少配套模板")?)?;
                ensure!(!host.is_empty(), "缺少配套 OptiScaler");
            }
        }
        crate::rtxmfg::scene::prepare(&target, route, mfg_plugin, &mut data, existing.as_ref())?;
        Some(route)
    } else {
        None
    };
    let bootstrap_host = mfg_plugin
        && target.mfg_host_entry != crate::mfg_nightly::EXISTING_ONLY
        && existing.is_none()
        && !nightly.is_empty()
        && crate::mfg_plugin::find_host(&target)?.is_none();
    let mut change_menu = false;
    if mfg_plugin {
        ensure!(
            crate::mfg_plugin::supported(upstream_version),
            "此 MFG 版本不支持插件模式"
        );
        if bootstrap_host {
            ensure!(mfg_host.is_some(), "缺少 MFG 配套 OptiScaler 主文件");
            crate::mfg_nightly::preflight(&target)?;
        } else {
            crate::mfg_plugin::validate_host(&target)?;
            if let Some(bytes) = &mfg_host {
                change_menu = crate::mfg_host::preflight(&target, bytes, existing.is_some())?;
            }
        }
    }
    if matches!(backend, crate::rtxmfg::BACKEND | crate::encore::BACKEND) {
        for (proxy, original) in [
            ("binkw64.dll", "binkw64Hooked.dll"),
            ("bink2w64.dll", "bink2w64Hooked.dll"),
        ] {
            if selected.iter().any(|s| s == proxy) {
                let original = no_links(&dir.join(original))?;
                ensure!(
                    original.is_file(),
                    "Bink 入口需要原始 Hooked 文件；请选择其他空闲入口，管理器不会改名或覆盖游戏原文件"
                );
                pe64(&original, true)?;
            }
        }
    }
    if let Some(level) = level {
        ensure!(
            backend != crate::rtxmfg::BACKEND
                && !crate::mfg_unlock::is_backend(backend)
                && backend != crate::transfusion::BACKEND
                && backend != crate::encore::BACKEND,
            "此方案使用独立 JSON 参数协议"
        );
        ensure!(level <= 3, "日志级别无效");
        let bytes =
            crate::diagnostics::edit_ini(&data[config], "Logging", "Level", &level.to_string())?;
        data.insert(config.into(), bytes);
    }
    ensure!(data[config].len() as u64 <= CONFIG_LIMIT, "配置文件过大");
    let root = no_links(&dir.join(OWN))?;
    if backend == crate::encore::BACKEND
        && let Some(old) = existing.as_ref().filter(|r| {
            r.backend == crate::transfusion::BACKEND
                || (r.backend == crate::encore::BACKEND
                    && data.iter().any(|(n, bytes)| {
                        n != crate::encore::CONFIG && r.hashes.get(n) != Some(&hash(bytes))
                    }))
        })
    {
        let new = Record {
            schema: 3,
            backend: backend.into(),
            game_exe: target.record_exe(),
            payload_version: payload_version.map(str::to_owned),
            upstream_version: upstream_version.map(str::to_owned),
            proxy: selected[0].clone(),
            proxies: selected.clone(),
            hashes: data.iter().map(|(n, b)| (n.clone(), hash(b))).collect(),
            cleanup_dirs: BTreeMap::new(),
            scheme_id: context.map(|c| c.scheme.clone()),
            delta_cache_ids: Vec::new(),
            delta_legacy_cache: false,
            cache_pending: false,
            cleanup_pending_reasons: Vec::new(),
        };
        return crate::encore_upgrade::upgrade_locked(&target, old, new, data, explicit_overrides)
            .map(|message| DeploymentOutcome {
                message,
                patch_written: true,
            });
    }
    if backend == crate::rtxmfg::BACKEND
        && let Some(old) = existing.as_ref().filter(|record| {
            record.backend == crate::rtxmfg::BACKEND
                && record.selected() == selected
                && (change_menu
                    || crate::rtxmfg::scene::SR
                        .iter()
                        .any(|n| data.contains_key(*n) && !record.hashes.contains_key(*n))
                    || (crate::rtxmfg::supplement::installed_plan(record).is_none()
                        && crate::rtxmfg::supplement::plan_in(&data).is_some())
                    || selected
                        .iter()
                        .any(|n| record.hashes.get(n) != Some(&hash(&data[n]))))
        })
    {
        ensure!(
            context.is_some_and(|c| c.scheme == crate::rtxmfg_upgrade::SCHEME
                && c.profile == crate::rtxmfg::PROFILE
                && !c.delta),
            "RTX40 MFG 升级方案或参数协议不匹配"
        );
        let new = Record {
            schema: 3,
            backend: backend.into(),
            game_exe: target.record_exe(),
            payload_version: payload_version.map(str::to_owned),
            upstream_version: upstream_version.map(str::to_owned),
            proxy: selected[0].clone(),
            proxies: selected.clone(),
            hashes: data.iter().map(|(n, b)| (n.clone(), hash(b))).collect(),
            cleanup_dirs: BTreeMap::new(),
            scheme_id: context.map(|c| c.scheme.clone()),
            delta_cache_ids: Vec::new(),
            delta_legacy_cache: false,
            cache_pending: false,
            cleanup_pending_reasons: Vec::new(),
        };
        let message = crate::rtxmfg_upgrade::upgrade_locked(
            &target,
            old,
            new,
            data,
            explicit_overrides,
            mfg_host.as_deref().filter(|_| mfg_plugin),
        )?;
        crate::rtxmfg_settings::apply_install_locked(
            &target,
            None,
            mfg_overrides,
            upstream_version,
        )?;
        return Ok(DeploymentOutcome {
            message,
            patch_written: true,
        });
    }
    if let Some(old) = existing.as_ref()
        && ((backend == crate::upstream040::BACKEND
            && (old.backend != backend
                || selected
                    .iter()
                    .any(|n| old.hashes.get(n) != Some(&hash(&data[n])))))
            || (backend == crate::anr::BACKEND
                && old.backend == backend
                && data.iter().any(|(name, bytes)| {
                    name != crate::anr::CONFIG
                        && name != "OptiScaler.ini"
                        && old.hashes.get(name) != Some(&hash(bytes))
                })))
    {
        let new = Record {
            schema: 3,
            backend: backend.into(),
            game_exe: target.record_exe(),
            payload_version: payload_version.map(str::to_owned),
            upstream_version: upstream_version.map(str::to_owned),
            proxy: selected[0].clone(),
            proxies: selected.clone(),
            hashes: data.iter().map(|(n, b)| (n.clone(), hash(b))).collect(),
            cleanup_dirs: BTreeMap::new(),
            scheme_id: context.map(|c| c.scheme.clone()),
            delta_cache_ids: delta_cache_ids.clone(),
            delta_legacy_cache: false,
            cache_pending: false,
            cleanup_pending_reasons: Vec::new(),
        };
        return crate::upstream040_upgrade::upgrade_locked(
            &target,
            old,
            new,
            data,
            explicit_overrides,
        )
        .map(|message| DeploymentOutcome {
            message,
            patch_written: true,
        });
    }
    // Adopt only identical, recognized proxies. This changes no game binary,
    // while allowing an already-tested manual package to retain custom INI text.
    if existing.is_none()
        && backend != crate::encore::BACKEND
        && !scene
        && backend != crate::anr::BACKEND
        && !crate::mfg_unlock::is_backend(backend)
        && backend != crate::optiscaler_nr::BACKEND
        && !mfg_plugin
        && context.is_some()
        && dir.join(config).is_file()
        && selected.iter().all(|name| {
            let path = dir.join(name);
            crate::cleanup::known_proxy(&path).unwrap_or(false)
                && digest(&path).is_ok_and(|h| h == hash(&data[name]))
        })
        && data
            .iter()
            .filter(|(name, _)| name.as_str() != config && !selected.contains(name))
            .all(|(name, bytes)| digest(&dir.join(name)).is_ok_and(|h| h == hash(bytes)))
        && ![
            ".rtx-fg-script.json",
            ".rtx-fg-manager.json",
            ".rtx-fg-v3-legacy.json",
            "rtxfg_vk_bridge.dll",
        ]
        .iter()
        .any(|name| dir.join(name).exists())
    {
        for name in PROXIES
            .iter()
            .filter(|n| !selected.iter().any(|s| s == **n))
        {
            ensure!(
                !crate::cleanup::known_proxy(&no_links(&dir.join(name))?)?,
                "已有其他补丁入口，请先卸载再切换上游方案"
            );
        }
        let ini = no_links(&dir.join(config))?;
        ensure!(ini.metadata()?.len() <= 1024 * 1024, "INI 文件过大");
        let mut hashes: BTreeMap<_, _> = data.iter().map(|(n, b)| (n.clone(), hash(b))).collect();
        hashes.insert(config.into(), digest(&ini)?);
        let r = Record {
            schema: 3,
            backend: backend.into(),
            game_exe: target.record_exe(),
            payload_version: payload_version.map(str::to_owned),
            upstream_version: upstream_version.map(str::to_owned),
            proxy: selected[0].clone(),
            proxies: selected.clone(),
            hashes,
            cleanup_dirs: BTreeMap::new(),
            scheme_id: context.map(|c| c.scheme.clone()),
            delta_cache_ids: delta_cache_ids.clone(),
            delta_legacy_cache: context.is_some_and(|c| c.delta),
            cache_pending: false,
            cleanup_pending_reasons: Vec::new(),
        };
        fs::create_dir_all(&root)?;
        write_new(&root.join(MARKER), &serde_json::to_vec(&r)?)?;
        existing = Some(r);
    }
    if let Some(mut r) = existing {
        if r.backend == backend
            && r.selected() == selected
            && status_at(&target).starts_with("已部署")
        {
            if mfg_plugin && let Some(host) = &mfg_host {
                ensure!(
                    digest(&crate::mfg_plugin::host_file(&target)?)? == hash(host),
                    "当前安装仍使用旧版 OptiScaler 主文件。请先卸载此方案，再重新安装以更新游戏内菜单。"
                );
            }
            ensure!(
                data.iter()
                    .filter(|(name, _)| name.as_str() != config
                        && !(backend == crate::mfg_unlock::BACKEND
                            && name.as_str() == crate::mfg_unlock::CORE)
                        && !(backend == crate::mfg_unlock::x86::BACKEND
                            && name.as_str() == crate::mfg_unlock::x86::CORE)
                        && !(backend == crate::anr::BACKEND && name.as_str() == "OptiScaler.ini"))
                    .all(|(name, bytes)| r.hashes.get(name) == Some(&hash(bytes))),
                "当前安装与内置文件版本不同，请先卸载补丁，再安装新版；已有文件未覆盖"
            );
            {
                let ini = no_links(&dir.join(config))?;
                let current = read_config(&ini)?;
                let updated = if backend == crate::encore::BACKEND {
                    let empty = crate::presets::Values::new();
                    crate::encore::configure_for_version(
                        &current,
                        explicit_overrides.unwrap_or(&empty),
                        r.upstream_version
                            .as_deref()
                            .or(r.payload_version.as_deref()),
                    )?
                } else if backend == crate::optiscaler_nr::BACKEND {
                    crate::presets::configure(
                        &current,
                        crate::optiscaler_nr::PROFILE,
                        explicit_overrides.unwrap_or(&no_overrides),
                    )?
                } else if backend == crate::mfg_unlock::x86::BACKEND {
                    crate::mfg_unlock::x86::configure(&current, mfg_overrides, false)?
                } else if backend == crate::mfg_unlock::BACKEND {
                    crate::mfg_unlock::configure_for_version(
                        &current,
                        mfg_overrides,
                        false,
                        version,
                    )?
                } else if backend == crate::anr::BACKEND {
                    crate::anr::configure(&current, explicit_overrides.unwrap_or(&no_overrides))?
                } else if backend == crate::rtxmfg::BACKEND {
                    if let Some(values) = explicit_overrides.filter(|v| !v.is_empty()) {
                        crate::rtxmfg::configure(&current, values)?
                    } else {
                        current.clone()
                    }
                } else if backend == crate::upstream040::BACKEND {
                    crate::upstream040::migrate_versions(
                        &current,
                        r.upstream_version
                            .as_deref()
                            .or(r.payload_version.as_deref()),
                        upstream_version.or(payload_version),
                        explicit_overrides,
                    )?
                } else {
                    crate::presets::merge_context(&current, &data[config], backend, context)?
                };
                ensure!(updated.len() as u64 <= CONFIG_LIMIT, "配置文件过大");
                if let Some(context) = context {
                    r.scheme_id = Some(context.scheme.clone());
                    if target.is_custom() {
                        r.game_exe = target.record_exe();
                    }
                    for id in &delta_cache_ids {
                        if !r.delta_cache_ids.contains(id) {
                            r.delta_cache_ids.push(id.clone());
                        }
                    }
                    // Persist ownership before replacing the INI, so a crash
                    // cannot orphan runtime files released by the new settings.
                    atomic_json(&root.join(MARKER), &r)?;
                }
                if crate::mfg_unlock::is_backend(backend) {
                    crate::rtxmfg_settings::apply_standalone_locked(
                        &target,
                        &current,
                        &updated,
                        mfg_overrides,
                    )?;
                    return Ok(DeploymentOutcome {
                        message: "参数已应用；下次启动游戏生效。".into(),
                        patch_written: false,
                    });
                }
                if backend == crate::rtxmfg::BACKEND {
                    if let Some((_, component)) = &private_sl {
                        component.install_locked(&target)?;
                    }
                    crate::rtxmfg_settings::apply_install_locked(
                        &target,
                        Some((&current, &updated)),
                        mfg_overrides,
                        upstream_version,
                    )?;
                    return Ok(DeploymentOutcome {
                        message: "参数已应用；下次启动游戏生效。".into(),
                        patch_written: false,
                    });
                }
                crate::silver_palace::sync_locked(&target, &r, Some(&updated), || {
                    if current == updated {
                        return Ok(());
                    }
                    let stage = no_links(
                        &root.join(format!("{}.config-stage", config.replace('/', "__"))),
                    )?;
                    ensure!(!stage.exists(), "存在未完成的配置更新，请先卸载补丁");
                    write_new(&stage, &updated)?;
                    ensure!(read_config(&ini)? == current, "配置已变化，请刷新后重试");
                    assert_target_stopped(&target)?;
                    if let Err(error) = win::replace_existing(&stage, &ini) {
                        let _ = fs::remove_file(&stage);
                        return Err(error.context("配置更新失败，原文件未改变"));
                    }
                    Ok(())
                })?;
                if current != updated {
                    return Ok(DeploymentOutcome {
                        message: "配置已更新；完全退出并重新启动游戏后生效".into(),
                        patch_written: false,
                    });
                }
            }
            return Ok(DeploymentOutcome {
                message: "已部署，无需重复操作".into(),
                patch_written: false,
            });
        }
        bail!("已有部署或未完成操作，请先清理再重新部署")
    }
    if matches!(
        backend,
        crate::mfg_unlock::BACKEND
            | crate::mfg_unlock::x86::BACKEND
            | crate::anr::BACKEND
            | crate::optiscaler_nr::BACKEND
    ) || backend == "upstream_sm86"
        || backend == crate::upstream040::BACKEND
        || backend == crate::rtxmfg::BACKEND
        || backend == crate::transfusion::BACKEND
        || backend == crate::encore::BACKEND
    {
        for name in PROXIES
            .iter()
            .filter(|n| !selected.iter().any(|s| s == **n))
        {
            let path = no_links(&dir.join(name))?;
            ensure!(
                !path.is_file() || !crate::cleanup::known_proxy(&path)?,
                "已有其他补丁入口，请先卸载再切换上游方案"
            );
        }
    }
    let conflicts = if matches!(
        backend,
        crate::mfg_unlock::BACKEND
            | crate::mfg_unlock::x86::BACKEND
            | crate::anr::BACKEND
            | crate::optiscaler_nr::BACKEND
    ) || backend.starts_with("native")
        || backend == "upstream_sm86"
        || backend == crate::upstream040::BACKEND
        || backend == crate::rtxmfg::BACKEND
        || backend == crate::transfusion::BACKEND
        || backend == crate::encore::BACKEND
    {
        data.keys().cloned().collect::<Vec<_>>()
    } else {
        PROXIES[..5]
            .iter()
            .chain([INI].iter())
            .map(|s| (*s).into())
            .collect()
    };
    for name in conflicts.iter().map(String::as_str).chain([
        "rtxfg_vk_bridge.dll",
        ".rtx-fg-script.json",
        ".rtx-fg-manager.json",
        ".rtx-fg-v3-legacy.json",
    ]) {
        let q = no_links(&dir.join(name))?;
        ensure!(
            !q.exists(),
            "已有 {name}，未覆盖；请先清理旧版或移除冲突 MOD"
        );
    }
    for n in ["cache", "logs"] {
        let q = no_links(&root.join(n))?;
        ensure!(
            !q.exists() || q.is_dir(),
            "补丁工作目录中存在同名文件，已保留"
        );
    }
    for n in data.keys() {
        ensure!(
            !no_links(&root.join(stage_name(n)))?.exists(),
            "存在待恢复的临时文件，请先卸载补丁"
        );
    }
    if let Some(hash) = legacy_anr_loader {
        crate::anr::remove_legacy_loader(dir, &hash)?;
    }
    let r = Record {
        schema: 3,
        backend: backend.into(),
        game_exe: target.record_exe(),
        payload_version: payload_version.map(str::to_owned),
        upstream_version: upstream_version.map(str::to_owned),
        proxy: selected[0].clone(),
        proxies: selected,
        hashes: data.iter().map(|(n, b)| (n.clone(), hash(b))).collect(),
        cleanup_dirs: BTreeMap::new(),
        scheme_id: context.map(|c| c.scheme.clone()),
        delta_cache_ids,
        delta_legacy_cache: false,
        cache_pending: false,
        cleanup_pending_reasons: Vec::new(),
    };
    r.validate()?;
    crate::silver_palace::check_install(&target, &r, &data[config])?;
    fs::create_dir_all(&root)?;
    write_new(&root.join(MARKER), &serde_json::to_vec(&r)?)?;
    let mut published = Vec::new();
    let outcome = crate::silver_palace::sync_locked(&target, &r, Some(&data[config]), || {
        if mfg_plugin {
            if bootstrap_host {
                crate::mfg_nightly::install_locked(
                    &target,
                    nightly,
                    mfg_host.as_deref().context("缺少 OptiScaler 主文件")?,
                    route,
                )?;
            } else if let Some(bytes) = &mfg_host {
                crate::mfg_host::install_locked(&target, bytes)?;
            }
            crate::mfg_plugin::enable_for_route_locked(
                &target,
                route,
                data.contains_key(crate::rtxmfg::PLUGIN_INTERPOSER),
            )?;
            if let Some((_, component)) = &private_sl {
                component.install_locked(&target)?;
            }
        }
        fs::create_dir_all(root.join("cache"))?;
        fs::create_dir_all(root.join("logs"))?;
        // Publish entry points last: the game must never see a loadable proxy
        // before its configuration and bundled runtime components are present.
        let entries = r.selected();
        let mut ordered = data.iter().collect::<Vec<_>>();
        ordered.sort_by_key(|(name, _)| {
            if entries.contains(name) {
                2
            } else if backend == crate::mfg_unlock::x86::BACKEND
                && matches!(name.as_str(), "dxgi.dll" | "vulkan-1.dll")
            {
                1
            } else {
                0
            }
        });
        for (n, b) in ordered {
            let stage = root.join(stage_name(n));
            write_new(&stage, b)?;
            let dst = no_links(&dir.join(n))?;
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)?;
                no_links(parent)?;
            }
            win::rename_no_replace(&stage, &dst)?;
            published.push(n.clone());
        }
        if backend == crate::rtxmfg::BACKEND {
            crate::rtxmfg_settings::apply_install_locked(
                &target,
                None,
                mfg_overrides,
                upstream_version,
            )?;
        }
        Ok(())
    });
    if let Err(e) = outcome {
        for n in published.iter().rev() {
            let q = no_links(&dir.join(n))?;
            if q.is_file() && digest(&q)? == r.hashes[n] {
                let _ = fs::remove_file(q);
            }
        }
        if mfg_plugin && let Err(restore) = crate::mfg_plugin::restore_locked(&target) {
            return Err(e.context(format!(
                "部署未完成，OptiScaler 设置待恢复：{restore}；请重试卸载"
            )));
        }
        return Err(e.context("部署未完成；恢复记录已保留，请先卸载补丁"));
    }
    Ok(DeploymentOutcome {
        message: "部署完成；关闭管理器后仍然生效".into(),
        patch_written: true,
    })
}
