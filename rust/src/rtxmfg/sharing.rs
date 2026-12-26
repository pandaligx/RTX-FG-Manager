//! Replay an ASI installation using only an approved host filename and a
//! request for the optional bundle. Derive the input and files on the recipient.
use super::{asi, supplement};
use crate::{core, mfg_nightly, mfg_plugin, presets::Values, recommendation_presets::Action};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Install {
    pub host: String,
    pub supplement: bool,
}

pub fn supported(version: &str) -> bool {
    matches!(version, "1.7.3" | "1.8.0" | "1.8.1")
}

impl Install {
    pub fn entry(&self) -> Result<&'static str> {
        mfg_nightly::host_entry(&self.host).context("不支持此 OptiScaler 入口")
    }

    pub(crate) fn capture(
        target: &core::DeploymentTarget,
        record: &core::Record,
    ) -> Result<Option<Self>> {
        if !asi::applies(record) {
            return Ok(None);
        }
        let path = mfg_plugin::host_file(target)?;
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let host = mfg_nightly::HOST_ENTRIES
            .into_iter()
            .find(|entry| entry.eq_ignore_ascii_case(name))
            .context("不支持此 OptiScaler 入口")?;
        Ok(Some(Self {
            host: host.into(),
            supplement: supplement::installed_plan(record).is_some()
                || supplement::manual_location(target, record)?.is_some(),
        }))
    }

    pub(crate) fn validate(&self, scheme: &str, version: &str, entries: &[String]) -> Result<()> {
        ensure!(
            scheme == crate::rtxmfg_upgrade::SCHEME
                && entries == [mfg_plugin::ENTRY]
                && supported(version)
                && (!self.supplement || supplement::supported(version)),
            "此分享需要匹配的 MFG Unlocker 插件版本"
        );
        self.entry()?;
        Ok(())
    }

    pub(crate) fn plan(
        &self,
        target: &core::DeploymentTarget,
        version: &str,
        action: Action,
    ) -> Result<Option<supplement::Plan>> {
        if !action.installs() {
            let record =
                core::record(&target.directory)?.context("请先安装对应版本的 MFG Unlocker 插件")?;
            target.validate_record(&record)?;
            ensure!(
                asi::applies(&record),
                "请先安装对应版本的 MFG Unlocker 插件"
            );
        }
        if !self.supplement || !action.runtimes() {
            return Ok(None);
        }
        use supplement::Status;
        match supplement::inspect(target, version, true)? {
            Status::Native | Status::Installed => Ok(None),
            Status::Offer(plan) if action.installs() => Ok(Some(plan)),
            Status::Offer(_) => anyhow::bail!("补充帧生成需要同时勾选补丁方案"),
            Status::External => anyhow::bail!("已有 MFGUnlock-Streamline 文件，请先核对原来的补丁"),
            Status::Unsupported | Status::ExistingHost => {
                anyhow::bail!("当前游戏无法补充帧生成，请取消勾选运行库后重试")
            }
        }
    }
}

/// Copy only settings used by the active route. Never publish plugin names
/// read from free text, paths, menu language, key bindings or loading switches.
pub(crate) fn capture_defaults(current: &Values, defaults: &mut Values, version: &str) {
    if !supported(version) || !current.contains_key(asi::ENABLED) {
        return;
    }
    // These are the standalone generator's switches. Including a stale
    // standalone XeMFG value would request a second Intel runtime on apply.
    defaults.retain(|k, _| !k.starts_with("rtx_xemfg"));
    for field in asi::shared_fields() {
        if asi::visible(field.key, current)
            && let Some(value) = current.get(field.key)
            && asi::accepted(&field, value)
            && crate::recommendation_presets::supported(super::PROFILE, field.key, version)
        {
            defaults.insert(field.key.into(), field.default.into());
        }
    }
}

pub(crate) fn validate_values(values: &Values, version: &str) -> Result<()> {
    for (key, value) in values.iter().filter(|(k, _)| asi::local(k)) {
        ensure!(
            asi::shared_fields().any(|p| p.key == key && asi::accepted(&p, value)),
            "此版本不支持分享参数：{key}"
        );
    }
    super::validate_version(Some(version), values)
}
