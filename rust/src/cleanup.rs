//! Deletion ownership only. No hash catalog is consulted to permit deployment.
use crate::{
    assets,
    core::{self, INI, MARKER, OWN, PROXIES, Record},
    win,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
    sync::OnceLock,
};
pub const HELPER: &str = "rtxfg_vk_bridge.dll";
pub const VK_LOGS: [&str; 2] = ["rtxfg-vulkan-bridge.log", "rtxfg-vulkan-diag.jsonl"];
const DEFAULT_DIRS: [(&str, &str); 8] = [
    (".rtx-fg-v3/cache", "cache"),
    (".rtx-fg-v3/logs", "logs"),
    ("dlssg_sm75_cache_r2", "cache"),
    ("dlssg_sm75_logs_r2", "logs"),
    ("dlssg_sm75_cache", "cache"),
    ("dlssg_sm75_logs", "logs"),
    ("dlssg_sm86/logs", "logs"),
    ("dlssg_sm86/cache", "cache"),
];
fn catalog() -> &'static Value {
    static DATA: OnceLock<Value> = OnceLock::new();
    DATA.get_or_init(|| {
        serde_json::from_str(include_str!("../../app/assets/cleanup-catalog.json")).unwrap()
    })
}
fn listed(group: &str, hash: &str) -> bool {
    catalog()[group]
        .as_array()
        .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(hash)))
}
pub fn image_digest(data: &[u8]) -> Option<String> {
    fn word(b: &[u8], i: usize) -> Option<usize> {
        Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?) as usize)
    }
    fn dword(b: &[u8], i: usize) -> Option<usize> {
        Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?) as usize)
    }
    if data.get(..2)? != b"MZ" {
        return None;
    }
    let pe = dword(data, 60)?;
    let opt = pe.checked_add(24)?;
    if data.get(pe..pe + 4)? != b"PE\0\0"
        || word(data, pe + 4)? != 0x8664
        || word(data, pe + 22)? & 0x2000 == 0
        || word(data, opt)? != 0x20b
    {
        return None;
    }
    let size = word(data, pe + 20)?;
    if size < 152 || opt.checked_add(size)? > data.len() {
        return None;
    }
    let cert = opt + 144;
    let start = dword(data, cert)?;
    let length = dword(data, cert + 4)?;
    let sections = word(data, pe + 6)?;
    let mut end = opt
        .checked_add(size)?
        .checked_add(40usize.checked_mul(sections)?)?;
    for i in 0..sections {
        let offset = opt + size + 40 * i;
        end = end.max(dword(data, offset + 20)?.checked_add(dword(data, offset + 16)?)?);
    }
    if end > data.len()
        || ((start != 0 || length != 0)
            && (start < end
                || start % 8 != 0
                || length < 8
                || start.checked_add(length)? > data.len()))
    {
        return None;
    }
    let mut bytes = data.to_vec();
    bytes.get_mut(opt + 64..opt + 68)?.fill(0);
    bytes.get_mut(cert..cert + 8)?.fill(0);
    if length > 0 {
        bytes.drain(start..start + length);
    }
    Some(core::hash(&bytes))
}
pub fn identity(path: &Path) -> Result<(String, Option<String>)> {
    core::no_links(path)?;
    ensure!(
        path.is_file() && path.metadata()?.len() <= 128 * 1024 * 1024,
        "文件类型或大小异常"
    );
    let mut data = Vec::new();
    fs::File::open(path)?
        .take(128 * 1024 * 1024 + 1)
        .read_to_end(&mut data)?;
    ensure!(data.len() <= 128 * 1024 * 1024, "文件类型或大小异常");
    Ok((core::hash(&data), image_digest(&data)))
}
// Legacy image lists predate the per-release catalog. The digest of the
// actual entry, never a companion host or an INI name, identifies its family.
fn bundled_entry(sha: &str) -> Option<&'static crate::cloud::Package> {
    static ENTRIES: OnceLock<BTreeMap<String, crate::cloud::Package>> = OnceLock::new();
    ENTRIES
        .get_or_init(|| {
            let bundled = crate::cloud::bundled();
            bundled
                .packages
                .iter()
                .chain(bundled.history.values().flatten().flat_map(|g| g.iter()))
                .filter(|p| {
                    !p.component
                        && match p.scheme_id.as_str() {
                            crate::rtxmfg_upgrade::SCHEME
                            | crate::recommendation_presets::MFG_161_COMPAT => {
                                p.proxy == "version.dll"
                            }
                            crate::anr::SCHEME | crate::encore::SCHEME => true,
                            _ => false,
                        }
                })
                .filter_map(|p| {
                    let entry = p.files.iter().find(|f| f.name == p.proxy)?;
                    Some((entry.sha256.clone(), p.clone()))
                })
                .collect()
        })
        .get(sha)
}
fn mfg_revision(sha: &str) -> Option<&'static str> {
    bundled_entry(sha)
        .filter(|p| {
            matches!(
                p.scheme_id.as_str(),
                crate::rtxmfg_upgrade::SCHEME | crate::recommendation_presets::MFG_161_COMPAT
            )
        })
        .map(crate::cloud::Package::release)
}
pub fn known_proxy(path: &Path) -> Result<bool> {
    if !path.is_file() || path.metadata()?.len() > 128 * 1024 * 1024 {
        return Ok(false);
    }
    let (a, b) = identity(path)?;
    let recognized = core::LEGACY.iter().any(|(h, _)| *h == a)
        || listed("proxy_sha256", &a)
        || mfg_revision(&a).is_some()
        || b.as_ref().is_some_and(|h| listed("proxy_image_sha256", h))
        || assets::EMBEDDED
            .iter()
            .any(|r| r.name.ends_with(".dll") && r.sha256 == a)
        || b.is_some_and(|h| {
            bundled_images().contains(&h)
                || crate::cloud::known_image(&h)
                || crate::delta::known_image(&h)
        });
    // A paired OptiScaler host can also have been installed independently
    // under a proxy name. Only a deployment receipt establishes ownership.
    Ok(recognized
        && !win::file_version(path)
            .is_ok_and(|(_, internal)| internal.eq_ignore_ascii_case("OptiScaler")))
}
fn bundled_images() -> &'static BTreeSet<String> {
    static IMAGES: OnceLock<BTreeSet<String>> = OnceLock::new();
    IMAGES.get_or_init(|| {
        assets::EMBEDDED
            .iter()
            .filter(|r| r.name.ends_with(".dll"))
            .filter_map(|r| {
                assets::bytes(r.name)
                    .ok()
                    .and_then(|bytes| image_digest(&bytes))
            })
            .collect()
    })
}
fn known_helper(path: &Path) -> Result<bool> {
    if !path.is_file() || path.metadata()?.len() > 128 * 1024 * 1024 {
        return Ok(false);
    }
    let (_, b) = identity(path)?;
    Ok(b.is_some_and(|h| listed("vulkan_helper_image_sha256", &h)))
}
pub fn parse_ini(text: &str) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut result: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut section = String::new();
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if line.starts_with([';', '#']) || line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            let Ok(Some(name)) = crate::diagnostics::section_name(line) else {
                section.clear();
                continue;
            };
            section = name.to_string();
            result.entry(section.clone()).or_default();
        } else if !section.is_empty()
            && let Some((k, v)) = line.split_once('=').or_else(|| line.split_once(':'))
        {
            result
                .entry(section.clone())
                .or_default()
                .insert(k.trim().into(), v.trim().into());
        }
    }
    result
}
pub fn relative_dir(directory: &Path, value: &str) -> Result<Option<PathBuf>> {
    let value = value.trim();
    if value.is_empty() || value.contains('%') || value.starts_with("\\\\") {
        return Ok(None);
    }
    let p = Path::new(value);
    if p.components().any(|c| c == Component::ParentDir) {
        return Ok(None);
    }
    let target = if p.is_absolute() {
        if value.get(2..).unwrap_or_default().contains(':') || !core::within(p, directory) {
            return Ok(None);
        }
        p.to_path_buf()
    } else {
        if p.has_root() || value.contains(':') || p.components().count() > 20 {
            return Ok(None);
        }
        directory.join(p)
    };
    for q in target.ancestors() {
        if core::key(q) == core::key(directory) {
            break;
        }
        if q.join(OWN).join(MARKER).exists() {
            return Ok(None);
        }
    }
    Ok(Some(core::no_links(&target)?))
}
fn merge(roots: &mut BTreeMap<PathBuf, String>, p: PathBuf, kind: &str) {
    let v = roots.entry(p).or_insert_with(|| kind.into());
    if v != kind {
        *v = "both".into();
    }
}
fn generated_dirs(dir: &Path, ini: &Path) -> Result<BTreeMap<PathBuf, String>> {
    let mut roots: BTreeMap<_, _> = DEFAULT_DIRS
        .iter()
        .map(|(p, k)| (dir.join(p), (*k).to_owned()))
        .collect();
    if ini.is_file()
        && ini.metadata()?.len() <= 1024 * 1024
        && let Ok(bytes) = fs::read(ini)
        && let Ok((s, _)) = crate::diagnostics::decode_ini(&bytes)
    {
        let c = parse_ini(&s);
        for (section, key, kind) in [
            ("Logging", "Directory", "logs"),
            ("Runtime", "CacheDirectory", "cache"),
        ] {
            if let Some(value) = c
                .iter()
                .find(|(s, _)| s.eq_ignore_ascii_case(section))
                .map(|(_, values)| values)
                .and_then(|s| s.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)))
                .map(|(_, v)| v)
                && let Some(p) = relative_dir(dir, value)?
            {
                merge(&mut roots, p, kind);
            }
        }
    }
    Ok(roots)
}
fn legacy_identity(journal: &Path) -> Result<Option<String>> {
    core::no_links(journal)?;
    if !journal.exists() {
        return Ok(None);
    }
    let state = core::read_json(journal, 500)?;
    let dll = state["dll"].as_str().unwrap_or_default();
    ensure!(
        state["schema"] == 1 && core::LEGACY.iter().any(|(h, _)| *h == dll),
        "旧版清理记录不匹配"
    );
    Ok(Some(dll.into()))
}
/// Only private paths from our directory bundles are eligible. This is cleanup
/// recognition, never a whitelist for installing a newly signed proxy.
pub fn private_components(record: &Record) -> &'static [&'static str] {
    match record.backend.as_str() {
        crate::rtxmfg::BACKEND if record.config_name() == crate::rtxmfg::MOD_CONFIG => {
            &crate::rtxmfg::scene::ALL_PRIVATE
        }
        crate::optiscaler_nr::BACKEND => crate::optiscaler_nr::components(),
        crate::mfg_unlock::BACKEND => &[crate::mfg_unlock::NOTICES],
        crate::anr::BACKEND => crate::anr::components(
            record
                .upstream_version
                .as_deref()
                .or(record.payload_version.as_deref()),
        ),
        crate::upstream040::BACKEND => crate::upstream040::components(
            record
                .upstream_version
                .as_deref()
                .or(record.payload_version.as_deref()),
        ),
        crate::encore::BACKEND => &crate::encore::INTEL_FILES,
        _ => &[],
    }
}
pub fn known_component(path: &Path, name: &str) -> Result<bool> {
    let path = core::no_links(path)?;
    if !path.is_file() || path.metadata()?.len() > 128 * 1024 * 1024 {
        return Ok(false);
    }
    let catalog: Value = serde_json::from_str(include_str!("../assets/component-cleanup.json"))?;
    let Some(expected) = catalog.get(name) else {
        return Ok(false);
    };
    let (sha, image) = identity(&path)?;
    Ok(expected["sha256"]
        .as_array()
        .is_some_and(|a| a.iter().any(|h| h.as_str() == Some(&sha)))
        || image.is_some_and(|image| {
            expected["image_sha256"]
                .as_array()
                .is_some_and(|a| a.iter().any(|h| h.as_str() == Some(&image)))
        }))
}
pub fn orphaned_components(dir: &Path) -> bool {
    crate::upstream040::COMPONENTS_043
        .iter()
        .any(|name| known_component(&dir.join(name), name).unwrap_or(false))
}
fn manual_record(exe: &Path, dir: &Path, legacy: Option<String>) -> Result<Option<Record>> {
    let mut hashes = BTreeMap::new();
    let mut delta_runtime = false;
    for name in PROXIES {
        let p = core::no_links(&dir.join(name))?;
        if p.is_file() && known_proxy(&p)? {
            hashes.insert(name.into(), core::digest(&p)?);
            delta_runtime |= crate::delta::is_game(exe)
                && identity(&p)?
                    .1
                    .is_some_and(|h| crate::delta::known_image(&h));
        }
    }
    let helper = core::no_links(&dir.join(HELPER))?;
    let upstream_components = orphaned_components(dir);
    if hashes.is_empty()
        && legacy.is_none()
        && !upstream_components
        && !(helper.is_file() && known_helper(&helper)?)
    {
        return Ok(None);
    }
    if hashes.is_empty() {
        hashes.insert(
            "version.dll".into(),
            legacy.unwrap_or_else(|| core::hash(b"")),
        );
    }
    let selected = core::normalize_proxies(&hashes.keys().cloned().collect::<Vec<_>>())?;
    let package = hashes.values().find_map(|h| bundled_entry(h));
    let mfg = hashes.values().find_map(|h| mfg_revision(h));
    let anr = package.is_some_and(|p| p.scheme_id == crate::anr::SCHEME);
    if let Some(pkg) = package {
        ensure!(
            hashes
                .values()
                .all(|h| bundled_entry(h)
                    .is_some_and(|other| other.scheme_id == pkg.scheme_id
                        && other.release() == pkg.release()))
                && (!(anr || mfg.is_some() && crate::rtxmfg::single_entry(mfg))
                    || hashes.len() == 1),
            "发现多个补丁入口，请先确认游戏目录中的文件。"
        );
    }
    let rtxmfg = mfg.is_some()
        || hashes.keys().any(|name| {
            identity(&dir.join(name))
                .ok()
                .and_then(|i| i.1)
                .is_some_and(|h| listed("rtxmfg_images", &h))
        });
    let transfusion = hashes.keys().any(|name| {
        identity(&dir.join(name))
            .ok()
            .and_then(|i| i.1)
            .is_some_and(|h| listed("transfusion_images", &h))
    });
    let encore = package.is_some_and(|p| p.scheme_id == crate::encore::SCHEME)
        || hashes.keys().any(|name| {
            identity(&dir.join(name))
                .ok()
                .and_then(|i| i.1)
                .is_some_and(|h| listed("encore_images", &h))
        });
    let config = if anr {
        crate::anr::CONFIG
    } else if encore {
        crate::encore::CONFIG
    } else if rtxmfg {
        crate::rtxmfg::config_for(mfg)
    } else if transfusion {
        crate::transfusion::CONFIG
    } else {
        INI
    };
    let ini = core::no_links(&dir.join(config))?;
    hashes.insert(
        config.into(),
        if ini.is_file() {
            core::digest(&ini)?
        } else {
            core::hash(b"")
        },
    );
    let mut recovered_version = package.map(|p| p.release().to_owned());
    if let Some(pkg) = package {
        let private: &[&str] = if anr {
            crate::anr::components(Some(pkg.release()))
        } else if encore {
            &crate::encore::INTEL_FILES
        } else {
            &[]
        };
        for &name in private {
            let file = pkg
                .files
                .iter()
                .find(|f| f.name == name)
                .context("补丁组件清单不完整")?;
            let path = core::no_links(&dir.join(name))?;
            let matches = path.is_file()
                && path.metadata()?.len() == file.bytes
                && core::digest(&path)? == file.sha256;
            // A generic OptiScaler.ini could belong to a separate manual install.
            // With no receipt, preserve such an installation intact.
            ensure!(
                name != "OptiScaler.ini" || !path.exists() || matches,
                "OptiScaler.ini 与原版不同，请先备份并确认文件归属。"
            );
            hashes.insert(
                name.into(),
                if matches {
                    file.sha256.clone()
                } else {
                    core::hash(b"")
                },
            );
        }
    }
    if upstream_components && !anr && !encore && !rtxmfg && !transfusion {
        for &name in &crate::upstream040::RR_COMPONENTS {
            if known_component(&dir.join(name), name)? {
                recovered_version = Some("0.4.3".to_owned());
                break;
            }
        }
        for &name in crate::upstream040::components(recovered_version.as_deref()) {
            let path = dir.join(name);
            // A lost old marker must not grant ownership to an unknown neighbor.
            hashes.insert(
                name.into(),
                if known_component(&path, name)? {
                    core::digest(&path)?
                } else {
                    core::hash(b"")
                },
            );
        }
    }
    if let Some(version) = mfg {
        let name = crate::rtxmfg::NOTICES;
        let notice = core::no_links(&dir.join(name))?;
        if notice.is_file() {
            let hash = core::digest(&notice)?;
            if package
                .filter(|p| p.release() == version)
                .is_some_and(|p| p.files.iter().any(|f| f.name == name && f.sha256 == hash))
            {
                hashes.insert(name.into(), hash);
            }
        }
    }
    if encore {
        let notice = core::no_links(&dir.join(crate::encore::NOTICES))?;
        // A manually copied notice is owned only when it is byte-identical to
        // the notice shipped with a verified cloud package, not by name alone.
        let expected = package
            .and_then(|p| p.files.iter().find(|f| f.name == crate::encore::NOTICES))
            .map(|f| f.sha256.clone())
            .or_else(|| {
                crate::cloud::bundled()
                    .packages
                    .iter()
                    .flat_map(|p| &p.files)
                    .find(|f| f.name == crate::encore::NOTICES)
                    .map(|f| f.sha256.clone())
            });
        hashes.insert(
            crate::encore::NOTICES.into(),
            expected
                .filter(|h| {
                    notice.is_file() && core::digest(&notice).is_ok_and(|actual| actual == *h)
                })
                .unwrap_or_else(|| core::hash(b"")),
        );
    }
    let recovered = Record {
        schema: 3,
        backend: if anr {
            crate::anr::BACKEND
        } else if encore {
            crate::encore::BACKEND
        } else if rtxmfg {
            crate::rtxmfg::BACKEND
        } else if transfusion {
            crate::transfusion::BACKEND
        } else if upstream_components {
            crate::upstream040::BACKEND
        } else {
            "manual"
        }
        .into(),
        payload_version: None,
        upstream_version: recovered_version,
        proxy: selected[0].clone(),
        proxies: selected,
        hashes,
        cleanup_dirs: BTreeMap::new(),
        scheme_id: None,
        game_exe: (exe.parent().is_none_or(|p| core::key(p) != core::key(dir)))
            .then(|| exe.to_string_lossy().into_owned()),
        delta_cache_ids: if delta_runtime {
            vec![crate::delta::cache_id(exe)]
        } else {
            Vec::new()
        },
        delta_legacy_cache: delta_runtime,
        cache_pending: false,
        cleanup_pending_reasons: Vec::new(),
    };
    if package.is_some() {
        recovered.validate()?;
    }
    Ok(Some(recovered))
}
pub(crate) fn is_log(name: &str) -> bool {
    if matches!(name, "dlssg_sm86.log" | "frame_timing.txt") {
        return true;
    }
    if name
        .strip_prefix("ngx_log_")
        .and_then(|s| s.strip_suffix(".txt"))
        .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
    {
        return true;
    }
    ["loader_", "backend_", "native_", "frames_"]
        .iter()
        .any(|p| {
            name.strip_prefix(p)
                .and_then(|n| n.strip_suffix(".jsonl"))
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        })
}
fn cache_owned(path: &Path, name: &str) -> Result<bool> {
    if !path.is_file() || path.metadata()?.len() > 128 * 1024 * 1024 {
        return Ok(false);
    }
    let data: Value = serde_json::from_str(include_str!("../assets/cache-hashes.json"))?;
    let (a, b) = identity(path)?;
    Ok(data[name]
        .as_array()
        .is_some_and(|v| v.iter().any(|x| x.as_str() == Some(&a)))
        || b.is_some_and(|h| listed("cache_image_sha256", &h)))
}

