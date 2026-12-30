//! A local, non-serializable choice. Always derive it from the author's original
//! recipe, never from a previous conversion or from the main window's selection.
use super::Recipe;
use crate::{
    cloud, encore, presets,
    recommendation_presets::{self as params, MFG_161_COMPAT},
    runtime_files::{opti_accel, opti_streamline, yanyun},
    upstream040,
};
use anyhow::{Context, Result, ensure};
use std::path::Path;

#[derive(Debug)]
pub struct PatchPlan {
    pub recipe: Recipe,
    pub notices: Vec<&'static str>,
    archives: Vec<ArchiveStamp>,
}

#[derive(Debug, Eq, Ord, PartialEq, PartialOrd)]
struct ArchiveStamp {
    id: String,
    proxy: String,
    version: String,
    sha256: String,
    bytes: u64,
}

// Some releases ship their secondary entries and shared components in
// separate archives. A refresh of any one invalidates the user's preview.
fn archives(catalog: &cloud::Catalog, scheme: &str, version: &str) -> Vec<ArchiveStamp> {
    let view = catalog.for_release(scheme, version);
    let mut result = view
        .packages
        .iter()
        .filter(|p| p.scheme_id == scheme)
        .map(|p| ArchiveStamp {
            id: p.id.clone(),
            proxy: p.proxy.clone(),
            version: p.release().into(),
            sha256: p.sha256.clone(),
            bytes: p.bytes,
        })
        .collect::<Vec<_>>();
    result.sort_unstable();
    result
}

impl PatchPlan {
    pub fn select(
        original: &Recipe,
        catalog: &cloud::Catalog,
        scheme: &str,
        version: &str,
        game: &Path,
    ) -> Result<Self> {
        original.validate_public()?;
        // Early managers shared MFG 1.6.1 under the main project ID. Resolve
        // the very same version, without falling forward to a newer release.
        let scheme = if scheme == crate::rtxmfg_upgrade::SCHEME
            && version == "1.6.1"
            && catalog.release_package(scheme, version).is_none()
            && catalog.release_package(MFG_161_COMPAT, version).is_some()
        {
            MFG_161_COMPAT
        } else {
            scheme
        };
        ensure!(
            catalog.is_installable(&original.scheme)
                && catalog.is_installable(scheme)
                && catalog.project(&original.scheme) == catalog.project(scheme),
            "此方案已下架，不能自动替换为其他项目"
        );
        catalog
            .release_package(scheme, version)
            .context("此版本暂不可用，请选择其他版本。")?;
        let mut plan = Self {
            recipe: original.clone(),
            notices: Vec::new(),
            archives: archives(catalog, scheme, version),
        };
        // Never propagate a 4.3.64 request for a second Streamline directory.
        // Keep the original card intact so older clients can still read it.
        if let Some(asi) = &mut plan.recipe.mfg_asi {
            asi.supplement = false;
        }
        if original.scheme != scheme || original.patch_version != version {
            // Do not make malformed shares usable by trimming invalid data.
            if catalog
                .release_package(&original.scheme, &original.patch_version)
                .is_some()
            {
                original.validate(catalog)?;
            }
            plan.recipe.scheme = scheme.into();
            plan.recipe.patch_version = version.into();
            if !crate::rtxmfg::sharing::supported(version) {
                plan.recipe.mfg_asi = None;
            }
            let view = catalog.for_release(scheme, version);
            let allowed = view.proxies(scheme);
            if plan.recipe.entries.len() > view.selection_limit(scheme)
                && view.selection_limit(scheme) == 1
                && plan
                    .recipe
                    .entries
                    .iter()
                    .all(|name| allowed.contains(name))
            {
                let entry = plan
                    .recipe
                    .entries
                    .iter()
                    .find(|n| *n == "version.dll")
                    .unwrap_or(&plan.recipe.entries[0])
                    .clone();
                plan.recipe.entries = vec![entry];
                plan.notices
                    .push("此版本只支持一个 DLL 入口，已保留表中所示入口。");
            }
            if let Some(snapshot) = original.presets.as_ref() {
                let policy = catalog
                    .release_policy(scheme, version)
                    .context("未知方案")?;
                let context = presets::Context::new(scheme, &policy, game);
                plan.recipe.presets =
                    match convert_presets(snapshot, &original.patch_version, version, &context) {
                        Ok(p) => Some(p),
                        Err(_) => {
                            if scheme == encore::SCHEME
                                && encore::supports_280(Some(&original.patch_version))
                                && !encore::supports_280(Some(version))
                            {
                                plan.describe_encore_downgrade(snapshot, version);
                            }
                            plan.notices
                                .push("玩家参数无法完整转换，已停用参数。切回分享版可恢复。");
                            None
                        }
                    };
            }
            plan.adapt_runtimes();
        }
        if plan.recipe.entries == [crate::mfg_plugin::ENTRY]
            && !crate::rtxmfg::single_entry(Some(version))
        {
            plan.notices
                .push("该版本的 ASI 插件需要游戏目录中已有 OptiScaler。");
        }
        if plan.recipe.runtimes.is_none()
            && scheme == encore::SCHEME
            && encore::supports_200(Some(version))
        {
            plan.notices
                .push("这条早期分享没有运行库清单，安装补丁时会补齐 Encore 基础运行库。");
        }
        plan.recipe.validate(catalog)?;
        Ok(plan)
    }

