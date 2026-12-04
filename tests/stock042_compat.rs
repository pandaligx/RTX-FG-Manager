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
