//! A displayed project can have several releases. Keep the old scheme IDs in
//! receipts and player recipes, but never mix components from different builds.
use super::{Catalog, DELTA_041_SCHEME, DELTA_SCHEME, Package, Policy};
use crate::{rtxmfg_upgrade, upstream040};
use anyhow::{Context, Result, ensure};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub(crate) const STOCK_042: &str = "dlssg-0.4.2-stock-compat";
const MFG_161: &str = "mfg-unlocker-1.6.1-compat";

impl Package {
    pub fn release(&self) -> &str {
        self.upstream_version.as_deref().unwrap_or(&self.version)
    }

    pub fn release_label(&self) -> String {
        let v = self.release();
        if v == upstream040::BUGFIX2 {
            "0.4.3-bugfix2".into()
        } else if let Some((_, code)) = v.split_once("-B") {
            format!("B{code}")
        } else {
            v.trim_end_matches("-pipo").replace("+rtxfg.", " R")
        }
    }
}

impl Catalog {
    /// Group compatibility aliases only in the UI. Legacy installs and shares
    /// continue to resolve by their original scheme, including the 0.3.5 layout.
    pub fn project<'a>(&self, id: &'a str) -> &'a str {
        let parent = match id {
            DELTA_SCHEME => DELTA_041_SCHEME,
            STOCK_042 => upstream040::SCHEME,
            MFG_161 => rtxmfg_upgrade::SCHEME,
            _ => return id,
        };
        if self.is_installable(parent) {
            parent
        } else {
            id
        }
    }

    pub fn releases(&self, id: &str) -> Vec<&Package> {
        let parent = self.project(id);
        let mut items = Vec::new();
        for scheme in std::iter::once(parent).chain(
            [STOCK_042, MFG_161, DELTA_SCHEME]
                .into_iter()
                .filter(|&s| s != parent && self.project(s) == parent),
        ) {
            if !self.is_installable(scheme) {
                continue;
            }
            let Some(active) = self
                .packages
                .iter()
                .find(|p| p.scheme_id == scheme && !p.component)
            else {
                continue;
            };
            for pkg in std::iter::once(active).chain(
                self.history
                    .get(scheme)
                    .into_iter()
                    .flatten()
                    .filter_map(|g| g.first()),
            ) {
                if !items
                    .iter()
                    .any(|p: &&Package| p.release() == pkg.release())
                {
                    items.push(pkg);
                }
            }
        }
        items
    }

    pub fn release_package(&self, id: &str, version: &str) -> Option<&Package> {
        self.packages
            .iter()
            .find(|p| p.scheme_id == id && !p.component && p.release() == version)
            .or_else(|| self.previous(id, version)?.first())
    }

    fn previous(&self, id: &str, version: &str) -> Option<&Vec<Package>> {
        self.history
            .get(id)?
            .iter()
            .find(|group| group.first().is_some_and(|p| p.release() == version))
            .map(Arc::as_ref)
    }

    pub fn release_policy(&self, id: &str, version: &str) -> Option<Policy> {
        let policy = self.scheme_policies.get(id)?;
        let pkg = self.release_package(id, version)?;
        Some(crate::presets::policy_for_version(
            policy,
            Some(pkg.release()),
        ))
    }

    fn historical_view(&self, id: &str, packages: &[Package]) -> Option<Self> {
        // A scoped view exposes only one complete archive and its own policy.
        let policy = self.release_policy(id, packages.first()?.release())?;
        Some(Self {
            prefer_github: self.prefer_github,
            schema: self.schema,
            revision: self.revision.clone(),
            default_scheme: id.to_string(),
            sources: self.sources.clone(),
            packages: packages.to_vec(),
            scheme_policies: BTreeMap::from([(id.to_string(), policy)]),
            skipped_schemes: BTreeMap::new(),
            history: BTreeMap::new(),
        })
    }

    /// Callers that accept a fallback (old recommendations) compare the returned
    /// release to the requested one before presenting the installation action.
    pub fn for_release(&self, id: &str, version: &str) -> Cow<'_, Self> {
        self.previous(id, version)
            .and_then(|g| self.historical_view(id, g))
            .map(Cow::Owned)
            .unwrap_or(Cow::Borrowed(self))
    }

    pub(super) fn validate_history(&self) -> Result<()> {
        let mut count = 0;
        for (id, groups) in &self.history {
            ensure!(
                self.is_installable(id) && !groups.is_empty() && groups.len() <= 64,
                "Unknown or empty release history: {id}"
            );
            let mut versions = BTreeSet::from([self.selected(id).release()]);
            for group in groups {
                count += group.len();
                let p = group.first().context("Empty release")?;
                ensure!(
                    count <= 768
                        && !p.component
                        && versions.insert(p.release())
                        && group.iter().all(|other| other.scheme_id == *id
                            && other.release() == p.release()
                            && other.archive == p.archive
                            && other.sha256 == p.sha256
                            && other.bytes == p.bytes),
                    "Invalid or mixed release: {id} {}",
                    p.release()
                );
                self.historical_view(id, group)
                    .context("Unknown release policy")?
                    .validate_current()
                    .with_context(|| format!("Invalid history: {id} {}", p.release()))?;
            }
        }
        Ok(())
    }

    pub(super) fn retain_history(&mut self, baseline: &Self) {
        // Never resurrect an explicitly withdrawn project, or revive a replacement
        // with the same version but different bytes. Immutable archives only.
        self.history.retain(|id, _| {
            self.scheme_policies.contains_key(id)
                && self.packages.iter().any(|p| &p.scheme_id == id)
        });
        for id in baseline.scheme_policies.keys() {
            let older = baseline.history.get(id).map_or(&[][..], Vec::as_slice);
            if !self.is_installable(id) {
                continue;
            }
            let Some(active) = self
                .packages
                .iter()
                .find(|p| &p.scheme_id == id && !p.component)
            else {
                continue;
            };
            let mut seen = BTreeSet::from([active.release()]);
            let mut groups = Vec::new();
            // Explicit cloud-only releases are newer than this build's snapshot.
            // The server lists them newest first. Never change the active version.
            for group in self.history.get(id).into_iter().flatten() {
                if group.first().is_some_and(|p| seen.insert(p.release())) {
                    groups.push(group.clone());
                }
            }
            if let Some(base) = baseline
                .packages
                .iter()
                .find(|p| &p.scheme_id == id && !p.component)
                && seen.insert(base.release())
            {
                groups.push(Arc::new(
                    baseline
                        .packages
                        .iter()
                        .filter(|p| &p.scheme_id == id)
                        .cloned()
                        .collect(),
                ));
            }
            for group in older {
                if group.first().is_some_and(|p| seen.insert(p.release())) {
                    groups.push(group.clone());
                }
            }
            if groups.is_empty() {
                self.history.remove(id);
            } else {
                self.history.insert(id.clone(), groups);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_versions_have_a_complete_isolated_route() -> Result<()> {
        let c = crate::cloud::bundled();
        let mut count = 0;
        for project in c
            .schemes()
            .into_iter()
            .filter(|p| c.project(&p.scheme_id) == p.scheme_id)
        {
            for pkg in c.releases(&project.scheme_id) {
                let id = &pkg.scheme_id;
                let selected = c.for_release(id, pkg.release());
                assert_eq!(selected.selected(id).release(), pkg.release());
                let proxies = selected.proxies(id);
                assert!(!proxies.is_empty());
                for proxy in proxies {
                    assert!(!crate::cloud::download_files(&selected, id, 1, &[proxy])?.is_empty());
                }
                count += 1;
            }
        }
        assert!(count >= 37);
        let expected = ["0.4.3+rtxfg.1", "0.4.2+rtxfg.3", "0.4.1+rtxfg.2", "0.3.5"];
        assert_eq!(
            c.releases(DELTA_SCHEME)
                .iter()
                .map(|p| p.release())
                .collect::<Vec<_>>(),
            expected
        );
        Ok(())
    }

    #[test]
    fn rejects_cross_release_components() {
        let mut c = crate::cloud::bundled();
        let previous = c.history.get_mut(upstream040::SCHEME).unwrap();
        Arc::make_mut(&mut previous[0])[2].upstream_version = Some(upstream040::BUGFIX2.into());
        assert!(c.validate().is_err());
    }
}
