//! Optional, version-matched private SR/RR files. These never replace the
//! game's nvngx libraries and never participate in native runtime discovery.
use super::*;

pub const KIND: &str = "optiscaler-srrr";
pub const VERSION: &str = "0.10.17";

// Each host keeps its reviewed, signed archive even if upstream code was unchanged.
pub fn supported_version(version: &str) -> bool {
    matches!(version, "0.10.11" | "0.10.16" | VERSION)
}
const PRIVATE: &str = "OptiScaler/dlssg_sm86/dlssg_sm86";
const MEMBERS: [(&str, &str); 4] = [
    ("sr", "nvngx_dlss.dll"),
    ("sr", "sr_kernels.dll"),
    ("rr", "nvngx_dlssd.dll"),
    ("rr", "rr_kernels.dll"),
];

fn package(version: &str) -> Result<Package> {
    let raw = match version {
        "0.10.11" => include_str!("../../assets/optiscaler-sr-rr-0.10.11.json"),
        "0.10.16" => include_str!("../../assets/optiscaler-sr-rr-0.10.16.json"),
        VERSION => include_str!("../../assets/optiscaler-sr-rr.json"),
        _ => anyhow::bail!("OptiScaler 扩展版本不匹配"),
    };
    let p: Package = serde_json::from_str(raw)?;
    ensure!(
        p.kind == KIND && p.version == version,
        "OptiScaler 扩展版本不匹配"
    );
    Ok(p)
}

pub fn download_file(version: &str) -> Result<transfer::DownloadFile> {
    Ok(package(version)?.download_file())
}

pub fn supports_model(model: &str) -> bool {
    let upper = model.to_ascii_uppercase();
    let Some((_, suffix)) = upper.split_once("RTX") else {
        return false;
    };
    matches!(
        suffix.trim_start().as_bytes(),
        [b'2' | b'3', b'0', b'5'..=b'9', b'0', ..]
    )
}

fn directory(target: &core::DeploymentTarget, part: &str) -> PathBuf {
    target.directory.join(PRIVATE).join(part)
}
pub(super) fn valid_destination(target: &core::DeploymentTarget, path: &Path) -> bool {
    MEMBERS
        .iter()
        .any(|(part, file)| core::key(path) == core::key(&directory(target, part).join(file)))
}
pub(super) fn mark_created_dirs(t: &core::DeploymentTarget, folder: &Path) -> Result<()> {
    for part in ["sr", "rr"] {
        if !core::no_links(&directory(t, part))?.try_exists()? {
            core::write_new(&folder.join(format!("created-{part}")), b"")?;
        }
    }
    Ok(())
}
pub(super) fn clean_dirs(t: &core::DeploymentTarget, folder: &Path) -> Result<()> {
    for part in ["sr", "rr"] {
        let marker = core::no_links(&folder.join(format!("created-{part}")))?;
        if marker.try_exists()? {
            let dir = core::no_links(&directory(t, part))?;
            if dir.is_dir() && fs::read_dir(&dir)?.next().is_none() {
                fs::remove_dir(dir)?;
            }
            fs::remove_file(marker)?;
        }
    }
    Ok(())
}

pub fn installed(t: &core::DeploymentTarget) -> Result<bool> {
    let Some(record) = read(t, KIND)? else {
        return Ok(false);
    };
    ensure!(
        record.complete && record.entries.len() == MEMBERS.len(),
        "扩展安装未完成，请先卸载补丁"
    );
    for entry in &record.entries {
        ensure!(
            matches(&destination(t, KIND, entry)?, &entry.installed)?,
            "扩展文件已变化，请先检查现有安装"
        );
    }
    Ok(true)
}

pub fn preflight(t: &core::DeploymentTarget, version: &str) -> Result<()> {
    ensure!(
        cfg!(windows) && supported_version(version),
        "OptiScaler 扩展版本不匹配"
    );
    if installed(t)? {
        return Ok(());
    }
    for (part, name) in MEMBERS {
        let dest = core::no_links(&directory(t, part).join(name))?;
        ensure!(!dest.try_exists()?, "已有其他 SR/RR 扩展，保留原文件");
    }
    Ok(())
}

