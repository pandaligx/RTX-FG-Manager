//! Human-readable upstream coverage. This is deliberately independent of
//! installation policy and never changes the selected game, scheme or driver.
use super::*;
use gpui_component::scroll::ScrollableElement as _;
use rtx_fg_manager::{anr, encore, optiscaler_nr, upstream040};

type Row = (&'static str, &'static [&'static str]);
struct Guide {
    columns: &'static [&'static str],
    rows: &'static [Row],
    note: &'static str,
    source: &'static str,
}

const ORIGINAL_042: &str = "https://github.com/sdli1995/dlssg_for_sm86/blob/0.4.2/README.md";
const ORIGINAL_043: &str =
    "https://github.com/sdli1995/dlssg_for_sm86/blob/0.4.3-bugfix2/README.md";
const DLSSG: &[&str] = &["功能", "RTX 20", "RTX 30", "RTX 40 / 50"];
const DLSSG_042: &[Row] = &[
    ("DLSS 帧生成", &["2–6X", "2–6X", "2–6X"]),
    ("XeSS 帧生成", &["2–4X", "2–4X", "2–4X"]),
    ("超分辨率加速", &["预设 M / L", "预设 M / L", "保持原生"]),
    ("光线重建加速", &["未提供", "未提供", "未提供"]),
];

fn guide(id: &str, version: &str) -> Option<Guide> {
    Some(match (id, version) {
        (upstream040::SCHEME, "0.4.3+bugfix.2" | "0.4.3-bugfix2") => Guide {
            columns: DLSSG,
            rows: &[
                ("DLSS 帧生成", &["2–6X", "2–6X", "2–6X"]),
                ("XeSS 帧生成", &["2–4X", "2–4X", "2–4X"]),
                ("超分辨率加速", &["精确 / 性能", "精确 / 性能", "保持原生"]),
                ("光线重建加速", &["精确 / 性能", "精确 / 性能", "保持原生"]),
                ("性能监测与对比", &["支持", "支持", "支持"]),
            ],
            note: "Windows 10/11 x64，DX12，驱动 R580+。默认 DLSS 4X，实际倍率取决于游戏和插件。",
            source: ORIGINAL_043,
        },
        (upstream040::PIPO_SCHEME, "0.4.5-pipo") => Guide {
            note: "基于原版 0.4.3-bugfix2，优化 RTX 30 系列的预设 C。作者实测 RTX 3070，其他型号参考原版。需要 DX12 和 R580 或更新的驱动。每次只能选择一个 DLL 入口。",
            source: "https://github.com/pipotoufikxyz-lgtm/dlssg_for_sm86-MFG-version/releases/tag/sm86-11",
            ..guide(upstream040::SCHEME, upstream040::BUGFIX2)?
        },
        ("dlssg-0.4.2-stock-compat" | upstream040::SCHEME, "0.4.2") => Guide {
            columns: DLSSG,
            rows: DLSSG_042,
            note: "原版备用方案。需要 DX12 和 R580 或更新的驱动。光线重建加速从 0.4.3 开始提供。",
            source: ORIGINAL_042,
        },
        (upstream040::PIPO_SCHEME, "0.4.2-pipo") => Guide {
            columns: DLSSG,
            rows: DLSSG_042,
            note: "表格参考原版 0.4.2。Pipo 作者实测 RTX 3070，RTX 20 待确认。需 DX12 和 R580+ 驱动。",
            source: "https://github.com/pipotoufikxyz-lgtm/dlssg_for_sm86-MFG-version/releases/tag/sm86-10",
        },
        (rtx_fg_manager::cloud::DELTA_SCHEME, "0.3.5") => Guide {
            columns: &["显卡", "多帧生成"],
            rows: &[("RTX 20 / 30", &["2–4X"]), ("RTX 40 / 50", &["2–4X"])],
            note: "此方案主要支持 RTX 20 / 30，额外适配三角洲与 Vulkan。",
            source: "https://github.com/pandaligx/RTX-FG-Manager",
        },
        (
            rtx_fg_manager::cloud::DELTA_041_SCHEME,
            "0.4.3+rtxfg.1" | "0.4.2+rtxfg.3" | "0.4.1+rtxfg.2",
        ) => Guide {
            columns: &["显卡", "DLSS 帧生成", "XeSS 帧生成"],
            rows: &[
                ("RTX 20 / 30", &["2–6X", "2–4X"]),
                ("RTX 40 / 50", &["2–6X", "2–4X"]),
            ],
            note: "小南瓜方案默认 4X，实际倍率取决于游戏和驱动。",
            source: "https://github.com/pandaligx/RTX-FG-Manager",
        },
        ("rtx40mfg-1.3.3-hf2", version @ ("1.8.1" | "1.8.2")) => Guide {
            columns: &["显卡", "DLSS 多帧生成", "XeMFG", "无原生 DLSS"],
            rows: &[
                ("RTX 20 / 30 / 40 / 50", &["2–6X", "最高 6X", "支持"]),
                ("AMD / Intel", &["不支持", "需兼容 XeSS", "需搭配插件"]),
            ],
            note: "Vulkan 保留游戏超分，仅添加帧生成。DX11 / DX12 可补充超分。AMD 和 Intel 需要 OptiScaler 才能添加 FSR 或 XeSS 超分。",
            source: if version == "1.8.2" {
                "https://github.com/dashdogy/MFG-Unlocker/blob/v1.8.2/docs/scene-feed.md"
            } else {
                "https://github.com/dashdogy/MFG-Unlocker/blob/v1.8.1/docs/scene-feed.md"
            },
        },
        ("rtx40mfg-1.3.3-hf2", "1.8.0") => Guide {
            columns: &["显卡", "DLSS 多帧生成", "XeMFG", "无原生 DLSS"],
            rows: &[
                ("RTX 20 / 30", &["实验性", "最高 6X", "支持"]),
                ("RTX 40 / 50", &["最高 6X", "最高 6X", "支持"]),
                ("AMD / Intel", &["不支持", "需兼容 XeSS", "需搭配插件"]),
            ],
            note: "无原生输入时仅支持 64 位 DX11 / DX12。RTX 可用 DLSS，AMD 和 Intel 可搭配 OptiScaler 使用 FSR 或 XeSS。",
            source: "https://github.com/dashdogy/MFG-Unlocker/blob/v1.8.0/docs/scene-feed.md",
        },
        ("rtx40mfg-1.3.3-hf2", "1.7.3") => Guide {
            columns: &["显卡", "DLSS 多帧生成", "XeMFG", "独立 XeMFG"],
            rows: &[
                ("RTX 20 / 30 / 40", &["2–6X", "最高 6X", "实验性"]),
                ("RTX 50", &["最高 6X", "最高 6X", "实验性"]),
                ("其他 NVIDIA", &["不支持", "需兼容 XeSS", "实验性"]),
                ("AMD / Intel", &["不支持", "需兼容 XeSS", "实验性"]),
            ],
            note: "DLSS 模式要求游戏支持 DLSS 帧生成。XeMFG 可单独使用或搭配 OptiScaler。DLSS 5 还需支持该显卡的神经渲染运行库。",
            source: "https://github.com/dashdogy/MFG-Unlocker/blob/v1.7.3/README.md",
        },
        ("mfg-unlocker-1.6.1-compat", "1.6.1") => Guide {
            columns: &["显卡", "DLSS 多帧生成", "XeMFG", "独立 XeMFG"],
            rows: &[
                ("RTX 20", &["实验性", "需搭配插件", "未提供"]),
                ("RTX 30 / 40", &["2–6X", "需搭配插件", "未提供"]),
                ("RTX 50", &["最高 6X", "需搭配插件", "未提供"]),
                (
                    "其他 NVIDIA、AMD、Intel",
                    &["不支持", "需搭配插件", "未提供"],
                ),
            ],
            note: "兼容备用版。XeMFG 需要兼容 XeSS 的显卡，并通过 OptiScaler 插件使用。",
            source: "https://github.com/dashdogy/MFG-Unlocker/blob/v1.6.1/README.md",
        },
        (encore::SCHEME, "2.7.0" | "2.8.0") => Guide {
            columns: &["功能", "RTX 20", "RTX 30", "RTX 40", "RTX 50"],
            rows: &[
                ("多帧生成", &["实验性", "2–6X", "2–6X", "保持原生"]),
                ("神经渲染", &["实验性", "支持", "支持", "Vulkan *"]),
                ("平滑动态", &["DX12 *", "指定驱动", "保持原生", "保持原生"]),
                ("超分辨率加速", &["未提供", "DX12", "未提供", "保持原生"]),
                (
                    "光线重建加速",
                    &["未提供", "DX12 / Vulkan", "未提供", "保持原生"],
                ),
            ],
            note: "仅适用于 GeForce RTX。RTX 20 的平滑动态需匹配驱动，RTX 50 的神经渲染仅限 Vulkan。带 * 的功能仍在试验中。",
            source: if version == "2.8.0" {
                "https://github.com/SilyNoMeta/rtx-encore/blob/v2.8.0/docs/COMPATIBILITY.md"
            } else {
                "https://github.com/SilyNoMeta/rtx-encore/blob/v2.7.0/docs/COMPATIBILITY.md"
            },
        },
        (rtx_fg_manager::mfg_unlock::x86::SCHEME, "2.1.1") => Guide {
            columns: &["显卡系列", "DX9", "DX11", "DLAA"],
            rows: &[
                ("RTX 4070 SUPER", &["已测试", "已测试", "已测试"]),
                ("RTX 20 / 30 / 40 / 50", &["实验性", "实验性", "实验性"]),
            ],
            note: "上游实测为 RTX 4070 SUPER。32 位游戏需 DXVK 和 Vulkan，游戏自带 MSAA 需关闭。请勿用于带反作弊的游戏。",
            source: "https://github.com/mavismmg/MFGAdaUnlock-RenoDx/blob/2.1.1/docs/32-bit-games.md",
        },
        (rtx_fg_manager::mfg_unlock::SCHEME, "2.0.0" | "2.1.1") => Guide {
            columns: &["显卡系列", "NVIDIA DLSS-G", "XeMFG (CUDA)", "XeMFG DLSS-G"],
            rows: &[
                ("RTX 20", &["实验性", "2X–6X", "待验证"]),
                ("RTX 30", &["实验性", "2X–6X", "实验性"]),
                ("RTX 40", &["最高 6X", "2X–6X", "实验性"]),
                ("RTX 50", &["保持原生", "2X–6X", "待验证"]),
            ],
            note: "默认使用 NVIDIA DLSS-G。两种 XeMFG 模式都需要 XeSS FG 和 XeLL，切换后请重启游戏。",
            source: rtx_fg_manager::mfg_unlock::SOURCE,
        },
        (anr::SCHEME, "0.0.20-B20") => Guide {
            columns: &["显卡系列", "ANR 帧生成", "HDR（scRGB）"],
            rows: &[
                ("GeForce RTX 20 / 30 / 40 / 50", &["支持", "支持"]),
                ("GeForce GTX 16", &["支持", "支持"]),
                ("Radeon RX 5000 / 6000 / 7000 / 9000", &["支持", "支持"]),
                ("Intel Arc A / B", &["支持", "支持"]),
                ("Steam Deck", &["支持", "支持"]),
            ],
            note: "支持 Windows 和 Linux / SteamOS（Proton）。在游戏内开启帧生成，若有多项请选择 NVIDIA。HDR 需使用 scRGB 输出。",
            source: "https://github.com/apex-compute/ANR/releases/tag/FG-V.B20",
        },
        (optiscaler_nr::SCHEME, "0.10.10" | "0.10.11" | "0.10.16" | "0.10.17" | "0.10.19") => {
            Guide {
                columns: &["显卡系列", "神经渲染", "多帧生成", "平滑动态", "超分辨率"],
                rows: &[
                    (
                        "RTX 20",
                        &["支持", "最高 6X", "不支持", "DLSS / XeSS / FSR"],
                    ),
                    (
                        "RTX 30",
                        &["支持", "最高 6X", "NVSmooth30", "DLSS / XeSS / FSR"],
                    ),
                    (
                        "RTX 40 / 50",
                        &["支持", "最高 6X", "保持原生", "DLSS / XeSS / FSR"],
                    ),
                    ("GTX 10 / 16", &["不支持", "实验性", "不支持", "XeSS / FSR"]),
                    (
                        "Radeon RX 5000 / 6000 / 7000 / 9000",
                        &["不支持", "XeMFG", "不支持", "XeSS / FSR"],
                    ),
                    (
                        "Intel Arc A / B",
                        &["不支持", "XeMFG", "不支持", "XeSS / FSR"],
                    ),
                ],
                note: "XeMFG 最高 6X。GTX 的 XeMFG 尚未实测，可选 OptiFG 2X。超分辨率和光线重建加速扩展仅适用于 RTX 20 / 30。",
                source: if version == "0.10.19" {
                    "https://github.com/ShyVortex/OptiScaler-NR-PreSR-MFG/blob/v0.10.19/README.md#hardware-matrix"
                } else if version == "0.10.17" {
                    "https://github.com/ShyVortex/OptiScaler-NR-PreSR-MFG/blob/v0.10.17/README.md#hardware-matrix"
                } else if version == "0.10.16" {
                    "https://github.com/ShyVortex/OptiScaler-NR-PreSR-MFG/blob/v0.10.16/README.md#hardware-matrix"
                } else {
                    "https://github.com/ShyVortex/OptiScaler-NR-PreSR-MFG/blob/v0.10.11/README.md#hardware-matrix"
                },
            }
        }
        _ => return None,
    })
}

fn matrix_row(
    heading: &str,
    cells: &[&str],
    is_header: bool,
    tr: &i18n::Translator,
    cx: &App,
) -> Div {
    let family_width = if cells.len() == 2 {
        16.
    } else if cells.len() == 4 {
        9.0
    } else {
        11.0
    };
    div()
        .h_flex()
        .items_center()
        .min_w_0()
        .py_1p5()
        .flex_shrink_0()
        .line_height(rems(1.22))
        .when(is_header, |d| {
            d.bg(cx.theme().muted).font_weight(FontWeight::MEDIUM)
        })
        .when(!is_header, |d| {
            d.border_t_1().border_color(cx.theme().border)
        })
        .child(
            div()
                .when(cells.is_empty(), |d| d.flex_1())
                .when(!cells.is_empty(), |d| d.w(rems(family_width)))
                .px_2()
                .flex_shrink_0()
                .whitespace_normal()
                .child(tr.t(heading)),
        )
        .children(cells.iter().map(|cell| {
            let label = tr.t(cell);
            let muted = matches!(*cell, "不支持" | "未提供");
            let conditional = matches!(
                *cell,
                "实验性" | "指定驱动" | "需兼容 XeSS" | "需搭配插件" | "Vulkan *" | "DX12 *"
            );
            let positive = matches!(
                *cell,
                "支持" | "2–6X" | "2–4X" | "最高 6X" | "精确 / 性能" | "预设 M / L"
            );
            // Keep small text legible even on the pale success and caution fills.
            let ink = |mut color: gpui::Hsla| {
                if cx.theme().mode.is_dark() {
                    color.l = color.l.max(0.7)
                } else {
                    color.l = color.l.min(0.3)
                }
                color
            };
            div()
                .flex_1()
                .min_w_0()
                .h_flex()
                .justify_center()
                .px_1()
                .child(
                    div()
                        .min_w_0()
                        .text_center()
                        .whitespace_normal()
                        .when(!is_header, |d| {
                            d.rounded_md()
                                .px_1p5()
                                .py_0p5()
                                .when(muted, |d| d.text_color(cx.theme().muted_foreground))
                                .when(conditional, |d| {
                                    d.text_color(ink(cx.theme().warning))
                                        .bg(cx.theme().warning.opacity(0.11))
                                })
                                .when(positive, |d| {
                                    d.text_color(ink(cx.theme().success))
                                        .bg(cx.theme().success.opacity(0.10))
                                })
                                .when(!muted && !conditional && !positive, |d| {
                                    d.text_color(ink(cx.theme().link))
                                        .bg(cx.theme().link.opacity(0.08))
                                })
                        })
                        .child(label),
                )
        }))
}

impl Manager {
    pub(super) fn show_gpu_guide(
        &mut self,
        scheme: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dialog_active
            || window.has_active_dialog(cx)
            || !self.c.catalog.is_installable(scheme)
        {
            return;
        }
        let package = self.c.project_package(scheme);
        let scheme = package.scheme_id.as_str();
        let version = package
            .upstream_version
            .as_deref()
            .unwrap_or(&package.version);
        let Guide {
            columns,
            rows,
            note,
            source,
        } = guide(scheme, version).unwrap_or_else(|| Guide {
            columns: &["功能"],
            rows: &[],
            note: "当前版本的显卡范围尚未核对，请查看项目说明。",
            source: self
                .c
                .catalog
                .scheme_source_url(scheme)
                .unwrap_or("https://github.com/pandaligx/RTX-FG-Manager"),
        });
        let tr = self.c.tr.clone();
        let title = self.t("支持的显卡与功能");
        let pipo =
            scheme == upstream040::PIPO_SCHEME && matches!(version, "0.4.2-pipo" | "0.4.5-pipo");
        let (base_label, base_source) = if version == "0.4.5-pipo" {
            ("参考原版 0.4.3-bugfix2", ORIGINAL_043)
        } else {
            ("参考原版 0.4.2", ORIGINAL_042)
        };
        let label = self.c.cloud_label(package);
        let owner = cx.weak_entity();
        self.dialog_active = true;
        window.open_dialog(cx, move |dialog, window, cx| {
            let owner = owner.clone();
            // A small window and large UI text must still leave room for the
            // column names. Below that width show labeled values instead.
            let rem = window.rem_size();
            let viewport = window.viewport_size();
            let width =
                (rem * if columns.len() >= 5 { 51. } else { 44. }).min(viewport.width - px(40.));
            let compact = width < rem * if columns.len() >= 5 { 42. } else { 36. };
            let body = div()
                .v_flex()
                .min_w_0()
                .max_h((viewport.height - rem * if compact { 11. } else { 13.5 }).max(rem * 5.))
                .children(rows.iter().map(|(family, features)| {
                    if !compact {
                        return matrix_row(family, features, false, &tr, cx);
                    }
                    div()
                        .v_flex()
                        .flex_shrink_0()
                        .child(matrix_row(family, &[], true, &tr, cx))
                        .children(
                            columns[1..]
                                .iter()
                                .zip(*features)
                                .map(|(name, value)| matrix_row(name, &[*value], false, &tr, cx)),
                        )
                }))
                .overflow_y_scrollbar()
                .id("gpu-guide-body");
            let table = div()
                .v_flex()
                .min_w_0()
                .border_1()
                .border_color(cx.theme().border)
                .rounded_md()
                .overflow_hidden()
                .when(!compact, |d| {
                    d.child(matrix_row(columns[0], &columns[1..], true, &tr, cx))
                })
                .child(body);
            let content = div()
                .v_flex()
                .gap_3()
                .text_sm()
                .min_w_0()
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_2()
                        .child(Icon::default().path("app/gpu.svg").size_4())
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .whitespace_normal()
                                .child(label.clone()),
                        )
                        .when(pipo, |d| {
                            d.child(
                                div()
                                    .text_xs()
                                    .rounded_md()
                                    .bg(cx.theme().muted)
                                    .px_2()
                                    .py_1()
                                    .child(tr.t(base_label)),
                            )
                        }),
                )
                .when(!rows.is_empty(), |d| d.child(table))
                .child(
                    div()
                        .whitespace_normal()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr.t(note)),
                );
            dialog
                .centered()
                .close_button(false)
                .width(width)
                .title(crate::ui_focus::dialog_title(title.clone(), cx))
                .child(content)
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .mt_2()
                        .flex_wrap()
                        .when(pipo, |d| {
                            d.child(
                                Button::new("gpu-guide-upstream")
                                    .small()
                                    .ghost()
                                    .label(tr.t("原版功能说明"))
                                    .focus_ring(crate::ui_focus::visible(cx))
                                    .on_click(move |_, _, cx| cx.open_url(base_source)),
                            )
                        })
                        .child(
                            Button::new("gpu-guide-source")
                                .small()
                                .outline()
                                .icon(IconName::Github)
                                .label(tr.t("查看项目说明"))
                                .focus_ring(crate::ui_focus::visible(cx))
                                .on_click(move |_, _, cx| cx.open_url(source)),
                        ),
                )
                .on_close(move |_, _, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        this.dialog_active = false;
                        cx.notify();
                    });
                })
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{DLSSG_042, encore, guide, upstream040};
    #[test]
    fn every_current_scheme_has_a_matching_version_guide() {
        let catalog = rtx_fg_manager::cloud::offline_catalog();
        let schemes = catalog.schemes();
        assert!(schemes.len() >= 8);
        for package in schemes {
            let v = package
                .upstream_version
                .as_deref()
                .unwrap_or(&package.version);
            let info = guide(&package.scheme_id, v)
                .unwrap_or_else(|| panic!("Missing {} {v}", package.scheme_id));
            assert!(info.rows.len() >= 2);
            assert!(
                info.rows
                    .iter()
                    .all(|(_, cells)| cells.len() + 1 == info.columns.len())
            );
            assert!(
                info.source
                    .starts_with(catalog.scheme_source_url(&package.scheme_id).unwrap())
            );
            assert!(guide(&package.scheme_id, "future-version").is_none());
        }
        let pipo = guide(upstream040::PIPO_SCHEME, "0.4.2-pipo").unwrap();
        assert_eq!(pipo.rows, DLSSG_042);
        assert_eq!(pipo.rows[3].1, &["未提供"; 3]);
        let pipo_045 = guide(upstream040::PIPO_SCHEME, "0.4.5-pipo").unwrap();
        assert_eq!(
            pipo_045.rows,
            guide(upstream040::SCHEME, upstream040::BUGFIX2)
                .unwrap()
                .rows
        );
        assert!(pipo_045.source.ends_with("/sm86-11"));
        assert_eq!(
            guide(encore::SCHEME, "2.7.0").unwrap().rows[0].1[0],
            "实验性"
        );
    }
}
