//! The version menu belongs to the detail view. Opening a share is read-only;
//! the main window's per-game choice changes only through the install action.
use super::*;

impl Recommendations {
    pub(super) fn inspect_retired_install(&self, generation: u64, cx: &mut Context<Self>) {
        let Some(card) = &self.preview else { return };
        let source = &card.content;
        if source.presets.is_none()
            || self
                .catalog
                .release_package(&source.scheme, &source.patch_version)
                .is_some()
        {
            return;
        }
        let (recipe, catalog, game) = (source.clone(), self.catalog.clone(), self.game.clone());
        cx.spawn(async move |this, cx| {
            let result = smol::unblock(move || {
                rec::PatchPlan::installed_parameters(&recipe, &catalog, &game)
            })
            .await;
            if let Ok(plan) = result {
                let _ = this.update(cx, |view, cx| {
                    if view.preview_generation == generation
                        && view.mode == Mode::Preview
                        && plan.check_catalog(&view.catalog).is_ok()
                    {
                        view.patch_plan = Ok(plan);
                        view.selected_parts = [false, true, false];
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    pub(super) fn reset_patch_choice(&mut self, cx: &mut Context<Self>) {
        let Some(card) = &self.preview else { return };
        let source = &card.content;
        self.patch_plan = rec::PatchPlan::select(
            source,
            &self.catalog,
            &source.scheme,
            &source.patch_version,
            self.game.exe.as_ref(),
        )
        .map_err(|e| e.to_string());
        self.selected_parts = [true; 3];
        self.inspect_runtime_plan(cx);
    }

    fn pick_patch(&mut self, scheme: &str, version: &str, generation: u64, cx: &mut Context<Self>) {
        if self.mode != Mode::Preview
            || self.busy
            || self.operation_busy
            || self.preview_generation != generation
        {
            return;
        }
        let Some(card) = &self.preview else { return };
        if card.content.patch_version == version
            && card.content.scheme == scheme
            && self.catalog.release_package(scheme, version).is_none()
        {
            self.reset_patch_choice(cx);
            cx.notify();
            return;
        }
        match rec::PatchPlan::select(
            &card.content,
            &self.catalog,
            scheme,
            version,
            self.game.exe.as_ref(),
        ) {
            Ok(plan) => {
                if self.patch_plan.as_ref().is_ok_and(|p| !p.can_install()) {
                    self.selected_parts = [true; 3];
                }
                self.patch_plan = Ok(plan);
                self.message.clear();
                self.inspect_runtime_plan(cx);
            }
            Err(e) => self.message = self.t(&e.to_string()),
        }
        cx.notify();
    }

    pub(super) fn patch_picker(
        &self,
        active: &rec::Recipe,
        label: &str,
        cx: &Context<Self>,
    ) -> AnyElement {
        let Some(card) = self.preview.as_ref() else {
            return div().into_any_element();
        };
        let source = &card.content;
        let mut items = self
            .catalog
            .releases(&source.scheme)
            .into_iter()
            .enumerate()
            .map(|(i, p)| {
                let original = source.patch_version == p.release();
                // Some compatibility aliases also exist in the main project's history.
                // Keep the author's original install ID on a round trip.
                let scheme = if original
                    && self
                        .catalog
                        .release_package(&source.scheme, &source.patch_version)
                        .is_some()
                {
                    source.scheme.clone()
                } else {
                    p.scheme_id.clone()
                };
                let mut text = p.release_label();
                if original {
                    text.push_str(&format!("  {}", self.t("分享版")));
                }
                if i == 0 {
                    text.push_str(&format!("  {}", self.t("最新版")));
                }
                (
                    scheme,
                    p.release().to_owned(),
                    text,
                    p.release() == active.patch_version,
                    false,
                )
            })
            .collect::<Vec<_>>();
        if !items.iter().any(|item| item.1 == source.patch_version) {
            items.push((
                source.scheme.clone(),
                source.patch_version.clone(),
                format!("{}  {}", source.patch_version, self.t("分享版")),
                source.patch_version == active.patch_version,
                true,
            ));
        }
        let catalog = self.catalog.clone();
        let original_entries = source.entries.clone();
        let incompatible = self.t("入口不兼容");
        let view = cx.entity().downgrade();
        let generation = self.preview_generation;
        let tag = if self.patch_plan.is_err() {
            self.t("不可用")
        } else if source.patch_version == active.patch_version {
            self.t("分享版")
        } else if items.first().is_some_and(|item| item.3) {
            self.t("最新版")
        } else {
            String::new()
        };
        let title = if tag.is_empty() {
            label.to_string()
        } else {
            format!("{label}  {tag}")
        };
        self.button("recipe-patch-release", &title, cx)
            .accessibility_label(format!("{} {title}", self.t("补丁版本")))
            .icon(IconName::ChevronDown)
            .disabled(
                self.busy
                    || self.operation_busy
                    || items.is_empty()
                    || (items.len() == 1 && items[0].3 && self.patch_plan.is_ok()),
            )
            .outline()
            .dropdown_menu_with_anchor(Anchor::BottomRight, move |mut menu, window, _| {
                menu = menu.min_w(window.rem_size() * 13.);
                for (scheme, version, label, checked, retired) in &items {
                    let invalid = !retired && {
                        let supported = catalog.for_release(scheme, version).proxies(scheme);
                        original_entries
                            .iter()
                            .any(|entry| !supported.contains(entry))
                    };
                    let label = if invalid {
                        format!("{label}  {incompatible}")
                    } else {
                        label.clone()
                    };
                    let (view, scheme, version) = (view.clone(), scheme.clone(), version.clone());
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .disabled(invalid)
                            .checked(*checked)
                            .on_click(move |_, _, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    this.pick_patch(&scheme, &version, generation, cx)
                                });
                            }),
                    );
                }
                menu
            })
            .into_any_element()
    }
}
