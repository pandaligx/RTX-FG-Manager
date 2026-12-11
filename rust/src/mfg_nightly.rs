//! Companion files for the MFG ASI in a game without an existing OptiScaler host.
use crate::{cloud, core, diagnostics, mfg_host};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::Path,
    sync::OnceLock,
};

pub const JOURNAL: &str = "mfg-nightly-install.json";
const CONFIG: &str = "OptiScaler.ini";
const HOST: &str = "dxgi.dll";

pub fn package() -> &'static cloud::Package {
    static PACKAGE: OnceLock<cloud::Package> = OnceLock::new();
    PACKAGE.get_or_init(|| {
        serde_json::from_str(include_str!("../assets/mfg-optiscaler-nightly.json"))
            .expect("reviewed nightly manifest")
    })
}

pub(crate) fn matches(scheme: &str, version: Option<&str>, entry: &str) -> bool {
    scheme == package().scheme_id && entry == crate::mfg_plugin::ENTRY && version == Some("1.7.3")
}

pub(crate) fn take(files: &mut BTreeMap<String, Vec<u8>>) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut out = BTreeMap::new();
    for file in &package().files {
        if let Some(bytes) = files.remove(&file.name) {
            ensure!(
                bytes.len() as u64 == file.bytes && core::hash(&bytes) == file.sha256,
                "OptiScaler nightly 文件校验失败：{}",
                file.name
            );
            out.insert(file.name.clone(), bytes);
        }
    }
    ensure!(
        out.is_empty() || out.len() == package().files.len(),
        "OptiScaler nightly 配套文件不完整"
    );
    Ok(out)
}

pub(crate) fn preflight(target: &core::DeploymentTarget) -> Result<()> {
    let dir = &target.directory;
    ensure!(
        target.game_exe.parent() == Some(dir.as_path()),
        "请在游戏主程序目录安装 OptiScaler"
    );
    for name in [
        "OptiScaler",
        CONFIG,
        HOST,
        "OptiScaler.asi",
        mfg_host::PAYLOAD,
        "OptiScaler.log",
    ] {
        ensure!(
            !core::no_links(&dir.join(name))?.try_exists()?,
            "游戏已有 {name}，请先确认现有 OptiScaler 安装"
        );
    }
    for name in crate::mfg_plugin::host_names() {
        let path = core::no_links(&dir.join(name))?;
        ensure!(
            !path.is_file()
                || !crate::win::file_version(&path)
                    .is_ok_and(|(_, product)| product.eq_ignore_ascii_case("OptiScaler")),
            "游戏已有 OptiScaler 入口：{name}"
        );
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    schema: u8,
    exe: String,
    files: BTreeMap<String, String>,
    #[serde(default)]
    prior_rotated_logs: Option<BTreeSet<String>>,
}

fn rotated_log_names(dir: &Path) -> Result<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    for entry in fs::read_dir(dir)? {
        let name = entry?.file_name();
        if let Some(name) = name
            .to_str()
            .filter(|n| crate::optiscaler_nr::rotated_log(n))
        {
            names.insert(name.to_owned());
        }
    }
    Ok(names)
}

pub(crate) fn install_locked(
    target: &core::DeploymentTarget,
    mut files: BTreeMap<String, Vec<u8>>,
    host: &[u8],
) -> Result<()> {
    preflight(target)?;
    let config = diagnostics::edit_ini(
        files.get(CONFIG).context("缺少 OptiScaler.ini")?,
        "FrameGen",
        "FGOutput",
        "DLSSG",
    )?;
    files.insert(CONFIG.into(), config);
    files.insert(HOST.into(), host.to_vec());
    let dir = &target.directory;
    let journal = dir.join(core::OWN).join(JOURNAL);
    let record = Receipt {
        schema: 1,
        exe: target.game_exe.to_string_lossy().into_owned(),
        prior_rotated_logs: Some(rotated_log_names(dir)?),
        files: files
            .iter()
            .map(|(k, v)| (k.clone(), core::hash(v)))
            .collect(),
    };
    core::write_new(&journal, &serde_json::to_vec(&record)?)?;
    for name in files
        .keys()
        .filter(|n| n.as_str() != HOST)
        .map(String::as_str)
        .chain([HOST])
    {
        let dst = core::no_links(&dir.join(name))?;
        let parent = dst.parent().context("无效 OptiScaler 目录")?;
        fs::create_dir_all(parent)?;
        core::no_links(parent)?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        tmp.write_all(&files[name])?;
        tmp.as_file().sync_all()?;
        tmp.persist_noclobber(dst)?;
    }
    Ok(())
}