// The upstream JIT writes CUDA ELF binaries followed by their SHA-256 digest.
// Its cache key includes the PTX digest, architecture, driver and adapter LUID.
fn scan_stock_jit(
    dir: &Path,
    kept: &mut BTreeSet<PathBuf>,
    targets: &mut BTreeMap<PathBuf, String>,
    dirs: &mut BTreeSet<PathBuf>,
) -> Result<()> {
    use sha2::{Digest, Sha256};
    static NAME: OnceLock<regex::Regex> = OnceLock::new();
    let pattern = NAME.get_or_init(|| {
        regex::Regex::new(
            r"^[0-9a-f]{64}_sm[0-9]{2,3}_cuda[0-9]{4,6}_[0-9a-f]{16}\.cubin(?:\.tmp)?$",
        )
        .expect("fixed Dlssg JIT filename pattern")
    });
    let parent = core::no_links(&dir.join("dlssg_sm86"))?;
    let root = parent.join("jit");
    match fs::symlink_metadata(&root) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
        Ok(m) if core::is_link(&m) || !m.is_dir() => {
            kept.insert(root);
            return Ok(());
        }
        Ok(_) => {}
    }
    for entry in fs::read_dir(core::no_links(&root)?)? {
        let entry = entry?;
        let path = entry.path();
        let m = fs::symlink_metadata(&path)?;
        if !core::is_link(&m)
            && m.is_file()
            && (96..=128 * 1024 * 1024).contains(&m.len())
            && pattern.is_match(&entry.file_name().to_string_lossy())
        {
            let data = fs::read(core::no_links(&path)?)?;
            if let Some((elf, trailer)) = data.split_last_chunk::<32>()
                && elf.starts_with(b"\x7fELF\x02\x01")
                && elf.get(18..20) == Some(&190u16.to_le_bytes())
                && Sha256::digest(elf)[..] == trailer[..]
            {
                targets.insert(path, core::hash(&data));
                continue;
            }
        }
        kept.insert(path);
    }
    dirs.insert(root);
    Ok(())
}

