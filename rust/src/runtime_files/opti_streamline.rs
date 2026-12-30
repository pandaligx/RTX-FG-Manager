//! OptiScaler's private DLSS-G output uses the same six production binaries
//! as Encore's added-FG package, in a different directory and ownership journal.
use super::*;

pub const KIND: &str = "optiscaler-sl";
pub const VERSION: &str = "2.14.16";
pub(super) const DIRECTORY: &str = "OptiScaler/streamline";

fn package() -> Result<Package> {
    let p = bundled_package("encorefg")?;
    ensure!(p.version == VERSION, "OptiScaler Streamline 版本不匹配");
    Ok(p)
}

pub(crate) fn verify_bundle_members(files: &BTreeMap<String, Vec<u8>>) -> Result<()> {
    #[cfg(windows)]
    let temp = tempfile::tempdir()?;
    for asset in package()?
        .files
        .into_iter()
        .filter(|a| a.name.ends_with(".dll"))
    {
        let bytes = files
            .get(&format!("{DIRECTORY}/{}", asset.name))
            .context("补丁包缺少配套 Streamline 文件")?;
        ensure!(
            bytes.len() as u64 == asset.bytes && core::hash(bytes) == asset.sha256,
            "Streamline 原件校验失败：{}",
            asset.name
        );
        #[cfg(windows)]
        {
            let path = temp.path().join(&asset.name);
            fs::write(&path, bytes)?;
            verify_signer(&asset.name, &path)?;
        }
    }
    Ok(())
}

#[cfg(windows)]
fn verify_signer(name: &str, path: &Path) -> Result<()> {
    let signer = if matches!(name, "nvngx_dlssg.dll" | "nvngx_dlss.dll") {
        "7B7B0B6697AFB438CF6F65A155F00E86676FB186"
    } else {
        "B66776FC8E70C58ED98199E8391264C827AAC534"
    };
    ensure!(
        win::authenticode_thumbprint(path)? == signer,
        "NVIDIA 文件签名不符：{name}"
    );
    Ok(())
}

/// Reuse the published runtime ZIPs, but extract only the two SR members
/// and the model license. No path comes from a share or from an INI.
pub(crate) fn mfg_sr_packages(plan: crate::mfg_nightly::HostPlan) -> Result<Vec<Package>> {
    let mut packages = Vec::new();
    if plan.model {
        packages.push(bundled_package("sr")?);
    }
    if plan.plugin {
        let sl = bundled_package("streamline")?;
        ensure!(sl.version == VERSION, "DLSS 超分辨率插件版本不匹配");
        packages.push(sl);
    }
    Ok(packages)
}

pub(crate) fn append_mfg_sr(
    plan: crate::mfg_nightly::HostPlan,
    files: &mut BTreeMap<String, Vec<u8>>,
    github: bool,
    cancel: &AtomicBool,
    report: &mut dyn FnMut(transfer::Progress),
) -> Result<()> {
    use crate::rtxmfg::scene::SR;
    for p in mfg_sr_packages(plan)? {
        let members = p.files.clone();
        let sources = prepare_package(p, github, cancel, report)?;
        for asset in members {
            let dest = format!("{DIRECTORY}/{}", asset.name);
            if !SR.contains(&dest.as_str()) {
                continue;
            }
            ensure!(!cancel.load(Ordering::Relaxed), "下载已取消");
            let path = sources.get(&asset.name).context("缺少 DLSS 超分辨率组件")?;
            let data = core::read_bounded(path, asset.bytes)?;
            ensure!(
                data.len() as u64 == asset.bytes && core::hash(&data) == asset.sha256,
                "DLSS 超分辨率组件校验失败：{}",
                asset.name
            );
            ensure!(files.insert(dest, data).is_none(), "配套文件重复");
        }
    }
    Ok(())
}

pub(crate) fn verify_mfg_sr(files: &BTreeMap<String, Vec<u8>>) -> Result<()> {
    use crate::rtxmfg::scene::SR;
    let assets = renodx::assets_for(renodx::Route::PrivateWithSr)?;
    #[cfg(windows)]
    let temp = tempfile::tempdir()?;
    for name in SR {
        let Some(data) = files.get(name) else {
            continue;
        };
        let member = name.rsplit('/').next().context("无效组件名称")?;
        let asset = assets.get(member).context("未知 DLSS 超分辨率组件")?;
        ensure!(
            data.len() as u64 == asset.bytes && core::hash(data) == asset.sha256,
            "DLSS 超分辨率组件校验失败：{member}"
        );
        #[cfg(windows)]
        if member.ends_with(".dll") {
            let path = temp.path().join(member);
            fs::write(&path, data)?;
            verify_signer(member, &path)?;
        }
    }
    Ok(())
}

