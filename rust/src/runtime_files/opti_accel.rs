//! Optional, version-matched private SR/RR files. These never replace the
//! game's nvngx libraries and never participate in native runtime discovery.
use super::*;

pub const KIND: &str = "optiscaler-srrr";
pub const VERSION: &str = "0.10.19";
const HOSTS: [&str; 4] = ["0.10.11", "0.10.16", "0.10.17", VERSION];

// Each host keeps its reviewed, signed archive even if upstream code was unchanged.
pub fn supported_version(version: &str) -> bool {
    HOSTS.contains(&version)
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
        "0.10.17" => include_str!("../../assets/optiscaler-sr-rr-0.10.17.json"),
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
    let Some((prefix, suffix)) = upper.split_once("RTX") else {
        return false;
    };
    let digits = suffix
        .trim_start()
        .split(|c: char| !c.is_ascii_digit())
        .next();
    !prefix.ends_with(|c: char| c.is_ascii_alphanumeric())
        && matches!(
            digits,
            Some("2050" | "2060" | "2070" | "2080" | "3050" | "3060" | "3070" | "3080" | "3090")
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
    Ok(installed_version(t)?.is_some())
}

fn valid_members(t: &core::DeploymentTarget, entries: &[Entry], version: &str) -> Result<bool> {
    let assets = package(version)?.files;
    // The two NVIDIA libraries can be identical between releases. Validate
    // the two kernels independently and bind each hash to its own path.
    Ok(entries.len() == MEMBERS.len()
        && MEMBERS.iter().all(|(part, name)| {
            let path = core::key(&directory(t, part).join(name));
            entries.iter().any(|e| {
                core::key(Path::new(&e.path)) == path
                    && assets
                        .iter()
                        .any(|a| a.name == *name && e.matches_private_asset(a))
            })
        }))
}

pub(super) fn validate_receipt(t: &core::DeploymentTarget, entries: &[Entry]) -> Result<()> {
    for version in HOSTS.iter().rev() {
        if valid_members(t, entries, version)? {
            return Ok(());
        }
    }
    anyhow::bail!("OptiScaler 扩展版本不匹配")
}

pub(crate) fn installed_version(t: &core::DeploymentTarget) -> Result<Option<String>> {
    let Some(record) = read(t, KIND)? else {
        return Ok(None);
    };
    ensure!(
        record.complete && record.entries.len() == MEMBERS.len(),
        "扩展安装未完成，请先卸载补丁"
    );
    let host = core::record(&t.directory)?.context("请先安装 OptiScaler")?;
    t.validate_record(&host)?;
    let version = host
        .upstream_version
        .or(host.payload_version)
        .unwrap_or_default();
    ensure!(
        host.backend == crate::optiscaler_nr::BACKEND
            && !host.cache_pending
            && valid_members(t, &record.entries, &version)?,
        "OptiScaler 扩展版本不匹配"
    );
    for entry in &record.entries {
        ensure!(
            matches(&destination(t, KIND, entry)?, &entry.installed)?,
            "扩展文件已变化，请先检查现有安装"
        );
    }
    Ok(Some(version))
}

pub fn preflight(t: &core::DeploymentTarget, version: &str) -> Result<()> {
    ensure!(
        cfg!(windows) && supported_version(version),
        "OptiScaler 扩展版本不匹配"
    );
    if let Some(host) = installed_version(t)? {
        ensure!(host == version, "OptiScaler 扩展版本不匹配");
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
    fn require_all_four_private_assets_for_the_actual_host() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let t = core::DeploymentTarget::for_game(&tmp.path().join("Game.exe"));
        let make = |v| -> Result<Vec<Entry>> {
            let files = package(v)?.files;
            Ok(MEMBERS
                .iter()
                .map(|(part, name)| Entry {
                    path: directory(&t, part)
                        .join(name)
                        .to_string_lossy()
                        .into_owned(),
                    installed: files
                        .iter()
                        .find(|f| f.name == *name)
                        .unwrap()
                        .sha256
                        .clone(),
                    original: None,
                    previous: None,
                })
                .collect())
        };
        let current = make(VERSION)?;
        assert!(valid_members(&t, &current, VERSION)?);
        validate_receipt(&t, &current)?;
        assert!(validate_receipt(&t, &current[..3]).is_err());
        assert!(!valid_members(&t, &current[..3], VERSION)?);
        // Both latest releases intentionally use the same signed kernels.
        assert!(valid_members(&t, &make("0.10.17")?, VERSION)?);
        for v in ["0.10.11", "0.10.16"] {
            let older = make(v)?;
            validate_receipt(&t, &older)?;
            assert!(valid_members(&t, &older, v)?);
            for index in [1, 3] {
                let mut mixed = make(VERSION)?;
                mixed[index] = older[index].clone();
                assert!(!valid_members(&t, &mixed, VERSION)?);
                assert!(validate_receipt(&t, &mixed).is_err());
            }
        }
        let mut wrong = current;
        wrong[1].installed = wrong[3].installed.clone();
        assert!(!valid_members(&t, &wrong, VERSION)?);
        let mut foreign = make(VERSION)?;
        foreign[0].original = Some(foreign[0].installed.clone());
        assert!(!valid_members(&t, &foreign, VERSION)?);
        Ok(())
    }
    #[test]
    fn allow_only_the_paired_four_private_files() -> Result<()> {
        for v in ["0.10.11", "0.10.16", "0.10.17", VERSION] {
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
            "NVIDIA GeForce RTX 4060 Ti",
            "NVIDIA GeForce RTX 4090 Laptop GPU",
            "RTX 5060",
            "RTX 5090",
            "RTX 4000",
            "RTX A3000",
            "RTX 20500",
            "NOTRTX 3060",
            "RTX 2090",
        ] {
            assert!(!supports_model(model));
        }
        Ok(())
    }
}
