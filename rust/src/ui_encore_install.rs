//! Per-install components and first-install engines, separate from the preset editor.
use super::*;
use crate::controller::{DlssgInstallOption, NativeSelections};
use rtx_fg_manager::encore_install::{Frames, Reconstruction};
use rtx_fg_manager::runtime_files::{NativeComponent, label as runtime_label};
impl Manager {
    pub(super) fn patch_install_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plan) = &self.c.patch_install_plan else {
            self.c.confirm = None;
            return;
        };
        let choices = Rc::new(RefCell::new(plan.choices.clone()));
        let dlssg_options = plan.dlssg_options.clone();
        let opti_options = plan.opti_options.clone();
        let selected_native = Rc::new(RefCell::new(NativeSelections::for_dialog(&dlssg_options)));
        let title = match (
            plan.choices.is_empty(),
            dlssg_options.is_empty(),
            opti_options.is_empty(),
        ) {
            (true, false, true) if dlssg_options.iter().all(|o| o.mfg.is_some()) => {
                "MFG Unlocker 安装选项"
            }
            (true, false, true) if dlssg_options.iter().all(|o| o.renodx.is_some()) => {
                "MFG Unlock 安装选项"
            }
            (true, false, true)
                if dlssg_options
                    .iter()
                    .all(|o| o.renodx.is_none() && o.mfg.is_none()) =>
            {
                "Dlssg_for_sm86 安装选项"
            }
            (false, true, true) => "Encore 安装选项",
            _ => "补丁安装选项",
        };
        let owner = cx.entity().downgrade();
        let language = self.c.tr.language.clone();
        let width = (window.viewport_size().width - px(60.)).min(window.rem_size() * 49.);
        let height = (window.viewport_size().height - window.rem_size() * 16.).max(px(150.));
        self.c.confirm = None;
        self.dialog_active = true;
        window.open_dialog(cx,move|dialog,_,cx|{
            let tr=i18n::Translator::new(&language);
            let mut body=div().id("patch-install-plan").v_flex().gap_3().max_h(height).overflow_y_scroll().text_sm();
            for (index,choice) in choices.borrow().iter().enumerate() {
                let mut row=div().v_flex().gap_2().pb_3().border_b_1().border_color(cx.theme().border)
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(choice.name.clone()))
                    .child(div().text_xs().text_color(cx.theme().muted_foreground).whitespace_normal().child(choice.exe.clone()));
                if choice.needs_frames {
                    let mut buttons=div().h_flex().flex_wrap().gap_1();
                    for (n,frame,label) in [(0,Frames::None,"不启用"),(1,Frames::SmoothMotion,"Smooth Motion"),(2,Frames::Dlss,"DLSS-G"),(3,Frames::Xefg,"XeFG")] {
                        let selections=choices.clone();
                        buttons=buttons.child(Button::new(SharedString::from(format!("engine-fg-{index}-{n}"))).small()
                            .focus_ring(crate::ui_focus::visible(cx)).label(tr.t(label)).selected(choice.frames==Some(frame))
                            .disabled(frame==Frames::Dlss&&!choice.dlss_fg_available)
                            .on_click(move|_,window,_|{selections.borrow_mut()[index].frames=Some(frame);window.refresh();}));
                    }
                    row=row.child(tr.t("帧生成")).child(buttons);
                    if !choice.dlss_fg_available {row=row.child(div().text_xs().text_color(cx.theme().muted_foreground).child(tr.t("检测到原生帧生成或文件冲突，新增 DLSS-G 暂不可用；保留原文件，可选择其他引擎。")));}
                } else {row=row.child(div().text_xs().child(tr.t("保留游戏原生帧生成")));}
                if choice.needs_reconstruction {
                    let mut buttons=div().h_flex().flex_wrap().gap_1();
                    for (n,sr,label) in [(0,Reconstruction::None,"不启用"),(1,Reconstruction::Dlss,"DLSS"),(2,Reconstruction::Xess,"XeSS"),(5,Reconstruction::Mwsr,"MWSR"),(3,Reconstruction::Nis,"NIS"),(4,Reconstruction::Fsr1,"FSR 1")] {
                        if sr == Reconstruction::Mwsr && !choice.mwsr_available { continue; }
                        if sr == Reconstruction::Fsr1 && !choice.fsr1_available { continue; }
                        if sr == Reconstruction::Nis && !choice.nis_available { continue; }
                        let selections=choices.clone();
                        buttons=buttons.child(Button::new(SharedString::from(format!("engine-sr-{index}-{n}"))).small()
                            .focus_ring(crate::ui_focus::visible(cx)).label(tr.t(label)).selected(choice.reconstruction==Some(sr))
                            .on_click(move|_,window,_|{selections.borrow_mut()[index].reconstruction=Some(sr);window.refresh();}));
                    }
                    let selections=choices.clone();
                    row=row.child(tr.t("超分辨率")).child(buttons)
                        .child(Checkbox::new(SharedString::from(format!("engine-screen-{index}"))).label(tr.t("放大到屏幕分辨率（默认使用游戏分辨率）"))
                            .checked(choice.screen).disabled(choice.reconstruction.is_none_or(|r|r==Reconstruction::None))
                            .on_click(move|checked,window,_|{selections.borrow_mut()[index].screen = *checked;window.refresh();}));
                } else {row=row.child(div().text_xs().child(tr.t("保留游戏原生超分辨率")));}
                row = row.child(div().pt_2().font_weight(FontWeight::SEMIBOLD).child(tr.t("安装组件")));
                for (kind, label, description, enabled) in [
                    ("patch", "RTX Encore", "补丁与设置文件", choice.installed),
                    ("sr", "DLSS 超分辨率", "nvngx_dlss.dll  310.9.16", true),
                    ("rr", "DLSS 光线重建", "nvngx_dlssd.dll  310.9.16", true),
                    ("fg", "DLSS 帧生成", "nvngx_dlssg.dll  310.9.16", choice.native_fg),
                    ("nr", "DLSS 神经渲染", "nvngx_dlssnr.dll  310.9.16", true),
                    ("intel", "Intel XeSS / XeFG / XeLL", "libxess.dll / libxess_fg.dll / libxell.dll", true),
                    ("streamline", "更新已有 Streamline 插件至 2.14.16", "默认保留现有插件及 sl.interposer.dll", choice.native_streamline),
                    ("encorefg", "新增 DLSS 帧生成组件", "无原生帧生成时使用，包含匹配的 Streamline 文件", choice.dlss_fg_available),
                ] {
                    let selections = choices.clone();
                    row = row.child(div().h_flex().items_start().gap_2()
                        .child(div().w(rems(22.)).flex_shrink_0().child(Checkbox::new(SharedString::from(format!("component-{index}-{kind}")))
                            .checked(choice.components.selected(kind)).disabled(!enabled)
                            .label(tr.t(label))
                            .on_click(move |checked, window, _| { selections.borrow_mut()[index].components.set(kind, *checked); window.refresh(); })))
                        .child(div().flex_1().min_w_0().text_xs().text_color(cx.theme().muted_foreground).child(tr.t(description))));
                }
                if choice.components.streamline {
                    row = row.child(div().text_xs().text_color(cx.theme().warning).child(tr.t("部分游戏需要原版 Streamline。仅更新检测到的插件，原始 interposer 保留。")));
                }
                body=body.child(row);
            }
            for (index, option) in dlssg_options.iter().enumerate() {
                body = body.child(dlssg_components(option, index, selected_native.clone(), &tr, cx));
            }
            for (index, (exe, game, accel_supported)) in opti_options.iter().enumerate() {
                let mut row = div().v_flex().gap_2()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(game.clone()))
                    .child(div().text_xs().text_color(cx.theme().muted_foreground).child(exe.clone()));
                let state = selected_native.clone();
                let checked = state.borrow().opti_nr.contains(exe);
                let nr_exe = exe.clone();
                row = row.child(Checkbox::new(("opti-nr", index))
                    .checked(checked).label(format!("{}  310.9.16", tr.t("DLSS 神经渲染")))
                    .on_click(move |on, window, _| {
                        let mut selected = state.borrow_mut();
                        if *on { selected.opti_nr.insert(nr_exe.clone()); } else { selected.opti_nr.remove(&nr_exe); }
                        window.refresh();
                    }));
                if *accel_supported {
                    let state = selected_native.clone();
                    let checked = state.borrow().opti_accel.contains(exe);
                    let exe = exe.clone();
                    row = row.child(Checkbox::new(("opti-sr-rr", index))
                        .checked(checked).label(tr.t("DLSS 超分辨率与光线重建加速"))
                        .on_click(move |on, window, _| {
                            let mut selected = state.borrow_mut();
                            if *on {selected.opti_accel.insert(exe.clone());} else {selected.opti_accel.remove(&exe);}
                            window.refresh();
                        }))
                        .child(div().pl_6().text_xs().text_color(cx.theme().muted_foreground)
                            .child(tr.t("RTX 20 / 30 专用。光线重建需要 580 或更高版本驱动。安装后按 Insert 选择模式，保存并重启游戏。")));
                }
                body = body.child(row);
            }
            let footer_hint = if !opti_options.is_empty() && dlssg_options.is_empty() && choices.borrow().is_empty() {
                tr.t("已包含 OptiScaler 专用 Streamline 2.14.16。")
            } else if !dlssg_options.is_empty() && dlssg_options.iter().all(|o|o.mfg.is_some())
                && opti_options.is_empty() && choices.borrow().is_empty() {
                if dlssg_options.iter().any(|o| matches!(o.mfg, Some(rtx_fg_manager::rtxmfg::supplement::Status::Offer(_)))) {
                    tr.t("补充帧生成默认关闭。卸载时只清理管理器添加的补充文件。")
                } else {
                    String::new()
                }
            } else if dlssg_options.is_empty() || dlssg_options.iter().any(|o|o.renodx.is_some()) {
                tr.t("未勾选的现有文件保持不变。恢复原版请使用运行库的恢复按钮。")
            } else {
                let tip = tr.t("默认不勾选，如部分老游戏不生效，有需要时再勾选以上组件。");
                if choices.borrow().is_empty() { tip } else { format!("Dlssg_for_sm86 — {tip}") }
            };
            if !footer_hint.is_empty() {
                body=body.child(div().text_xs().whitespace_normal().text_color(cx.theme().muted_foreground).child(footer_hint));
            }
            let ready=choices.borrow().iter().all(|c|c.values().is_some());
            if !ready { body=body.child(div().text_xs().text_color(cx.theme().warning).child(tr.t("请选择引擎，并勾选其所需组件；也可选择不启用。"))); }
            let accept=owner.clone();let cancel=owner.clone();let selections=choices.clone();
            let selected_native = selected_native.clone();
            dialog.title(crate::ui_focus::dialog_title(tr.t(title).into(),cx)).width(width).close_button(false)
                .child(body)
                .footer(DialogFooter::new()
                    .child(Button::new("engines-cancel").small().label(tr.t("取消")).on_click(|_,w,cx|w.dispatch_action(Box::new(Cancel),cx)))
                    .child(Button::new("engines-install").small().primary().disabled(!ready).label(tr.t("安装并应用"))
                        .on_click(|_,w,cx|w.dispatch_action(Box::new(Confirm{secondary:false}),cx))))
                .on_ok(move|_,_,cx|{
                    if !selections.borrow().iter().all(|c|c.values().is_some()){return false;}
                    let _=accept.update(cx,|owner,cx|{owner.dialog_active=false;
                        if let Err(e)=owner.c.confirm_patch_options(selections.borrow().clone(), selected_native.borrow().clone()){owner.c.warning=Some(e.to_string());}
                        cx.notify();});true
                })
                .on_cancel(move|_,_,cx|{let _=cancel.update(cx,|owner,cx|{owner.dialog_active=false;owner.c.cancel_patch();cx.notify();});true})
        });
    }
}

