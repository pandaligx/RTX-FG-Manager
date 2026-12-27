//! Compare client and service semantics, including versions that can still be selected.
use anyhow::Result;
use rtx_fg_manager::{
    cloud,
    presets::{self, Values},
    recommendation_presets::{self as rp, Snapshot},
    rtxmfg,
};
use serde_json::json;
use std::{
    collections::BTreeSet,
    io::{BufWriter, Write},
    path::Path,
    process::Command,
};

// Generate the same portable snapshots as the editor. Include individual
// boundary choices even when they require other fields to form a valid set.
fn write_cases(mut out: impl Write) -> Result<()> {
    let c = cloud::bundled();
    let mut seen = BTreeSet::new();
    for pkg in c.schemes().iter().flat_map(|p| c.releases(&p.scheme_id)) {
        let scheme = &pkg.scheme_id;
        let version = pkg.release();
        if !seen.insert((scheme.clone(), version.to_owned())) {
            continue;
        }
        let policy = c.release_policy(scheme, version).unwrap();
        let ctx = presets::Context::new(scheme, &policy, Path::new("Game.exe"));
        let profile = &ctx.profile;
        let mut defaults = presets::defaults(profile, &policy.defaults);
        ctx.normalize(&mut defaults);
        defaults.retain(|k, _| rp::supported(profile, k, version));
        let mut emit = |tag: &str, values: Values, defaults: Values| -> Result<()> {
            let snapshot = Snapshot {
                schema: 1,
                profile: profile.clone(),
                values,
                defaults,
            };
            let reason = snapshot
                .validate(scheme, version)
                .err()
                .map(|e| e.to_string());
            if tag == "defaults" {
                assert_eq!(reason, None, "invalid defaults for {scheme} {version}");
            }
            let row = json!({
                "scheme":scheme, "version":version, "tag":tag, "body":snapshot, "error":reason
            });
            writeln!(out, "{row}")?;
            Ok(())
        };
        emit("defaults", defaults.clone(), defaults.clone())?;
        let mut fields = ctx.parameters();
        if profile == rtxmfg::PROFILE
            && rtxmfg::sharing::supported(version)
            && scheme == rtx_fg_manager::rtxmfg_upgrade::SCHEME
        {
            fields.extend(rtxmfg::asi::shared_fields());
        }
        for field in fields {
            let k = field.key;
            if !rp::supported(profile, k, version) {
                continue;
            }
            let mut choices = field
                .choices
                .iter()
                .map(|t| t.0.to_owned())
                .collect::<BTreeSet<_>>();
            if let Some((a, b)) = rp::numeric_range(profile, k) {
                for n in [a, b] {
                    choices.insert(n.to_string());
                }
                if rtxmfg::asi::fps_range(k).is_some() {
                    choices.insert("143.500000".into());
                    choices.insert("239.999999".into());
                }
            }
            for val in choices {
                let v = Values::from([(k.into(), val)]);
                emit(k, v.clone(), v)?;
            }
        }
    }
    println!("Checked {} selectable releases", seen.len());
    assert!(!seen.is_empty());
    out.flush()?;
    Ok(())
}

#[test]
fn selectable_releases_have_portable_defaults() -> Result<()> {
    write_cases(std::io::sink())
}

#[test]
#[ignore = "requires Node.js 24 and the recommendation service sources"]
fn desktop_and_service_validate_the_same_presets() -> Result<()> {
    let file = tempfile::NamedTempFile::new()?;
    write_cases(BufWriter::new(file.as_file()))?;
    let status = Command::new("node")
        .arg("recommendations/tests/check-preset-matrix.mjs")
        .arg(file.path())
        .status()?;
    anyhow::ensure!(
        status.success(),
        "service preset comparison failed: {status}"
    );
    Ok(())
}
