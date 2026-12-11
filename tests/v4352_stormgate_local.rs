//! Local acceptance driver. Run explicitly against the designated Steam test installation.
use anyhow::{Context, Result, ensure};
use rtx_fg_manager::{cleanup, cloud, core, mfg_nightly, mfg_plugin, presets};
use std::{path::PathBuf, sync::atomic::AtomicBool};

#[test]
#[ignore = "local Steam Stormgate acceptance only"]
fn local_stormgate_acceptance() -> Result<()> {
    let exe = PathBuf::from(
        std::env::var_os("RTXFG_STORMGATE_ACCEPTANCE_EXE").context("missing test game")?,
    );
    ensure!(
        exe.ends_with("Stormgate/Binaries/Win64/Stormgate-Win64-Shipping.exe") && exe.is_file(),
        "unexpected game"
    );
    let target = core::DeploymentTarget::for_game(&exe);
    let scheme = &mfg_nightly::package().scheme_id;
    let entries = vec![mfg_plugin::ENTRY.to_owned()];
    match std::env::var("RTXFG_STORMGATE_ACTION")?.as_str() {
        "install" => {
            ensure!(
                core::record(&target.directory)?.is_none(),
                "test requires a clean install"
            );
            let prepared = cloud::prepare(
                &cloud::bundled(),
                scheme,
                1,
                &entries,
                &AtomicBool::new(false),
                |_| {},
            )?;
            let context = presets::Context::new(scheme, &prepared.policy, &exe);
            core::deploy_prepared_context_at_with_overrides(
                &target,
                &prepared.backend,
                &entries,
                None,
                prepared.files,
                Some(&prepared.version),
                Some(&context),
                None,
                prepared.upstream_version.as_deref(),
            )?;
        }
        "restore" => {
            let record = core::record(&target.directory)?.context("test install missing")?;
            ensure!(
                record.scheme_id.as_ref() == Some(scheme) && record.proxies == entries,
                "unexpected install"
            );
            ensure!(
                cleanup::clean_outcome_at(&target)?.complete,
                "incomplete uninstall"
            );
        }
        _ => anyhow::bail!("unknown action"),
    }
    Ok(())
}
