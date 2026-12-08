//! Signed cloud fixture test for installing and removing the optional stock 0.4.2 patch.
use anyhow::{Context, Result};
use rtx_fg_manager::{cleanup, cloud, core, presets, transfer, upstream040};
use std::{fs, path::Path, sync::atomic::AtomicBool};

fn payload(c: &cloud::Catalog, scheme: &str, entry: &str) -> Result<cloud::Prepared> {
    cloud::prepare_with_progress(
        c,
        scheme,
        1,
        &[entry.into()],
        &AtomicBool::new(false),
        |p| {
            assert_ne!(
                p.transfer.phase,
                transfer::Phase::Downloading,
                "fixture cache incomplete"
            );
        },
    )
}

fn install(
    target: &core::DeploymentTarget,
    scheme: &str,
    entry: &str,
    package: cloud::Prepared,
) -> Result<()> {
    let context = presets::Context::new(scheme, &package.policy, &target.game_exe);
    core::deploy_prepared_context_at_with_overrides(
        target,
        &package.backend,
        &[entry.into()],
        None,
        package.files,
        Some(&package.version),
        Some(&context),
        Some(&presets::Values::new()),
        package.upstream_version.as_deref(),
    )?;
    Ok(())
}

#[test]
#[ignore = "requires the signed stock 0.4.2 and 0.4.3 archives in an isolated cache"]
fn stock_fallback_installs_and_uninstalls_independently() -> Result<()> {
    const FALLBACK: &str = "dlssg-0.4.2-stock-compat";
    let cloud_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("cloud/bundles");
    let compact: cloud::CompactCatalog =
        serde_json::from_slice(&fs::read(cloud_dir.join("catalog.json"))?)?;
    let index = cloud_dir
        .join("indexes")
        .join(format!("{}.json", compact.revision));
    let catalog = compact.expand(&fs::read(index)?)?;
    let schemes = catalog.schemes();
    assert_eq!(catalog.default_scheme, upstream040::SCHEME);
    assert!(
        schemes
            .iter()
            .any(|p| p.scheme_id == FALLBACK && p.version == "0.4.2")
    );
    assert_eq!(
        catalog.proxies(FALLBACK),
        catalog.proxies(upstream040::SCHEME)
    );
    assert_eq!(
        catalog.scheme_policies[FALLBACK].parameter_profile,
        upstream040::PROFILE_041
    );
    let folder = tempfile::tempdir()?;
    let exe = folder.path().join("GraphicsFixture.exe");
    fs::copy(std::env::current_exe()?, &exe)?;
    let unrelated = folder.path().join("unrelated-file.txt");
    fs::write(&unrelated, b"keep")?;
    let target = core::DeploymentTarget::for_game(&exe);
    for (scheme, entry) in [
        (FALLBACK, "version.dll"),
        (upstream040::SCHEME, "version.dll"),
        (FALLBACK, "dxgi.dll"),
    ] {
        let prepared = payload(&catalog, scheme, entry)?;
        let version = prepared.version.clone();
        if scheme == FALLBACK {
            assert_eq!(version, "0.4.2");
        }
        let owned: Vec<_> = prepared.files.keys().cloned().collect();
        install(&target, scheme, entry, prepared)?;
        let record = core::record(folder.path())?.context("Missing deployment record")?;
        assert_eq!(record.scheme_id.as_deref(), Some(scheme));
        assert_eq!(record.payload_version.as_deref(), Some(version.as_str()));
        assert!(owned.iter().all(|file| folder.path().join(file).is_file()));
        assert!(cleanup::clean_outcome_at(&target)?.complete);
        assert!(core::record(folder.path())?.is_none());
        assert!(owned.iter().all(|file| !folder.path().join(file).exists()));
        assert_eq!(fs::read(&unrelated)?, b"keep");
    }
    Ok(())
}

#[test]
#[ignore = "requires signed stock archives and a real Dlssg JIT cache sample"]
fn stock_043_hotfix_preserves_presets_and_cleans_only_its_own_cache() -> Result<()> {
    let previous: cloud::Catalog =
        serde_json::from_slice(&fs::read(std::env::var("RTXFG_PREVIOUS_STOCK_CATALOG")?)?)?;
    let current = cloud::bundled();
    let scheme = upstream040::SCHEME;
    let sample = std::path::PathBuf::from(std::env::var("RTXFG_STOCK_JIT_SAMPLE")?);
    let folder = tempfile::tempdir()?;
    let dir = folder.path();
    let exe = dir.join("GraphicsFixture.exe");
    fs::copy(std::env::current_exe()?, &exe)?;
    let target = core::DeploymentTarget::for_game(&exe);
    let entry = "version.dll";
    install(&target, scheme, entry, payload(&previous, scheme, entry)?)?;
    let context = presets::Context::new(scheme, &previous.scheme_policies[scheme], &exe);
    core::apply_parameters_at(
        &target,
        &context,
        &presets::Values::from([
            ("fg_engine".into(), "XeSS".into()),
            ("max_generated_frames".into(), "2".into()),
            ("rr_mode".into(), "Mixed".into()),
        ]),
    )?;
    let old_dll = core::digest(&dir.join(entry))?;
    let next = payload(&current, scheme, entry)?;
    assert_eq!(next.upstream_version.as_deref(), Some(upstream040::BUGFIX2));
    let next_backend = core::hash(&next.files["dlssg_sm86/backend/sm86_backend.dll"]);
    install(&target, scheme, entry, next)?;
    assert_ne!(old_dll, core::digest(&dir.join(entry))?);
    assert_eq!(
        next_backend,
        core::digest(&dir.join("dlssg_sm86/backend/sm86_backend.dll"))?
    );
    let state = core::record(dir)?.context("missing upgraded deployment receipt")?;
    assert_eq!(
        state.upstream_version.as_deref(),
        Some(upstream040::BUGFIX2)
    );
    let snapshot = rtx_fg_manager::recommendation_presets::capture(
        &target,
        &current,
        scheme,
        upstream040::BUGFIX2,
    )?;
    snapshot.validate(scheme, upstream040::BUGFIX2)?;
    assert_eq!(snapshot.values["fg_engine"], "XeSS");
    assert_eq!(snapshot.values["max_generated_frames"], "2");
    assert_eq!(snapshot.values["rr_mode"], "Mixed");
    assert!(install(&target, scheme, entry, payload(&previous, scheme, entry)?).is_err());
    assert_eq!(
        next_backend,
        core::digest(&dir.join("dlssg_sm86/backend/sm86_backend.dll"))?
    );
    let cache = dir.join("dlssg_sm86/jit");
    fs::create_dir(&cache)?;
    let owned = cache.join(sample.file_name().context("missing fixture name")?);
    fs::copy(&sample, &owned)?;
    let other = cache.join("my-own.cubin");
    fs::copy(&sample, &other)?;
    let malformed = owned.with_extension("cubin.tmp");
    fs::write(&malformed, vec![0; 128])?;
    assert!(cleanup::clean_outcome_at(&target)?.complete);
    assert!(!owned.exists() && !dir.join(entry).exists() && core::record(dir)?.is_none());
    assert!(other.is_file() && malformed.is_file());
    fs::remove_file(other)?;
    fs::remove_file(malformed)?;
    install(&target, scheme, entry, payload(&current, scheme, entry)?)?;
    fs::copy(sample, &owned)?;
    assert!(cleanup::clean_outcome_at(&target)?.complete);
    assert!(!dir.join("dlssg_sm86").exists());
    Ok(())
}