pub struct Component {
    files: BTreeMap<String, PathBuf>,
    version: String,
}
impl Component {
    pub fn prepare(
        version: &str,
        github: bool,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(transfer::Progress),
    ) -> Result<Self> {
        ensure!(cfg!(windows), "SR/RR 扩展仅适用于 Windows");
        let mut sources = prepare_package(package(version)?, github, cancel, progress)?;
        sources.retain(|name, _| MEMBERS.iter().any(|(_, member)| member == name));
        ensure!(sources.len() == MEMBERS.len(), "SR/RR 扩展文件不完整");
        #[cfg(windows)]
        for (name, path) in &sources {
            let publisher = if name.starts_with("nvngx_") {
                "7B7B0B6697AFB438CF6F65A155F00E86676FB186"
            } else {
                crate::updater::PUBLISHER
            };
            ensure!(
                win::authenticode_thumbprint(path)? == publisher,
                "SR/RR 扩展签名不符"
            );
        }
        Ok(Self {
            files: sources,
            version: version.into(),
        })
    }
    pub fn install(&self, target: &core::DeploymentTarget) -> Result<()> {
        let t = target.validate(true)?;
        let _lock = win::game_lock(&t.directory)?;
        let record = core::record(&t.directory)?.context("请先安装 OptiScaler")?;
        t.validate_record(&record)?;
        ensure!(
            record.backend == crate::optiscaler_nr::BACKEND && !record.cache_pending,
            "请先安装 OptiScaler"
        );
        let version = record
            .upstream_version
            .as_deref()
            .or(record.payload_version.as_deref())
            .unwrap_or_default();
        ensure!(version == self.version, "OptiScaler 扩展版本不匹配");
        preflight(&t, version)?;
        if installed(&t)? {
            return Ok(());
        }
        let members = package(version)?.files;
        let paths = MEMBERS.map(|(part, name)| directory(&t, part).join(name));
        install_locked_with(&t, KIND, &paths, &self.files, |source, dest| {
            let asset = members
                .iter()
                .find(|a| {
                    dest.file_name()
                        .is_some_and(|n| n.eq_ignore_ascii_case(&a.name))
                })
                .context("SR/RR 扩展文件不完整")?;
            let parent = core::no_links(dest.parent().context("运行库目录无效")?)?;
            fs::create_dir_all(&parent)?;
            let mut temp = tempfile::NamedTempFile::new_in(core::no_links(&parent)?)?;
            std::io::copy(
                &mut fs::File::open(core::no_links(source)?)?.take(asset.bytes + 1),
                &mut temp,
            )?;
            temp.as_file().sync_all()?;
            ensure!(
                temp.as_file().metadata()?.len() == asset.bytes
                    && matches(temp.path(), &asset.sha256)?,
                "运行库暂存校验失败"
            );
            temp.persist_noclobber(core::no_links(dest)?)?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn allow_only_the_paired_four_private_files() -> Result<()> {
        for v in ["0.10.11", "0.10.16", VERSION] {
            let p = package(v)?;
            assert!(p.urls.iter().all(|url| url.contains(v)));
        }
        assert!(package("0.10.10").is_err());
        let p = package(VERSION)?;
        let names = p
            .files
            .iter()
            .filter(|f| f.name.ends_with(".dll"))
            .map(|f| f.name.as_str())
            .collect::<BTreeSet<_>>();
        assert_eq!(names, MEMBERS.iter().map(|(_, n)| *n).collect());
        assert!(p.urls[0].starts_with("https://gitcode.com/"));
        assert!(p.urls[1].starts_with("https://github.com/"));
        for model in [
            "GeForce RTX 2080 Ti",
            "NVIDIA GeForce RTX 3060 Laptop GPU",
            "rtx3070",
        ] {
            assert!(supports_model(model));
        }
        for model in [
            "GTX 1660",
            "Radeon RX 7800",
            "RTX 5090",
            "RTX 4000",
            "RTX A3000",
        ] {
            assert!(!supports_model(model));
        }
        Ok(())
    }
}