    fn describe_encore_downgrade(&mut self, snapshot: &params::Snapshot, to: &str) {
        for (key, msg) in [
            ("smoothMotionLowLatency", "此版本不支持平滑动态低延迟。"),
            ("dlssgQuickWarmup", "此版本不能调整 DLSS-G 预热等待。"),
            ("fgFlowScale", "此版本不能调整运动估计分辨率。"),
        ] {
            if let Some(value) = snapshot.values.get(key)
                && encore::field(key).is_some_and(|field| {
                    !encore::field_available(field, Some(to)) && *value != field.default
                })
            {
                self.notices.push(msg);
            }
        }
        let key = "dlssWithoutGameDlssEngine";
        if let Some(engine) = snapshot.values.get(key)
            && !encore::value_available(key, engine, Some(to))
        {
            match engine.as_str() {
                "mwsr-quality" => self.notices.push("此版本不支持 MWSR 质量模式。"),
                "sgsr" => self.notices.push("此版本不支持 SGSR。"),
                _ => {}
            }
        }
    }

    /// A withdrawn share may still describe an exact, working installation.
    /// No archive, runtime download, or replacement is authorized in this case.
    pub fn installed_parameters(
        original: &Recipe,
        catalog: &cloud::Catalog,
        game: &crate::scanner::Game,
    ) -> Result<Self> {
        original.validate(catalog)?;
        ensure!(
            original.presets.is_some()
                && catalog
                    .release_package(&original.scheme, &original.patch_version)
                    .is_none(),
            "此版本暂不可用，请选择其他版本。"
        );
        let targets = game.deployment_targets();
        ensure!(!targets.is_empty(), "未找到游戏的部署目录");
        for target in &targets {
            let record =
                crate::core::record(&target.directory)?.context("请先安装当前方案再应用参数")?;
            target.validate_record(&record)?;
            ensure!(
                record.scheme_id.as_deref() == Some(&original.scheme)
                    && record
                        .upstream_version
                        .as_ref()
                        .or(record.payload_version.as_ref())
                        == Some(&original.patch_version)
                    && crate::core::status_at(target).starts_with("已部署"),
                "此版本暂不可用，请选择其他版本。"
            );
        }
        Ok(Self {
            recipe: original.clone(),
            notices: vec!["分享版已停止下载。本机已安装相同版本，可单独应用参数。"],
            archives: Vec::new(),
        })
    }

    pub fn can_install(&self) -> bool {
        !self.archives.is_empty()
    }

    /// Refuse a refreshed or withdrawn package instead of falling through to
    /// Catalog::selected's project default while a confirmation is open.
    pub fn check_catalog(&self, catalog: &cloud::Catalog) -> Result<()> {
        ensure!(
            catalog
                .release_package(&self.recipe.scheme, &self.recipe.patch_version)
                .is_some()
                == self.can_install()
                && (!self.can_install()
                    || archives(catalog, &self.recipe.scheme, &self.recipe.patch_version)
                        == self.archives),
            "补丁清单已变化，请重新选择版本。"
        );
        self.recipe.validate(catalog)
    }