pub(crate) fn restore_locked(target: &core::DeploymentTarget) -> Result<()> {
    let dir = &target.directory;
    let journal = core::no_links(&dir.join(core::OWN).join(JOURNAL))?;
    if !journal.try_exists()? {
        return Ok(());
    }
    let r: Receipt = serde_json::from_value(core::read_json(&journal, 16384)?)?;
    ensure!(
        r.schema == 1
            && r.exe == target.game_exe.to_string_lossy()
            && r.files.len() == package().files.len() + 1
            && r.files.contains_key(HOST)
            && r.files.iter().all(|(n, h)| core::valid_hash(h)
                && (n == HOST
                    || package()
                        .files
                        .iter()
                        .any(|f| f.name == *n && (n == CONFIG || f.sha256 == *h)))),
        "OptiScaler nightly 安装记录无效"
    );
    for (name, hash) in &r.files {
        let path = core::no_links(&dir.join(name))?;
        if path.try_exists()? && path.is_file() && core::digest(&path)? == *hash {
            fs::remove_file(path)?;
        }
    }
    let mut logs = BTreeSet::from([String::from("OptiScaler.log")]);
    if let Some(prior) = &r.prior_rotated_logs {
        logs.extend(rotated_log_names(dir)?.difference(prior).cloned());
    }
    for name in logs {
        let path = core::no_links(&dir.join(name))?;
        if path.is_file() && crate::optiscaler_nr::generated_opti_log(&path)? {
            fs::remove_file(path)?;
        }
    }
    for name in [
        "OptiScaler/D3D12_OptiScaler",
        "OptiScaler/plugins",
        "OptiScaler",
    ] {
        let path = core::no_links(&dir.join(Path::new(name)))?;
        if path.is_dir() && fs::read_dir(&path)?.next().is_none() {
            fs::remove_dir(path)?;
        }
    }
    fs::remove_file(journal)?;
    Ok(())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::{cleanup, mfg_plugin, presets, rtxmfg};

    #[test]
    #[ignore = "uses staged signed MFG and verified nightly archives"]
    fn signed_plugin_installs_and_restores_clean_and_existing_hosts() -> Result<()> {
        let catalog = cloud::bundled();
        let pkg = catalog.selected(&package().scheme_id);
        let mfg = fs::read(std::env::var("RTXFG_TEST_MFG_ZIP")?)?;
        let nightly = fs::read(std::env::var("RTXFG_TEST_NIGHTLY_ZIP")?)?;
        for existing in [false, true] {
            let sandbox = tempfile::tempdir()?;
            let dir = sandbox.path();
            let exe = dir.join("MfgHostFixture.exe");
            fs::copy(std::env::current_exe()?, &exe)?;
            let target = core::DeploymentTarget::for_game(&exe);
            let context = presets::Context::new(
                &pkg.scheme_id,
                &catalog.scheme_policies[&pkg.scheme_id],
                &exe,
            );
            let mut files = cloud::unpack(pkg, &mfg)?;
            let original = files[mfg_host::PAYLOAD].clone();
            let ini = b"[Plugins]\r\nLoadAsiPlugins=false\r\n[FrameGen]\r\nFGOutput=XeFG\r\n";
            let old_log = dir.join("OptiScaler_1.log");
            fs::write(&old_log, b"OptiScaler working as dxgi")?;
            if existing {
                fs::write(dir.join("winmm.dll"), &original)?;
                fs::write(dir.join(CONFIG), ini)?;
            }
            let plugin = files.remove(&pkg.proxy).context("missing MFG")?;
            files.insert(mfg_plugin::ENTRY.into(), plugin);
            files.extend(cloud::unpack(package(), &nightly)?);
            core::deploy_prepared_context_at_with_overrides(
                &target,
                rtxmfg::BACKEND,
                &[mfg_plugin::ENTRY.into()],
                None,
                files,
                Some("1.7.3"),
                Some(&context),
                None,
                Some("1.7.3"),
            )?;
            let installed = fs::read(dir.join(CONFIG))?;
            let (config, _) = diagnostics::decode_ini(&installed)?;
            assert_eq!(
                diagnostics::ini_value(&config, "Plugins", "LoadAsiPlugins")?.as_deref(),
                Some("true")
            );
            assert_eq!(
                diagnostics::ini_value(&config, "FrameGen", "FGOutput")?.as_deref(),
                Some(if existing { "XeFG" } else { "DLSSG" })
            );
            assert_eq!(dir.join(HOST).exists(), !existing);
            let other = dir.join("OptiScaler/plugins/my-other-file.txt");
            fs::write(&other, b"preserve")?;
            let game_log = dir.join("OptiScaler.log");
            let rotated = dir.join("OptiScaler_2.log");
            for path in [&game_log, &rotated] {
                fs::write(path, b"[info] OptiScaler v10.0.0-pre1")?;
            }
            assert!(cleanup::clean_outcome_at(&target)?.complete);
            assert!(old_log.exists());
            assert_eq!(game_log.exists(), existing);
            assert_eq!(rotated.exists(), existing);
            assert_eq!(fs::read(other)?, b"preserve");
            assert!(!dir.join(HOST).exists());
            assert!(!dir.join(mfg_plugin::ENTRY).exists());
            if existing {
                assert_eq!(fs::read(dir.join("winmm.dll"))?, original);
                assert_eq!(fs::read(dir.join(CONFIG))?, ini);
            } else {
                assert!(!dir.join(CONFIG).exists());
                assert!(!dir.join("OptiScaler/libxess_fg.dll").exists());
            }
        }
        Ok(())
    }
}