pub fn download_file() -> Result<transfer::DownloadFile> {
    let mut file = package()?.download_file();
    file.name = format!("Streamline {VERSION}");
    Ok(file)
}

/// Reuse the runtime window's ZIP, cache, checksum and selected mirror for a patch install.
pub(crate) fn bundle_files(
    github: bool,
    cancel: &AtomicBool,
    report: &mut impl FnMut(transfer::Progress),
) -> Result<BTreeMap<String, Vec<u8>>> {
    let file = download_file()?;
    let package = package()?;
    let members = package.files.clone();
    let sources = prepare_package(package, github, cancel, &mut |mut p| {
        if p.queue.is_empty() {
            p.item.clone_from(&file.name);
            p.file = Some(file.clone());
            report(p);
        }
    })?;
    let mut files = BTreeMap::new();
    for member in members.iter().filter(|m| m.name.ends_with(".dll")) {
        ensure!(!cancel.load(Ordering::Relaxed), "下载已取消");
        let path = sources
            .get(&member.name)
            .context("配套 Streamline 缓存缺失")?;
        let mut data = Vec::new();
        fs::File::open(core::no_links(path)?)?
            .take(member.bytes + 1)
            .read_to_end(&mut data)?;
        files.insert(format!("{DIRECTORY}/{}", member.name), data);
    }
    verify_bundle_members(&files)?;
    Ok(files)
}

pub(super) fn valid_destination(target: &core::DeploymentTarget, path: &Path) -> bool {
    path.parent()
        .is_some_and(|p| core::key(p) == core::key(&target.directory.join(DIRECTORY)))
        && path.file_name().is_some_and(|n| {
            ENCORE_FG_FILES
                .iter()
                .any(|s| s.ends_with(".dll") && n.eq_ignore_ascii_case(s))
        })
}

pub(super) fn validate_receipt(entries: &[Entry]) -> Result<()> {
    let p = package()?;
    ensure!(
        entries.len() == 6
            && p.files
                .iter()
                .filter(|a| a.name.ends_with(".dll"))
                .all(|a| entries.iter().any(|entry| entry.matches_private_asset(a))),
        "Streamline 原安装记录不匹配"
    );
    Ok(())
}

pub fn installed(target: &core::DeploymentTarget) -> Result<bool> {
    let legacy = core::record(&target.directory)?.filter(|r| {
        r.backend == crate::optiscaler_nr::BACKEND
            && r.hashes
                .keys()
                .any(|k| k.starts_with("OptiScaler/streamline/"))
    });
    if legacy.is_none() && !read(target, KIND)?.is_some_and(|r| r.complete && r.entries.len() == 6)
    {
        return Ok(false);
    }
    if let Some(record) = &legacy {
        target.validate_record(record)?;
    }
    for asset in package()?
        .files
        .into_iter()
        .filter(|a| a.name.ends_with(".dll"))
    {
        let relative = format!("{DIRECTORY}/{}", asset.name);
        if let Some(r) = &legacy {
            ensure!(
                r.hashes.get(&relative) == Some(&asset.sha256),
                "Streamline 原安装记录不匹配"
            );
        }
        ensure!(
            matches(&target.directory.join(relative), &asset.sha256)?,
            "Streamline 文件已变化，请先检查现有安装"
        );
    }
    Ok(true)
}

pub struct Component(BTreeMap<String, PathBuf>);
impl Component {
    /// Extract only the six known private files before validating the patch's own file list.
    pub(crate) fn take_verified(
        files: &mut BTreeMap<String, Vec<u8>>,
    ) -> Result<(tempfile::TempDir, Self)> {
        let dir = tempfile::tempdir()?;
        let mut paths = BTreeMap::new();
        for asset in package()?
            .files
            .into_iter()
            .filter(|f| f.name.ends_with(".dll"))
        {
            let bytes = files
                .remove(&format!("{DIRECTORY}/{}", asset.name))
                .with_context(|| format!("缺少配套 Streamline 文件：{}", asset.name))?;
            ensure!(
                bytes.len() as u64 == asset.bytes && core::hash(&bytes) == asset.sha256,
                "配套 Streamline 文件损坏：{}",
                asset.name
            );
            let path = dir.path().join(&asset.name);
            fs::write(&path, bytes)?;
            #[cfg(windows)]
            verify_signer(&asset.name, &path)?;
            paths.insert(asset.name, path);
        }
        Ok((dir, Self(paths)))
    }