    fn adapt_runtimes(&mut self) {
        let recipe = &mut self.recipe;
        let version = &recipe.patch_version;
        let legacy_mfg = recipe.scheme == MFG_161_COMPAT;
        let mut omitted = false;
        if legacy_mfg {
            omitted = recipe.neural_runtime == "310.9.16";
            recipe.neural_runtime = "none".into();
        }
        if let Some(snapshot) = &mut recipe.runtimes {
            let mut bundled = false;
            snapshot.components.retain_mut(|component| {
                if component.source == "patch" {
                    // Private files come from the selected, hash-verified archive.
                    // Encore's optional Intel group also records an explicit opt-in;
                    // keep it AND its prepared/installed version checks.
                    if recipe.scheme == encore::SCHEME
                        && matches!(component.kind.as_str(), "xess" | "xess_fg" | "xell")
                    {
                        return true;
                    }
                    bundled = true;
                    return false;
                }
                let keep = match component.kind.as_str() {
                    opti_accel::KIND if opti_accel::supported_version(version) => {
                        component.package_version = Some(version.clone());
                        component.versions = vec![version.clone()];
                        self.notices.push("已匹配所选版本的 SR/RR 加速包。");
                        true
                    }
                    opti_accel::KIND => false,
                    opti_streamline::KIND => recipe.scheme == crate::optiscaler_nr::SCHEME,
                    crate::runtime_files::renodx::KIND => {
                        recipe.scheme == crate::mfg_unlock::SCHEME
                    }
                    yanyun::KIND => {
                        yanyun::supports_scheme(&recipe.scheme, version)
                            && yanyun::version_entry(&recipe.entries)
                    }
                    "encorefg" => {
                        recipe.scheme == encore::SCHEME && encore::supports_200(Some(version))
                    }
                    "nr" => !legacy_mfg,
                    "xess_fg" | "xell" => {
                        component.source != "managed"
                            || (!legacy_mfg && !recipe.entries.iter().any(|e| e.ends_with(".asi")))
                    }
                    _ => true,
                };
                omitted |= !keep;
                keep
            });
            if bundled {
                self.notices.push("补丁自带的运行库随所选版本安装。");
            }
        }
        if omitted {
            self.notices
                .push("所选版本不支持部分运行库，已排除这些组件。");
        }
    }
}