fn dlssg_components(
    option: &DlssgInstallOption,
    index: usize,
    selected: Rc<RefCell<NativeSelections>>,
    tr: &i18n::Translator,
    cx: &App,
) -> impl IntoElement {
    let row = |check: Checkbox, detail: String| {
        div()
            .h_flex()
            .items_start()
            .gap_2()
            .child(div().w(rems(22.)).flex_shrink_0().child(check))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(detail),
            )
    };
    let mut body = div()
        .v_flex()
        .gap_2()
        .pb_3()
        .border_b_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(option.game.clone()),
        )
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .whitespace_normal()
                .child(option.exe.clone()),
        )
        .child(
            div()
                .pt_2()
                .font_weight(FontWeight::SEMIBOLD)
                .child(tr.t("安装组件")),
        )
        .child(row(
            Checkbox::new(("dlssg-patch", index))
                .checked(true)
                .disabled(true)
                .label(option.patch_label.clone()),
            tr.t("补丁与设置文件"),
        ));
    if let Some(status) = option.mfg {
        use rtx_fg_manager::rtxmfg::supplement::{FOLDER, Plan, Status};
        if option.anti_cheat {
            body = body.child(
                div()
                    .text_xs()
                    .whitespace_normal()
                    .text_color(cx.theme().warning)
                    .child(tr.t(rtx_fg_manager::mfg_unlock::PROTECTED_WARNING)),
            );
        }
        let hint = match status {
            Status::Offer(plan) => {
                let exe = option.exe.clone();
                let checked = selected.borrow().mfg_fg.contains_key(&exe);
                let detail = match plan {
                    Plan::FrameGeneration => "专用 Streamline 2.14.16",
                    Plan::WithSuperResolution => "专用 Streamline 2.14.16 和 DLSS 超分辨率",
                };
                body = body.child(row(
                    Checkbox::new(("mfg-fg", index))
                        .checked(checked)
                        .label(tr.t("补充帧生成（实验性）"))
                        .on_click(move |on, window, _| {
                            let mut state = selected.borrow_mut();
                            if *on {
                                state.mfg_fg.insert(exe.clone(), plan);
                            } else {
                                state.mfg_fg.remove(&exe);
                            }
                            window.refresh();
                        }),
                    tr.t(detail),
                ));
                FOLDER
            }
            Status::Native => "已检测到帧生成，保留游戏原有组件。",
            Status::ExistingHost => "沿用已有 OptiScaler。如需补充组件，请选择自动配套。",
            Status::External => "已有手动放置的 MFGUnlock-Streamline，本次保留，不再重复安装。",
            Status::Installed => "已安装补充组件，本次保留。",
            Status::Unsupported => "当前显卡或图形接口不支持补充帧生成。",
        };
        return body.child(
            div()
                .text_xs()
                .whitespace_normal()
                .text_color(cx.theme().muted_foreground)
                .child(tr.t(hint)),
        );
    }
    for kind in NativeComponent::ALL {
        if option.renodx.is_some() && option.unavailable.contains_key(&kind) {
            continue;
        }
        let exe = option.exe.clone();
        let selection = selected.clone();
        let checked = selection
            .borrow()
            .runtimes
            .get(&exe)
            .is_some_and(|set| set.contains(&kind));
        let reason = option.unavailable.get(&kind).map(|reason| tr.t(reason));
        let check = Checkbox::new((kind.kind(), index))
            .checked(checked)
            .disabled(reason.is_some())
            .label(tr.t(runtime_label(kind.kind())))
            .on_click(move |checked, window, _| {
                let all = &mut selection.borrow_mut().runtimes;
                if *checked {
                    all.entry(exe.clone()).or_default().insert(kind);
                } else if let Some(set) = all.get_mut(&exe) {
                    set.remove(&kind);
                    if set.is_empty() {
                        all.remove(&exe);
                    }
                }
                window.refresh();
            });
        let detail = match kind {
            NativeComponent::SuperResolution => "nvngx_dlss.dll",
            NativeComponent::RayReconstruction => "nvngx_dlssd.dll",
            NativeComponent::FrameGeneration => "nvngx_dlssg.dll",
            NativeComponent::Streamline => "Streamline SDK",
        };
        body = body.child(
            row(check, format!("{detail}  {}", kind.version()))
                .id(SharedString::from(format!("dlssg-{index}-{}", kind.kind())))
                .when_some(reason, |r, reason| {
                    r.tooltip(move |w, cx| Tooltip::new(reason.clone()).build(w, cx))
                }),
        );
    }
    if let Some(route) = option.renodx {
        use rtx_fg_manager::runtime_files::renodx::Route;
        if option.anti_cheat {
            body = body.child(
                div()
                    .text_xs()
                    .whitespace_normal()
                    .text_color(cx.theme().warning)
                    .child(tr.t(rtx_fg_manager::mfg_unlock::PROTECTED_WARNING)),
            );
        }
        if route == Route::Native
            && !option.miles_profile
            && !option
                .unavailable
                .contains_key(&NativeComponent::FrameGeneration)
            && !option
                .unavailable
                .contains_key(&NativeComponent::Streamline)
        {
            body = body.child(
                div()
                    .text_xs()
                    .whitespace_normal()
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        tr.t("选了高倍率仍只有 2X？请同时更新 DLSS 帧生成和 Streamline 原生插件。"),
                    ),
            );
        }
        if route.uses_private() || route == Route::GameStreamline {
            let exe = option.exe.clone();
            let state = selected.clone();
            let checked = state.borrow().renodx_fg.contains_key(&exe);
            body = body.child(row(
                Checkbox::new(("renodx-add", index))
                    .label(tr.t("补充帧生成（实验性）"))
                    .checked(checked)
                    .on_click(move |value, window, _| {
                        let mut selections = state.borrow_mut();
                        if *value {
                            selections.renodx_fg.insert(exe.clone(), route);
                        } else {
                            selections.renodx_fg.remove(&exe);
                        }
                        window.refresh();
                    }),
                tr.t(match route {
                    Route::PrivateWithSr => "专用 Streamline 2.14.16 和 DLSS 超分辨率",
                    Route::Private => "专用 Streamline 2.14.16",
                    _ => "沿用游戏自带的 Streamline",
                }),
            ));
        }
        for intel in [true, false] {
            let exe = option.exe.clone();
            let state = selected.clone();
            let checked = if intel {
                state.borrow().renodx_intel.contains(&exe)
            } else {
                state.borrow().opti_nr.contains(&exe)
            };
            let (id, name, detail) = if intel {
                ("renodx-xe", "XeMFG 运行库", "XeSS FG + XeLL  3.0.2")
            } else {
                ("renodx-nr", "DLSS 神经渲染", "nvngx_dlssnr.dll  310.9.16")
            };
            body = body.child(row(
                Checkbox::new((id, index))
                    .checked(checked)
                    .label(tr.t(name))
                    .on_click(move |value, window, _| {
                        let mut selections = state.borrow_mut();
                        let set = if intel {
                            &mut selections.renodx_intel
                        } else {
                            &mut selections.opti_nr
                        };
                        if *value {
                            set.insert(exe.clone());
                        } else {
                            set.remove(&exe);
                        }
                        window.refresh();
                    }),
                detail.to_owned(),
            ));
        }
    }
    if let Some(enabled) = option.yanyun {
        let exe = option.exe.clone();
        let checked = selected.borrow().yanyun.contains(&exe);
        body = body.child(row(
            Checkbox::new(("yanyun-nr", index))
                .label(tr.t("燕云十六声 DLSS5 神经渲染套件"))
                .checked(checked)
                .disabled(!enabled)
                .on_click(move |on, window, _| {
                    if *on {
                        selected.borrow_mut().yanyun.insert(exe.clone());
                    } else {
                        selected.borrow_mut().yanyun.remove(&exe);
                    }
                    window.refresh();
                }),
            tr.t(if enabled {
                "在游戏画面设置中开启"
            } else {
                "帧生成入口请只选 version.dll"
            }),
        ));
    }
    body.when(option.miles_profile, |view| view.child(
        div().text_xs().whitespace_normal().text_color(cx.theme().muted_foreground)
            .child(tr.t("《迈尔斯》要使用 4X 或 6X DLSS 帧生成，请同时勾选「DLSS 帧生成」和「Streamline 原生插件」。卸载时会还原游戏原件。"))
    ))
}