fn scan_generated(
    root: &Path,
    kind: &str,
    kept: &mut BTreeSet<PathBuf>,
    targets: &mut BTreeMap<PathBuf, String>,
    dirs: &mut BTreeSet<PathBuf>,
) -> Result<()> {
    let root = core::no_links(root)?;
    if !root.exists() {
        return Ok(());
    }
    if !root.is_dir() {
        kept.insert(root);
        return Ok(());
    }
    let mut stack = vec![(root.clone(), 0)];
    while let Some((d, depth)) = stack.pop() {
        core::no_links(&d)?;
        for e in fs::read_dir(&d)? {
            let e = e?;
            let q = core::no_links(&e.path())?;
            let n = e.file_name().to_string_lossy().into_owned();
            if q.is_dir() {
                if depth == 0 && (kind == "cache" || kind == "both") && core::valid_hash(&n) {
                    stack.push((q, 1));
                } else {
                    kept.insert(q);
                }
                continue;
            }
            let owned = q.is_file()
                && (((kind == "logs" || kind == "both") && depth == 0 && is_log(&n))
                    || ((kind == "cache" || kind == "both")
                        && depth == 1
                        && ["nvngx_dlssg.dll", "sm75_backend.dll", "sm86_backend.dll"]
                            .contains(&n.as_str())
                        && cache_owned(&q, &n)?));
            if owned {
                targets.insert(q.clone(), core::digest(&q)?);
            } else {
                kept.insert(q);
            }
        }
        dirs.insert(d);
    }
    Ok(())
}
fn encore_xefg_trace_name(name: &str) -> bool {
    name.strip_prefix("rtx-encore_xefg-timing-")
        .and_then(|s| s.strip_suffix(".csv"))
        .is_some_and(|pid| {
            !pid.starts_with('0')
                && pid.bytes().all(|n| n.is_ascii_digit())
                && pid.parse::<u32>().is_ok()
        })
}