fn convert_presets(
    original: &params::Snapshot,
    from: &str,
    to: &str,
    context: &presets::Context,
) -> Result<params::Snapshot> {
    let mut result = if semver::Version::parse(to)? < semver::Version::parse(from)? {
        // On downgrade omit unsupported defaults. Never reinterpret a changed
        // field or translate between unrelated configuration formats.
        ensure!(
            original.profile == context.profile
                || (upstream040::is_modern(&original.profile)
                    && upstream040::is_modern(&context.profile)),
            "分享参数属于其他方案或不支持的配置协议"
        );
        let mut result = original.clone();
        result.profile.clone_from(&context.profile);
        let mut accepted = presets::parameters(&context.profile);
        if context.profile == crate::rtxmfg::PROFILE {
            accepted.extend(crate::rtxmfg::asi::shared_fields());
        }
        let encore_defaults =
            (context.profile == encore::PROFILE).then(|| encore::defaults_for_version(Some(to)));
        let source_defaults = match context.profile.as_str() {
            encore::PROFILE => Some(encore::defaults_for_version(Some(from))),
            crate::optiscaler_nr::PROFILE => {
                Some(presets::defaults(&context.profile, &presets::Values::new()))
            }
            _ => None,
        };
        for (key, value) in &original.values {
            if !params::supported(&context.profile, key, to)
                || !accepted.iter().any(|p| p.key == key)
                || (encore_defaults.is_some() && !encore::value_available(key, value, Some(to)))
            {
                ensure!(
                    original.defaults.get(key) == Some(value)
                        && source_defaults
                            .as_ref()
                            .is_none_or(|d| d.get(key) == Some(value)),
                    "此版本不支持分享参数：{key}"
                );
                result.values.remove(key);
                result.defaults.remove(key);
            } else if let Some(defaults) = &encore_defaults
                && !encore::value_available(key, &result.defaults[key], Some(to))
            {
                result
                    .defaults
                    .insert(key.clone(), defaults.get(key).context("未知方案")?.clone());
            }
        }
        result
    } else {
        original.convert_to(&context.scheme, from, to)?
    };
    result.validate(&context.scheme, to)?;
    ensure!(
        !context.normalize(&mut result.values),
        "此游戏不支持分享中的部分参数，请手动调整后应用"
    );
    context.validate_installed(Some(to), &result.values)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{recommendation_runtimes as runtime, rtxmfg, rtxmfg_upgrade};

    #[test]
    fn early_encore_without_manifest_notifies_recipient() -> Result<()> {
        let mut r = share(encore::SCHEME, "2.7.0");
        r.runtimes = None;
        r.neural_runtime = "none".into();
        let p = pick(&r, &r.scheme, &r.patch_version)?;
        assert!(
            p.notices
                .iter()
                .any(|s| s.contains("Encore") && s.contains("运行库"))
        );
        Ok(())
    }

    #[test]
    fn explicit_intel_runtime_selection_survives_but_legacy_nr_does_not() {
        let mut recipe = share(encore::SCHEME, "2.7.0");
        recipe.neural_runtime = "none".into();
        let entry = |kind: &str, src: &str| runtime::Component {
            kind: kind.into(),
            versions: vec!["1.0.0".into()],
            source: src.into(),
            package_version: None,
        };
        let expected = vec![
            entry("xess", "patch"),
            entry("xess_fg", "patch"),
            entry("xell", "patch"),
        ];
        recipe.runtimes = Some(runtime::Snapshot {
            schema: 1,
            components: expected.clone(),
        });
        let mut p = PatchPlan {
            recipe,
            notices: vec![],
            archives: vec![],
        };
        p.adapt_runtimes();
        assert_eq!(p.recipe.runtimes.unwrap().components, expected);
        let mut recipe = share(MFG_161_COMPAT, "1.6.1");
        recipe.neural_runtime = "none".into();
        let expected = vec![entry("sr", "game")];
        let mut fields = expected.clone();
        fields.push(entry("nr", "game"));
        recipe.runtimes = Some(runtime::Snapshot {
            schema: 1,
            components: fields,
        });
        let mut p = PatchPlan {
            recipe,
            notices: vec![],
            archives: vec![],
        };
        p.adapt_runtimes();
        assert_eq!(p.recipe.runtimes.unwrap().components, expected);
        assert!(!p.notices.is_empty());
    }

    fn share(id: &str, version: &str) -> Recipe {
        let mut r = super::super::tests::card("RTX 3060", "", 0).content;
        r.scheme = id.into();
        r.patch_version = version.into();
        r.entries = vec!["version.dll".into()];
        r
    }

    fn pick(r: &Recipe, id: &str, version: &str) -> Result<PatchPlan> {
        PatchPlan::select(r, &cloud::bundled(), id, version, Path::new("Game.exe"))
    }

    fn component(kind: &str, file: &str, package: &str) -> runtime::Snapshot {
        runtime::Snapshot {
            schema: 1,
            components: vec![runtime::Component {
                kind: kind.into(),
                versions: vec![file.into()],
                source: "managed".into(),
                package_version: Some(package.into()),
            }],
        }
    }

    #[test]
    fn encore280_and_opti19_require_support_before_sending_new_settings() -> Result<()> {
        use super::super::tests::{mock_service, online_test_client};
        use serde_json::json;
        let data = tempfile::tempdir()?;
        let mut e = share(encore::SCHEME, "2.8.0");
        e.presets = Some(params::Snapshot {
            schema: 1,
            profile: encore::PROFILE.into(),
            values: [("fgFlowScale".into(), "50".into())].into(),
            defaults: [("fgFlowScale".into(), "100".into())].into(),
        });
        let mut o = share(crate::optiscaler_nr::SCHEME, "0.10.19");
        o.runtimes = Some(component(opti_accel::KIND, "0.10.19", "0.10.19"));
        let mut settings = share(crate::optiscaler_nr::SCHEME, "0.10.19");
        settings.presets = Some(params::Snapshot {
            schema: 1,
            profile: crate::optiscaler_nr::PROFILE.into(),
            values: [("ampere_mfg_mode".into(), "Internal".into())].into(),
            defaults: [("ampere_mfg_mode".into(), "External".into())].into(),
        });
        let old = json!({"playerCards":2,"encore270":1,"optiAccel":1,"opti01017":1});
        let new = json!({"playerCards":2,"encore270":1,"optiAccel":1,"opti01017":1,
            "encore280":1,"opti01019":1});
        for (card, reason) in [
            (&e, "Encore 2.8"),
            (&o, "SR/RR"),
            (&settings, "OptiScaler 0.10.19"),
        ] {
            let (origin, worker) = mock_service(vec![(200, old.clone()), (200, new.clone())]);
            let client = online_test_client(data.path(), origin);
            let err = client.check_share_service(card).expect_err("legacy server");
            assert!(err.to_string().contains(reason), "{err}");
            let payload = client.check_share_service(card)?;
            assert_eq!(payload.presets, card.presets);
            assert_eq!(payload.runtimes, card.runtimes);
            for request in worker.join().unwrap() {
                assert!(request.starts_with("GET /v1/capabilities "));
                assert!(request.contains("application/vnd.rtxfg.encore280+json"));
                assert!(request.contains("application/vnd.rtxfg.opti01019+json"));
            }
        }
        let (origin, worker) = mock_service(vec![(200, old.clone()), (200, old)]);
        let client = online_test_client(data.path(), origin);
        e.patch_version = "2.7.0".into();
        e.cpu_model = "RTXFG test CPU".into();
        if let Some(s) = &mut e.presets {
            s.values = [("tf_mode".into(), "4".into())].into();
            s.defaults = [("tf_mode".into(), "game".into())].into();
        }
        o.patch_version = "0.10.17".into();
        o.runtimes = Some(component(opti_accel::KIND, "0.10.17", "0.10.17"));
        assert_eq!(client.check_share_service(&e)?.presets, e.presets);
        assert_eq!(client.check_share_service(&o)?.runtimes, o.runtimes);
        assert_eq!(worker.join().unwrap().len(), 2);
        Ok(())
    }

    #[test]
    fn recipe_release_asi_distinguishes_external_and_bundled_hosts() -> Result<()> {
        let id = rtxmfg_upgrade::SCHEME;
        let mut r = share(id, "1.8.0");
        r.entries = vec![crate::mfg_plugin::ENTRY.into()];
        for (scheme, version, external) in [
            (MFG_161_COMPAT, "1.6.1", true),
            (id, "1.7.2", true),
            (id, "1.7.3", false),
            (id, "1.8.1", false),
        ] {
            let plan = pick(&r, scheme, version)?;
            assert_eq!(plan.recipe.entries, r.entries);
            assert_eq!(
                plan.notices.iter().any(|n| n.contains("已有 OptiScaler")),
                external
            );
        }
        r.entries = (0..7).map(|n| format!("entry{n}.dll")).collect();
        assert!(
            r.validate_public()
                .unwrap_err()
                .to_string()
                .contains("6 个 DLL")
        );
        Ok(())
    }

    #[test]
    fn recipe_release_round_trip_is_exact_and_does_not_cross_projects() -> Result<()> {
        for (id, from, to) in [
            (
                upstream040::PIPO_SCHEME,
                "0.4.2-pipo",
                upstream040::PIPO_045,
            ),
            (rtxmfg_upgrade::SCHEME, "1.7.2", "1.8.1"),
            (rtxmfg_upgrade::SCHEME, "1.7.2", "1.8.2"),
        ] {
            let mut r = share(id, from);
            r.entries.insert(0, "dxgi.dll".into());
            let saved = serde_json::to_value(&r)?;
            let selected = pick(&r, id, to)?;
            assert_eq!(selected.recipe.entries, ["version.dll"]);
            assert!(!selected.notices.is_empty());
            let catalog = cloud::bundled();
            selected.check_catalog(&catalog)?;
            // A historical selection pins its own archive, not the first
            // release listed on today's main channel.
            let mut catalog = catalog.for_release(id, to).into_owned();
            selected.check_catalog(&catalog)?;
            catalog
                .packages
                .iter_mut()
                .find(|p| p.scheme_id == id && p.release() == to && !p.component)
                .unwrap()
                .sha256 = "0".repeat(64);
            assert!(selected.check_catalog(&catalog).is_err());
            assert_eq!(saved, serde_json::to_value(&pick(&r, id, from)?.recipe)?);
            assert!(pick(&r, id, "9.9.9").is_err());
            assert!(pick(&r, encore::SCHEME, "2.7.0").is_err());
        }
        let mut other = cloud::bundled();
        let mut card = share(encore::SCHEME, "2.7.0");
        card.entries = vec!["dinput8.dll".into()];
        let selected = pick(&card, encore::SCHEME, "2.7.0")?;
        let latest = pick(&card, encore::SCHEME, "2.8.0")?;
        other
            .packages
            .iter_mut()
            .find(|p| p.scheme_id == encore::SCHEME && p.proxy == "dinput8.dll")
            .expect("Encore dinput8.dll")
            .bytes += 1;
        assert!(latest.check_catalog(&other).is_err());
        selected.check_catalog(&other)?;
        let mut historical = other.for_release(encore::SCHEME, "2.7.0").into_owned();
        historical
            .packages
            .iter_mut()
            .find(|p| p.scheme_id == encore::SCHEME && p.proxy == "dinput8.dll")
            .expect("historical Encore dinput8.dll")
            .bytes += 1;
        assert!(selected.check_catalog(&historical).is_err());
        Ok(())
    }
    #[test]
    fn encore280_switching_restarts_from_original_and_rejects_false_defaults() -> Result<()> {
        let id = encore::SCHEME;
        let mut r = share(id, "2.8.0");
        let mut s = params::Snapshot {
            schema: 1,
            profile: encore::PROFILE.into(),
            values: [
                ("tf_mode".into(), "4".into()),
                ("fgFlowScale".into(), "100".into()),
                ("dlssgQuickWarmup".into(), "1".into()),
                ("smoothMotionLowLatency".into(), "0".into()),
                ("dlssWithoutGameDlssEngine".into(), "dlss".into()),
            ]
            .into(),
            defaults: Default::default(),
        };
        s.defaults = s.values.clone();
        s.defaults.insert("tf_mode".into(), "game".into());
        r.presets = Some(s.clone());
        let downgraded = pick(&r, id, "2.7.0")?.recipe.presets.unwrap();
        assert_eq!(downgraded.values.len(), 2);
        assert_eq!(downgraded.values["tf_mode"], "4");
        for (key, value) in [
            ("dlssWithoutGameDlssEngine", "mwsr-quality"),
            ("dlssWithoutGameDlssEngine", "sgsr"),
            ("dlssgQuickWarmup", "0"),
            ("smoothMotionLowLatency", "1"),
            ("fgFlowScale", "33"),
        ] {
            let mut changed = s.clone();
            changed.values.insert(key.into(), value.into());
            r.presets = Some(changed.clone());
            let old = pick(&r, id, "2.7.0")?;
            assert!(old.recipe.presets.is_none(), "{key}");
            assert!(old.notices.iter().any(|n| n.contains("参数")));
            let detail = match (key, value) {
                ("dlssgQuickWarmup", _) => "预热",
                ("smoothMotionLowLatency", _) => "低延迟",
                ("fgFlowScale", _) => "运动估计",
                (_, "mwsr-quality") => "MWSR",
                _ => "SGSR",
            };
            assert!(old.notices.iter().any(|n| n.contains(detail)), "{key}");
            assert_eq!(pick(&r, id, "2.8.0")?.recipe.presets, Some(changed.clone()));
            changed.defaults.insert(key.into(), value.into());
            r.presets = Some(changed);
            assert!(pick(&r, id, "2.7.0")?.recipe.presets.is_none(), "{key}");
        }
        Ok(())
    }
    #[test]
    fn recipe_release_old_mfg_identity_preserves_compatible_settings() -> Result<()> {
        let id = rtxmfg_upgrade::SCHEME;
        let mut r = share(id, "1.6.1");
        r.presets = Some(params::Snapshot {
            profile: rtxmfg::PROFILE.into(),
            schema: 1,
            values: [("rtx_mode".into(), "3".into())].into(),
            defaults: [("rtx_mode".into(), "2".into())].into(),
        });
        let old = pick(&r, id, "1.6.1")?;
        assert_eq!(old.recipe.scheme, MFG_161_COMPAT);
        assert_eq!(old.recipe.presets, r.presets);
        let mut new = pick(&old.recipe, id, "1.8.1")?.recipe;
        assert_eq!(new.presets, r.presets);
        new.neural_runtime = "310.9.16".into();
        let downgraded = pick(&new, MFG_161_COMPAT, "1.6.1")?;
        assert_eq!(downgraded.recipe.neural_runtime, "none");
        assert!(!downgraded.notices.is_empty());
        Ok(())
    }

    #[test]
    fn asi_share_preserves_host_and_portable_values_only_on_compatible_releases() -> Result<()> {
        let id = rtxmfg_upgrade::SCHEME;
        let mut r = share(id, "1.8.1");
        r.entries = vec![crate::mfg_plugin::ENTRY.into()];
        r.mfg_asi = Some(rtxmfg::sharing::Install {
            host: "dbghelp.dll".into(),
            supplement: true,
        });
        r.presets = Some(params::Snapshot {
            profile: rtxmfg::PROFILE.into(),
            schema: 1,
            values: [
                ("rtx_asi_output".into(), "XeFG".into()),
                ("rtx_asi_xefg".into(), "3".into()),
                ("rtx_asi_xe_dynamic".into(), "true".into()),
                ("rtx_asi_xe_target".into(), "143.5".into()),
            ]
            .into(),
            defaults: [
                "rtx_asi_output",
                "rtx_asi_xefg",
                "rtx_asi_xe_dynamic",
                "rtx_asi_xe_target",
            ]
            .map(|key| (key.into(), "auto".into()))
            .into(),
        });
        let v180 = pick(&r, id, "1.8.0")?.recipe;
        for version in ["1.8.0", "1.8.1", "1.8.2"] {
            let picked = pick(&r, id, version)?.recipe;
            let info = picked.mfg_asi.unwrap();
            assert_eq!(info.host, "dbghelp.dll");
            assert!(!info.supplement);
            assert_eq!(picked.presets, r.presets);
        }
        assert!(r.mfg_asi.as_ref().unwrap().supplement);
        assert_eq!(v180.presets, r.presets);
        let v173 = pick(&r, id, "1.7.3")?;
        let host = v173.recipe.mfg_asi.unwrap();
        assert_eq!(host.host, "dbghelp.dll");
        assert!(!host.supplement);
        let earlier = pick(&r, id, "1.7.2")?;
        assert!(earlier.recipe.mfg_asi.is_none());
        assert!(earlier.recipe.presets.is_none());
        for (key, value) in [
            ("rtx_asi_xe_target", "1000.01"),
            ("rtx_asi_language", "en"),
            ("rtx_asi_plugins", "false"),
            ("rtx_asi_input", "MFGUnlocker"),
            ("rtx_asi_provider", "custom"),
        ] {
            let mut bad = r.clone();
            let settings = bad.presets.as_mut().unwrap();
            settings.values.insert(key.into(), value.into());
            settings.defaults.insert(key.into(), "auto".into());
            assert!(bad.validate(&cloud::bundled()).is_err(), "{key}");
        }
        let mut invalid = r.clone();
        invalid.entries = vec!["version.dll".into()];
        assert!(invalid.validate_public().is_err());
        invalid = r.clone();
        invalid.mfg_asi = None;
        assert!(invalid.validate_public().is_err());
        r.mfg_asi.as_mut().unwrap().host = "unsupported.dll".into();
        assert!(r.validate_public().is_err());
        Ok(())
    }

    #[test]
    fn recipe_release_only_drops_unsupported_defaults() -> Result<()> {
        let id = encore::SCHEME;
        let mut r = share(id, "2.7.0");
        let mut params = params::Snapshot {
            profile: encore::PROFILE.into(),
            schema: 1,
            values: [
                ("tf_mode".into(), "3".into()),
                ("presentOpticalFlow".into(), "game".into()),
            ]
            .into(),
            defaults: [
                ("tf_mode".into(), "game".into()),
                ("presentOpticalFlow".into(), "game".into()),
            ]
            .into(),
        };
        r.presets = Some(params.clone());
        for to in ["2.2.0", "2.1.0", "2.0.1"] {
            let p = pick(&r, id, to)?.recipe.presets.unwrap();
            assert_eq!(p.values["tf_mode"], "3");
            assert!(!p.values.contains_key("presentOpticalFlow"));
        }
        params
            .defaults
            .insert("presentOpticalFlow".into(), "encore".into());
        r.presets = Some(params.clone());
        let p = pick(&r, id, "2.2.0")?;
        assert!(p.recipe.presets.is_none());
        assert!(p.notices.iter().any(|n| n.contains("参数")));
        assert_eq!(pick(&r, id, "2.7.0")?.recipe.presets, Some(params));
        Ok(())
    }

    #[test]
    fn opti19_share_downgrade_does_not_reinterpret_internal_as_external() -> Result<()> {
        use crate::optiscaler_nr::{PROFILE, SCHEME};
        let mut card = share(SCHEME, "0.10.19");
        let defaults: presets::Values = [
            ("ampere_mfg_mode".into(), "External".into()),
            ("opti_mfg_unlock".into(), "auto".into()),
            ("opti_mfg_device".into(), "auto".into()),
            ("ampere_mfg_frames".into(), "3".into()),
            ("opti_dlssg_ratio".into(), "auto".into()),
            ("fg_input".into(), "auto".into()),
        ]
        .into();
        let mut snapshot = params::Snapshot {
            schema: 1,
            profile: PROFILE.into(),
            values: defaults.clone(),
            defaults,
        };
        snapshot.values.insert("fg_input".into(), "fsrfg".into());
        card.presets = Some(snapshot.clone());
        let fallback = pick(&card, SCHEME, "0.10.17")?.recipe.presets.unwrap();
        assert_eq!(
            fallback.values,
            presets::Values::from([("fg_input".into(), "fsrfg".into())])
        );
        snapshot
            .values
            .insert("ampere_mfg_mode".into(), "Internal".into());
        card.presets = Some(snapshot.clone());
        let downgrade = pick(&card, SCHEME, "0.10.17")?;
        assert!(downgrade.recipe.presets.is_none() && !downgrade.notices.is_empty());
        assert_eq!(
            pick(&card, SCHEME, "0.10.19")?.recipe.presets,
            Some(snapshot.clone())
        );
        snapshot
            .defaults
            .insert("ampere_mfg_mode".into(), "Internal".into());
        card.presets = Some(snapshot);
        assert!(pick(&card, SCHEME, "0.10.17")?.recipe.presets.is_none());
        Ok(())
    }

    #[test]
    fn recipe_release_runtime_package_follows_choice_without_changing_game_versions() -> Result<()>
    {
        let id = crate::optiscaler_nr::SCHEME;
        let mut r = share(id, "0.10.16");
        r.entries = vec!["dxgi.dll".into()];
        let mut s = component(opti_accel::KIND, "0.10.16", "0.10.16");
        s.components.push(runtime::Component {
            kind: "sr".into(),
            source: "game".into(),
            versions: vec!["310.9.16".into()],
            package_version: None,
        });
        r.runtimes = Some(s.clone());
        for version in ["0.10.17", "0.10.19", "0.10.11"] {
            let new = pick(&r, id, version)?.recipe.runtimes.unwrap();
            assert_eq!(new.components[0].package_version.as_deref(), Some(version));
            assert_eq!(new.components[0].versions, [version]);
            assert_eq!(new.components[1], s.components[1]);
        }
        assert_eq!(pick(&r, id, "0.10.16")?.recipe.runtimes, Some(s));
        let mut game = share(upstream040::SCHEME, "0.4.2");
        game.runtimes = Some(component(
            yanyun::KIND,
            yanyun::RUNTIME_VERSION,
            yanyun::KIT_VERSION,
        ));
        assert!(
            pick(&game, &game.scheme, upstream040::BUGFIX2)?
                .recipe
                .runtimes
                .unwrap()
                .has_yanyun()
        );
        let incompatible = pick(&game, &game.scheme, "0.4.1")?;
        assert!(incompatible.recipe.runtimes.unwrap().components.is_empty());
        assert!(!incompatible.notices.is_empty());
        Ok(())
    }
}