    pub fn prepare(
        github: bool,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(transfer::Progress),
    ) -> Result<Self> {
        let mut sources = prepare_package(package()?, github, cancel, progress)?;
        sources.retain(|name, _| name.ends_with(".dll"));
        ensure!(sources.len() == 6, "Streamline 文件数量不符");
        #[cfg(windows)]
        for (name, path) in &sources {
            verify_signer(name, path)?;
        }
        Ok(Self(sources))
    }

    pub fn install(&self, target: &core::DeploymentTarget) -> Result<()> {
        let t = target.validate(true)?;
        let _lock = win::game_lock(&t.directory)?;
        let r = core::record(&t.directory)?.context("请先安装 OptiScaler")?;
        t.validate_record(&r)?;
        ensure!(
            r.backend == crate::optiscaler_nr::BACKEND && !r.cache_pending,
            "请先安装 OptiScaler"
        );
        self.install_locked(&t)
    }

    pub(crate) fn install_locked(&self, t: &core::DeploymentTarget) -> Result<()> {
        if installed(t)? {
            return Ok(());
        }
        // An externally installed complete set belongs to its owner. Never claim it for removal.
        let members = package()?.files;
        let mut complete = true;
        for asset in members.iter().filter(|a| a.name.ends_with(".dll")) {
            complete &= matches(
                &core::no_links(&t.directory.join(DIRECTORY).join(&asset.name))?,
                &asset.sha256,
            )?;
        }
        // If interrupted after the last copy, the pending journal still owns
        // the set. Resume below to verify each file and commit the record.
        if complete && read(t, KIND)?.is_none() {
            return Ok(());
        }
        let paths = self
            .0
            .keys()
            .map(|n| t.directory.join(DIRECTORY).join(n))
            .collect::<Vec<_>>();
        install_locked_with(t, KIND, &paths, &self.0, |source, dest| {
            let asset = members
                .iter()
                .find(|a| {
                    dest.file_name()
                        .is_some_and(|n| n.eq_ignore_ascii_case(&a.name))
                })
                .context("Streamline 文件名无效")?;
            let parent = core::no_links(dest.parent().context("Streamline 目录无效")?)?;
            fs::create_dir_all(&parent)?;
            let mut stage = tempfile::NamedTempFile::new_in(core::no_links(&parent)?)?;
            std::io::copy(
                &mut fs::File::open(core::no_links(source)?)?.take(asset.bytes + 1),
                &mut stage,
            )?;
            stage.as_file().sync_all()?;
            ensure!(
                matches(stage.path(), &asset.sha256)?,
                "Streamline 暂存文件校验失败"
            );
            stage.persist_noclobber(core::no_links(dest)?)?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verify_each_private_streamline_entry_before_claiming_it() -> Result<()> {
        let mut entries: Vec<_> = package()?
            .files
            .into_iter()
            .filter(|a| a.name.ends_with(".dll"))
            .map(|a| Entry {
                path: a.name,
                original: None,
                previous: Some(a.sha256.clone()),
                installed: a.sha256,
            })
            .collect();
        validate_receipt(&entries)?;
        let original = entries[0].clone();
        entries[0].previous = Some("a".repeat(64));
        assert!(validate_receipt(&entries).is_err());
        entries[0] = original.clone();
        entries[0].original = Some(original.installed.clone());
        assert!(validate_receipt(&entries).is_err());
        entries[0] = original;
        entries[0].installed = entries[1].installed.clone();
        entries[0].previous = None;
        assert!(validate_receipt(&entries).is_err());
        Ok(())
    }

    #[test]
    fn no_missing_piece_no_download_and_the_two_components_are_independent() -> Result<()> {
        for (model, plugin, expected) in [
            (false, false, vec![]),
            (true, false, vec!["sr"]),
            (false, true, vec!["streamline"]),
            (true, true, vec!["sr", "streamline"]),
        ] {
            let plan = crate::mfg_nightly::HostPlan {
                managed: true,
                model,
                plugin,
            };
            let packages = mfg_sr_packages(plan)?;
            assert_eq!(
                packages.iter().map(|p| p.kind.as_str()).collect::<Vec<_>>(),
                expected
            );
        }
        Ok(())
    }
}