fn encore_xefg_trace(path: &Path) -> Result<bool> {
    const HEADER: &[u8] = b"# RTX Encore XeFG timing trace, schema 2.";
    let mut buf = [0; HEADER.len()];
    match fs::File::open(path)?.read_exact(&mut buf) {
        Ok(()) => Ok(buf == HEADER),
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn encore_log_name(name: &str) -> bool {
    const NAMES: [&str; 8] = [
        "rtx-encore-status.json",
        "rtx-encore.log",
        "rtx-encore.crash.log",
        "rtx-encore_perf.csv",
        "rtx-encore_nr.csv",
        "rtx-encore_nr_open_steps.csv",
        "rtx-encore.gpu-bootstrap.log",
        "rtx-encore.log.previous-legacy.log",
    ];
    static ROTATED: OnceLock<regex::Regex> = OnceLock::new();
    let rotated = ROTATED.get_or_init(|| {
        regex::Regex::new(
            r"^(rtx-encore_frames_[0-9]{1,10}\.jsonl|rtx-encore\.log\.previous-[0-9]{8}-[0-9]{6}-[0-9]{3}-[0-9]{1,10}\.log|rtx-encore-[0-9]{1,10}-[0-9]{1,20}((\.(crash|calls))?\.log|\.(dump[0-9]{1,10}|exit|gpu|hang)\.dmp))$",
        )
        .expect("fixed Encore session-log pattern")
    });
    NAMES.contains(&name) || rotated.is_match(name) || encore_xefg_trace_name(name)
}

/// The Encore runtime owns fixed outputs in a fixed adjacent directory. Do not
/// interpret paths in JSONC, recursively erase this directory, or claim arbitrary
/// .log/.csv/.dmp files placed here by another program.
fn scan_encore_logs(
    dir: &Path,
    kept: &mut BTreeSet<PathBuf>,
    targets: &mut BTreeMap<PathBuf, String>,
    dirs: &mut BTreeSet<PathBuf>,
) -> Result<()> {
    let root = dir.join("rtx-encore-logs");
    match fs::symlink_metadata(&root) {
        Ok(metadata) if core::is_link(&metadata) => {
            kept.insert(root);
            return Ok(());
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    }
    let root = core::no_links(&root)?;
    if !root.exists() {
        return Ok(());
    }
    if !root.is_dir() {
        kept.insert(root);
        return Ok(());
    }
    for entry in fs::read_dir(&root)? {
        let entry = entry?;
        // Treat links as unknown and retain them. Never follow the target while
        // determining ownership or fail cleanup of unrelated owned files.
        let path = entry.path();
        if core::is_link(&fs::symlink_metadata(&path)?) {
            kept.insert(path);
            continue;
        }
        let path = core::no_links(&path)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if encore_log_name(&name)
            && path.is_file()
            && (!encore_xefg_trace_name(&name) || encore_xefg_trace(&path)?)
        {
            targets.insert(path.clone(), core::digest(&path)?);
        } else {
            kept.insert(path);
        }
    }
    dirs.insert(root);
    Ok(())
}
pub fn clean(exe: &Path) -> Result<String> {
    clean_at(&core::DeploymentTarget::for_game(exe))
}
/// Check exact manager-owned files as well as the game processes. Driver helpers
/// may inherit Encore log handles while their executables live outside the game.
/// This discovery runs before restoring or deleting anything, including retries
/// after an older release left an incomplete uninstall record.
pub fn blocking_processes(target: &core::DeploymentTarget) -> Result<Vec<win::BlockingProcess>> {
    let target = target.validate(false)?;
    let mut processes = core::blocking_processes(&target)?
        .into_iter()
        .map(|p| (p.pid, p))
        .collect::<BTreeMap<_, _>>();
    let dir = &target.directory;
    let record = core::record(dir)?;
    let Some(record) = record else {
        if crate::anr::legacy_loader(dir)?.is_some() {
            for process in win::processes_holding_files(&[crate::anr::loader_path(dir)])? {
                processes.insert(process.pid, process);
            }
        }
        return Ok(processes.into_values().collect());
    };
    target.validate_record(&record)?;
    let mut files = BTreeSet::new();
    let mut add = |path: PathBuf| -> Result<()> {
        match fs::symlink_metadata(&path) {
            Ok(meta) if !core::is_link(&meta) && meta.is_file() => {
                files.insert(core::no_links(&path)?);
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        ensure!(files.len() <= 4096, "待检查文件过多，请关闭游戏后重试");
        Ok(())
    };
    for name in record.hashes.keys() {
        add(dir.join(name))?;
    }
    if record.backend == crate::anr::BACKEND {
        add(crate::anr::loader_path(dir))?;
    }
    add(dir.join(record.config_name()))?;
    if record.backend == crate::mfg_unlock::BACKEND {
        if let Some(path) = crate::mfg_unlock::numbered_entry(dir, &record)? {
            add(path)?;
        }
        add(dir.join(crate::mfg_unlock::CORE))?;
        for (path, _) in crate::mfg_unlock::secondary_logs(dir)? {
            add(path)?;
        }
        for path in crate::mfg_unlock::LOGS
            .iter()
            .copied()
            .chain(crate::mfg_unlock::MARKERS)
        {
            add(dir.join(path))?;
        }
    }
    if record.backend == crate::encore::BACKEND {
        let logs = dir.join("rtx-encore-logs");
        match fs::symlink_metadata(&logs) {
            Ok(meta) if !core::is_link(&meta) && meta.is_dir() => {
                core::no_links(&logs)?;
                for (index, entry) in fs::read_dir(logs)?.enumerate() {
                    ensure!(index < 4096, "待检查文件过多，请关闭游戏后重试");
                    let entry = entry?;
                    if encore_log_name(&entry.file_name().to_string_lossy()) {
                        add(entry.path())?;
                    }
                }
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    for process in win::processes_holding_files(&files.into_iter().collect::<Vec<_>>())? {
        processes.insert(process.pid, process);
    }
    Ok(processes.into_values().collect())
}
pub fn clean_at(target: &core::DeploymentTarget) -> Result<String> {
    Ok(clean_outcome_at(target)?.message)
}
/// Pending cleanup is a successful partial mutation, but it is not a completed
/// uninstall. Callers must retain the warning and recovery entry for a retry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanOutcome {
    pub message: String,
    pub complete: bool,
    /// Optional short status for the UI. Keep the detailed file list in the log.
    pub notice: Option<&'static str>,
}
pub fn clean_outcome_at(target: &core::DeploymentTarget) -> Result<CleanOutcome> {
    clean_outcome(target, false)
}
/// A residual retry must never turn into a fresh uninstall after a reinstall.
/// Check under the same per-game lock as the mutation.
pub fn retry_pending_at(target: &core::DeploymentTarget) -> Result<CleanOutcome> {
    clean_outcome(target, true)
}
/// Old releases could leave these empty directories after removing the marker.
/// Without a record, remove only the fixed empty directories, never their files
/// or unknown siblings. In particular, don't recursively erase backup folders.
fn prune_empty_manager_dirs(root: &Path) -> Result<bool> {
    let root = core::no_links(root)?;
    if !root.is_dir() {
        return Ok(false);
    }
    let mut changed = false;
    for name in ["cache", "logs"] {
        let child = root.join(name);
        match fs::symlink_metadata(&child) {
            Ok(meta) if !core::is_link(&meta) && meta.is_dir() => {
                if fs::read_dir(&child)?.next().is_none() {
                    fs::remove_dir(&child)?;
                    changed = true;
                }
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    if fs::read_dir(&root)?.next().is_none() {
        fs::remove_dir(&root)?;
        changed = true;
    }
    Ok(changed)
}
fn clean_without_record(dir: &Path, fallback: &str) -> Result<CleanOutcome> {
    let message = if let Some(hash) = crate::anr::legacy_loader(dir)? {
        crate::anr::remove_legacy_loader(dir, &hash)?;
        "已清理旧版 ANR 运行库。"
    } else {
        fallback
    };
    Ok(CleanOutcome {
        message: message.into(),
        complete: true,
        notice: None,
    })
}

fn clean_outcome(target: &core::DeploymentTarget, pending_only: bool) -> Result<CleanOutcome> {
    let target = target.validate(false)?;
    let p = target.game_exe.clone();
    let dir = &target.directory;
    let _lock = win::game_lock(dir)?;
    let blockers = blocking_processes(&target)?;
    ensure!(
        blockers.is_empty(),
        "请先完全退出游戏及占用补丁文件的后台进程，再重试：{}",
        blockers
            .iter()
            .map(|p| format!("{} (PID {})", p.name, p.pid))
            .collect::<Vec<_>>()
            .join(", ")
    );
    if pending_only {
        let Some(record) = core::record(dir)? else {
            return clean_without_record(dir, "没有待清理的卸载记录，状态已刷新。");
        };
        target.validate_record(&record)?;
        ensure!(
            record.cache_pending,
            "补丁状态已变化，请刷新后重新查看处理选项。"
        );
        // A restored Bink original (or another user's replacement DLL) may
        // occupy the old entry name. It is not a reinstalled manager patch.
        for name in record.selected() {
            let entry = core::no_links(&dir.join(&name))?;
            if entry.is_file() {
                ensure!(
                    record.hashes.get(&name) != Some(&core::digest(&entry)?),
                    "发现补丁文件或恢复记录，已停止残留清理。请刷新后查看详情。"
                );
            }
        }
        ensure!(
            !crate::encore_upgrade::has_pending(dir)?
                && !crate::rtxmfg_upgrade::has_pending(dir)?
                && !crate::upstream040_upgrade::has_pending(dir)?,
            "发现补丁文件或恢复记录，已停止残留清理。请刷新后查看详情。"
        );
        // NR is independent and may have been installed after the FG uninstall.
    } else {
        #[cfg(windows)]
        crate::miles_profile::restore_locked(&target)?;
        crate::runtime_files::yanyun::remove_locked(&target)?;
        crate::runtime_files::remove_locked(&target, crate::runtime_files::opti_accel::KIND)?;
        crate::runtime_files::remove_locked(&target, crate::runtime_files::opti_streamline::KIND)?;
        crate::runtime_files::remove_locked(&target, crate::runtime_files::renodx::KIND)?;
        crate::neural_runtime::remove_locked(&target)?;
        crate::runtime_files::remove_locked(&target, "xemfg")?;
        crate::runtime_files::remove_locked(&target, "encorefg")?;
        // Restore only files owned by the manager; remove_locked validates the
        // installed bytes and original backup before touching either file.
        for kind in ["sr", "rr", "fg"] {
            crate::runtime_files::remove_locked(&target, kind)?;
        }
        crate::encore_upgrade::recover_locked(&target)?;
        crate::rtxmfg_upgrade::recover_locked(&target)?;
        crate::rtxmfg_settings::recover_locked(&target)?;
        crate::upstream040_upgrade::recover_locked(&target)?;
    }
    let root = core::no_links(&dir.join(OWN))?;
    let journal = core::no_links(&dir.join(".rtx-fg-v3-legacy.json"))?;
    let legacy = legacy_identity(&journal)?;
    let journal_hash = if journal.is_file() {
        Some(core::digest(&journal)?)
    } else {
        None
    };
    ensure!(!root.exists() || root.is_dir(), "部署目录不是普通目录");
    let existing = core::record(dir)?;
    if let Some(record) = &existing {
        target.validate_record(record)?;
        crate::silver_palace::sync_locked(&target, record, None, || Ok(()))?;
    }
    let created = existing.is_none();
    let mut record = match if existing.is_some() {
        existing
    } else {
        manual_record(&p, dir, legacy)?
    } {
        Some(r) => r,
        None => {
            let pruned = prune_empty_manager_dirs(&root)?;
            let fallback = if pruned {
                "已清理管理器的空缓存目录；其他文件保持不变"
            } else {
                "未发现可确认归属的补丁；游戏文件、其他 MOD 与未知文件已保留"
            };
            return clean_without_record(dir, fallback);
        }
    };
    let mut kept = BTreeSet::new();
    let mut targets = BTreeMap::new();
    let mut dirs = BTreeSet::new();
    let config = record.config_name();
    let ini = core::no_links(&dir.join(config))?;
    let mut roots = if [
        crate::optiscaler_nr::BACKEND,
        crate::anr::BACKEND,
        crate::mfg_unlock::BACKEND,
        crate::mfg_unlock::x86::BACKEND,
        crate::rtxmfg::BACKEND,
        crate::transfusion::BACKEND,
        crate::encore::BACKEND,
    ]
    .contains(&record.backend.as_str())
    {
        BTreeMap::new()
    } else {
        generated_dirs(dir, &ini)?
    };
    // core creates these private directories for every backend, including
    // Encore and MFG. Their cleanup must not depend on an INI-based backend.
    for (name, kind) in [("cache", "cache"), ("logs", "logs")] {
        merge(&mut roots, root.join(name), kind);
    }
    ensure!(record.cleanup_dirs.len() <= 64, "清理目录记录无效");
    for (name, kind) in &record.cleanup_dirs {
        ensure!(
            ["logs", "cache", "both"].contains(&kind.as_str()),
            "清理目录记录无效"
        );
        let p = relative_dir(dir, name)?.context("清理目录记录超出游戏范围")?;
        merge(&mut roots, p, kind);
    }
    for name in PROXIES {
        if pending_only || record.backend == crate::mfg_unlock::x86::BACKEND {
            break;
        }
        // A standalone RenoDX host can only use its own entry names. Native
        // libraries such as Miles' bink2w64.dll are not failed removals.
        if record.backend == crate::mfg_unlock::BACKEND
            && !crate::mfg_unlock::PROXIES.contains(&name)
        {
            continue;
        }
        let q = core::no_links(&dir.join(name))?;
        if !q.exists() {
            continue;
        }
        if q.is_file() {
            let h = core::digest(&q)?;
            if record.hashes.get(name) == Some(&h)
                || (!matches!(
                    record.backend.as_str(),
                    crate::optiscaler_nr::BACKEND | crate::mfg_unlock::BACKEND
                ) && known_proxy(&q)?)
            {
                targets.insert(q, h);
                continue;
            }
        }
        kept.insert(q);
    }
    if record.backend == crate::mfg_unlock::BACKEND && !pending_only {
        crate::mfg_unlock::generated_files(dir, &record, &mut targets, &mut kept)?;
        kept.retain(|q| !targets.contains_key(q));
    }
    if record.backend == crate::mfg_unlock::x86::BACKEND && !pending_only {
        crate::mfg_unlock::x86::cleanup(dir, &record, &mut targets, &mut kept, &mut dirs)?;
    }
    let mut component_pending = Vec::new();
    if record.backend == crate::anr::BACKEND {
        crate::anr::collect_loader(dir, &mut targets, &mut kept)?;
        crate::anr::cleanup_directories(dir, &mut dirs);
    }
    for &name in private_components(&record) {
        if record.backend == crate::anr::BACKEND && name == "OptiScaler.ini" {
            continue;
        }
        if record.hashes.contains_key(name) {
            let path = core::no_links(&dir.join(name))?;
            if path.is_file()
                && record
                    .hashes
                    .get(name)
                    .is_some_and(|h| core::digest(&path).is_ok_and(|actual| &actual == h))
                || (record.backend == crate::optiscaler_nr::BACKEND
                    && crate::optiscaler_nr::owned_sm86_ini(name, &path)?)
                || (record.backend != crate::rtxmfg::BACKEND && known_component(&path, name)?)
            {
                targets.insert(path.clone(), core::digest(&path)?);
            } else if path.exists() {
                kept.insert(path.clone());
                if record.hashes.get(name) != Some(&core::hash(b"")) {
                    component_pending
                        .push(format!("配套文件已变化，打开清理详情确认后可删除：{name}"));
                }
            }
            // MFG's ASI journal knows whether the private directory predated
            // this install. Leave existing (even empty) OptiScaler folders alone.
            if let Some(parent) = path.parent()
                && !(record.backend == crate::rtxmfg::BACKEND
                    && name.starts_with("OptiScaler/streamline/"))
            {
                dirs.insert(parent.to_path_buf());
            }
        }
    }
    if record.backend == crate::encore::BACKEND
        && crate::encore::INTEL_FILES
            .iter()
            .any(|name| record.hashes.contains_key(*name))
    {
        dirs.insert(dir.join("rtx-encore-runtimes/intel"));
        dirs.insert(dir.join("rtx-encore-runtimes"));
    }
    if !pending_only {
        let helper = core::no_links(&dir.join(HELPER))?;
        if record.backend != crate::mfg_unlock::x86::BACKEND && helper.exists() {
            if helper.is_file() && known_helper(&helper)? {
                targets.insert(helper.clone(), core::digest(&helper)?);
            } else {
                kept.insert(helper);
            }
        }
        if record.backend == crate::optiscaler_nr::BACKEND {
            crate::optiscaler_nr::cleanup(dir, &mut targets, &mut dirs)?;
        }
        if record.backend == crate::anr::BACKEND {
            crate::anr::cleanup_targets(dir, &mut targets, &mut dirs)?;
        }
        let logs: Vec<&str> = if matches!(
            record.backend.as_str(),
            crate::encore::BACKEND
                | crate::anr::BACKEND
                | crate::optiscaler_nr::BACKEND
                | crate::mfg_unlock::x86::BACKEND
        ) || config == crate::rtxmfg::MOD_CONFIG
        {
            Vec::new()
        } else if record.backend == crate::mfg_unlock::BACKEND {
            let mut logs = crate::mfg_unlock::LOGS.to_vec();
            logs.push(crate::mfg_unlock::CORE);
            logs
        } else if record.backend == crate::rtxmfg::BACKEND {
            crate::rtxmfg::SIDECARS.to_vec()
        } else if record.backend == crate::transfusion::BACKEND {
            vec!["DLSSG-Transfusion.log", "DLSSG-Transfusion_perf.csv"]
        } else {
            VK_LOGS.to_vec()
        };
        for name in logs.into_iter().chain([config]) {
            let q = core::no_links(&dir.join(name))?;
            if q.exists() {
                if q.is_file() {
                    targets.insert(q.clone(), core::digest(&q)?);
                } else {
                    kept.insert(q);
                }
            }
        }
        if record.backend == crate::encore::BACKEND {
            let notice = core::no_links(&dir.join(crate::encore::NOTICES))?;
            if notice.exists() {
                if notice.is_file()
                    && record
                        .hashes
                        .get(crate::encore::NOTICES)
                        .is_some_and(|expected| {
                            core::digest(&notice).is_ok_and(|actual| &actual == expected)
                        })
                {
                    targets.insert(notice.clone(), core::digest(&notice)?);
                } else {
                    kept.insert(notice);
                }
            }
            scan_encore_logs(dir, &mut kept, &mut targets, &mut dirs)?;
        }
        if record.backend == crate::rtxmfg::BACKEND {
            if let Some(expected) = record.hashes.get(crate::rtxmfg::NOTICES) {
                let notice = core::no_links(&dir.join(crate::rtxmfg::NOTICES))?;
                if notice.is_file() && core::digest(&notice)? == *expected {
                    targets.insert(notice, expected.clone());
                } else if notice.exists() {
                    kept.insert(notice);
                }
            }
            if config == crate::rtxmfg::MOD_CONFIG {
                let folder = core::no_links(&dir.join(crate::rtxmfg::MOD_FOLDER))?;
                for name in crate::rtxmfg::folder_sidecars() {
                    let path = core::no_links(&folder.join(name))?;
                    if path.is_file() {
                        targets.insert(path.clone(), core::digest(&path)?);
                    }
                }
                dirs.insert(folder);
            }
            for path in crate::rtxmfg::log_paths(&p) {
                let path = if config == crate::rtxmfg::MOD_CONFIG && path.parent() == Some(dir) {
                    dir.join(crate::rtxmfg::MOD_FOLDER)
                        .join(path.file_name().context("MFG 日志路径无效")?)
                } else {
                    path
                };
                let path = core::no_links(&path)?;
                if path.is_file() {
                    targets.insert(path.clone(), core::digest(&path)?);
                }
            }
            // The 1.6+ menu settings always live beside the game EXE, including
            // plugin/custom-directory installs. These fixed sidecars belong to it.
            if let Some(exe_dir) = p.parent().filter(|d| core::key(d) != core::key(dir)) {
                for name in [crate::rtxmfg::UI_CONFIG, "RTX40MFG-UI-layout.ini"] {
                    let path = core::no_links(&exe_dir.join(name))?;
                    if path.is_file() && path.metadata()?.len() <= 1024 * 1024 {
                        targets.insert(path.clone(), core::digest(&path)?);
                    }
                }
            }
        }
    }
    let mut allowed: BTreeSet<String> = [MARKER, "cache", "logs"]
        .map(str::to_owned)
        .into_iter()
        .collect();
    let mut stage_pending = Vec::new();
    if record.backend == crate::rtxmfg::BACKEND && record.selected() == [crate::mfg_plugin::ENTRY] {
        allowed.insert(crate::mfg_plugin::JOURNAL.into());
        allowed.insert(crate::mfg_host::JOURNAL.into());
        allowed.insert(crate::mfg_host::BACKUP.into());
        allowed.insert(crate::mfg_nightly::JOURNAL.into());
    }
    for name in record.hashes.keys() {
        let n = core::stage_name(name);
        allowed.insert(n.clone());
        let candidate = root.join(&n);
        let checked = (|| -> Result<Option<(PathBuf, String)>> {
            let stage = core::no_links(&candidate)?;
            if !stage.exists() {
                return Ok(None);
            }
            ensure!(stage.is_file(), "临时文件不是普通文件");
            let h = core::digest(&stage)?;
            if record.hashes.get(name) != Some(&h) {
                // Cloud-only packages have no embedded source. An unverifiable
                // fragment must not block removal of independently owned DLLs.
                let package = core::package(&record.backend, &record.selected())?;
                let bytes = package.get(name).context("缺少匹配的临时文件安装源")?;
                ensure!(
                    record.hashes.get(name) == Some(&core::hash(bytes))
                        && stage.metadata()?.len() <= bytes.len() as u64
                        && bytes.starts_with(&fs::read(&stage)?),
                    "临时文件不完整且安装源已变化，请恢复原安装源后重试"
                );
            }
            Ok(Some((stage, h)))
        })();
        match checked {
            Ok(Some((stage, hash))) => {
                targets.insert(stage, hash);
            }
            Ok(None) => {}
            Err(error) => {
                kept.insert(candidate);
                stage_pending.push(format!("无法核验临时文件 {n}：{error}"));
            }
        }
    }
    let config_stage_name = format!("{}.config-stage", config.replace('/', "__"));
    let config_stage = core::no_links(&root.join(&config_stage_name))?;
    allowed.insert(config_stage_name);
    if config_stage.is_file() && config_stage.metadata()?.len() <= 1024 * 1024 {
        // The marker and existing owned INI identify our interrupted config write.
        if ini.is_file() {
            targets.insert(config_stage.clone(), core::digest(&config_stage)?);
        } else {
            kept.insert(config_stage);
        }
    }
    if root.is_dir() {
        for e in fs::read_dir(&root)? {
            let e = e?;
            if !allowed.contains(&e.file_name().to_string_lossy().into_owned()) {
                kept.insert(e.path());
            }
        }
    }
    for (folder, kind) in &roots {
        scan_generated(folder, kind, &mut kept, &mut targets, &mut dirs)?;
    }
    if record.backend == crate::upstream040::BACKEND
        && matches!(
            record.scheme_id.as_deref(),
            Some(crate::upstream040::SCHEME) | None
        )
        && crate::upstream040::profile_for_version(
            record
                .upstream_version
                .as_deref()
                .or(record.payload_version.as_deref()),
        ) == crate::upstream040::PROFILE_043
    {
        scan_stock_jit(dir, &mut kept, &mut targets, &mut dirs)?;
    }
    for name in [".rtx-fg-script.json", ".rtx-fg-manager.json"] {
        let q = core::no_links(&dir.join(name))?;
        if !q.exists() {
            continue;
        }
        let matched = (|| -> Result<bool> {
            let state = core::read_json(&q, 20000)?;
            let values = state
                .get("Files")
                .or_else(|| state.get("files"))
                .context("无效旧版记录")?;
            if *values == serde_json::to_value(&record.hashes)? {
                return Ok(true);
            }
            let Some(m) = values.as_object() else {
                return Ok(false);
            };
            if m.len() != 2
                || !m
                    .get(INI)
                    .and_then(Value::as_str)
                    .is_some_and(core::valid_hash)
            {
                return Ok(false);
            }
            let Some(h) = m.get("version.dll").and_then(Value::as_str) else {
                return Ok(false);
            };
            Ok(core::valid_hash(h)
                && (listed("proxy_sha256", h)
                    || core::LEGACY.iter().any(|(a, _)| *a == h)
                    || record.hashes.get("version.dll").is_some_and(|a| a == h)))
        })();
        if matched.unwrap_or(false) {
            targets.insert(q.clone(), core::digest(&q)?);
        } else {
            kept.insert(q);
        }
    }
    // Inspect the host's optional directories before removing any DLL. A
    // redirected cache must not leave a half-uninstalled patch behind.
    if matches!(
        record.backend.as_str(),
        crate::anr::BACKEND | crate::optiscaler_nr::BACKEND | crate::mfg_unlock::x86::BACKEND
    ) {
        for path in &dirs {
            core::no_links(path)?;
        }
    }
    record.cleanup_dirs = roots
        .iter()
        .map(|(p, k)| {
            Ok((
                p.strip_prefix(dir)?.to_string_lossy().into_owned(),
                k.clone(),
            ))
        })
        .collect::<Result<_>>()?;
    if created {
        fs::create_dir_all(&root)?;
        core::write_new(&root.join(MARKER), &serde_json::to_vec(&record)?)?;
    } else {
        core::atomic_json(&root.join(MARKER), &record)?;
    }
    let mut ordered = targets.keys().cloned().collect::<Vec<_>>();
    // A renamed entry can still be locked. Remove it before the notice used
    // to establish ownership, so a retry can identify it just as safely.
    let standalone_hash = record
        .hashes
        .get(&record.proxy)
        .filter(|_| record.backend == crate::mfg_unlock::BACKEND);
    ordered.sort_by_key(|q| {
        let entry = PROXIES.iter().any(|p| *q == dir.join(p))
            || standalone_hash.is_some_and(|sha| sha == &targets[q]);
        (!entry, q.clone())
    });
    for q in ordered {
        core::no_links(&q)?;
        ensure!(
            core::digest(&q)? == targets[&q],
            "清理期间文件发生变化，请重试：{}",
            q.display()
        );
        fs::remove_file(&q)
            .with_context(|| format!("卸载未完成，恢复记录已保留：{}", q.display()))?;
    }
    if record.backend != crate::mfg_unlock::x86::BACKEND {
        dirs.insert(dir.join("dlssg_sm86"));
    }
    let mut dirs = dirs.into_iter().collect::<Vec<_>>();
    dirs.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
    for d in dirs {
        core::no_links(&d)?;
        if d != *dir && d.is_dir() && fs::read_dir(&d)?.next().is_none() {
            fs::remove_dir(d)?;
        }
    }
    if journal.exists() {
        ensure!(
            Some(core::digest(&journal)?) == journal_hash,
            "清理期间旧版记录发生变化，请重试"
        );
        fs::remove_file(journal)?;
    }
    let cache = crate::delta::clean_game(&p, &record.delta_cache_ids, record.delta_legacy_cache);
    let mut pending = match cache {
        Ok(report) => report.pending,
        Err(e) => vec![e.to_string()],
    };
    let pending_stage = !stage_pending.is_empty();
    pending.extend(stage_pending);
    pending.extend(component_pending);
    if !pending.is_empty() {
        record.cache_pending = true;
        record.cleanup_pending_reasons = pending
            .iter()
            .take(4)
            .map(|s| s.chars().take(512).collect())
            .collect();
        // Preserve the existing bounded record format even for long OS errors.
        while !record.cleanup_pending_reasons.is_empty()
            && serde_json::to_vec(&record)?.len() > 19500
        {
            record.cleanup_pending_reasons.pop();
        }
        core::atomic_json(&root.join(MARKER), &record)?;
        let message = if pending_stage {
            format!(
                "补丁已移除，临时文件待核验；恢复记录已保留，请核对后重试卸载：{}",
                pending.join("；")
            )
        } else {
            format!("补丁已移除，缓存待清理：{}", pending.join("；"))
        };
        return Ok(CleanOutcome {
            message,
            complete: false,
            notice: None,
        });
    }
    let marker = core::no_links(&root.join(MARKER))?;
    if record.backend == crate::rtxmfg::BACKEND && record.selected() == [crate::mfg_plugin::ENTRY] {
        crate::mfg_plugin::restore_locked(&target)?;
    }
    let bytes = fs::read(&marker)?;
    fs::remove_file(&marker)?;
    if fs::read_dir(&root)?.next().is_none()
        && let Err(e) = fs::remove_dir(&root)
    {
        let _ = core::write_new(&marker, &bytes);
        bail!(e)
    }
    kept.retain(|q| q.exists());
    let message = if kept.is_empty() {
        "已清理新旧版补丁 DLL、INI、专属缓存、日志与部署记录".into()
    } else {
        format!(
            "已清理可确认归属的补丁、INI、缓存和日志；保留其他或未知文件：{}",
            kept.iter()
                .filter_map(|p| p.strip_prefix(dir).ok())
                .map(|p| p.to_string_lossy())
                .collect::<Vec<_>>()
                .join("、")
        )
    };
    Ok(CleanOutcome {
        message,
        complete: true,
        notice: (record.backend == crate::mfg_unlock::BACKEND && !kept.is_empty())
            .then_some("补丁已卸载，无法确认归属的文件已保留。"),
    })
}
