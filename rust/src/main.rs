// The GUI subsystem flag only applies when linking a Windows binary.
#![cfg_attr(all(not(debug_assertions), windows), windows_subsystem = "windows")]
mod controller;
#[cfg(windows)]
#[path = "game_icons.rs"]
mod game_icons;
#[path = "game_icons_linux.rs"]
mod native_icons;
#[cfg(not(windows))]
use native_icons as game_icons;
mod steam_artwork;
mod ui;
mod ui_assets;
mod ui_focus;
mod ui_themes;
// Supplement Kit translations without modifying the pinned framework sources.
rust_i18n::i18n!("rust/assets/component-locales", fallback = "en");

fn main() {
    if let Err(e) = run() {
        if std::env::args().any(|s| {
            [
                "--scan",
                "--selftest-child",
                "--selftest-run",
                "--signature",
                "--hags-probe",
                "--payload-report",
                "--gpu-name-action",
                "--download-check",
                "--cloud-check",
                "--update-check",
                "--catalog-check",
                "--metadata-check",
                "--bundle-check",
            ]
            .contains(&s.as_str())
        }) {
            eprintln!("{e:#}");
        } else {
            rtx_fg_manager::win::message("RTX Manager", &format!("{e:#}"));
        }
        std::process::exit(1);
    }
}
fn run() -> anyhow::Result<()> {
    use anyhow::Context;
    use rtx_fg_manager::{core, hags, preferences, scanner, updater, win};
    use std::{path::PathBuf, sync::atomic::AtomicBool};
    let args: Vec<_> = std::env::args().collect();
    #[cfg(target_os = "linux")]
    if let Some(index) = args.iter().position(|arg| arg == "--wine-prefix") {
        let prefix = args.get(index + 1).context("--wine-prefix 缺少目录")?;
        win::set_prefix(std::path::Path::new(prefix))?;
    }
    let arg = |n: usize| args.get(n).context("缺少命令参数");
    match args.get(1).map(String::as_str) {
        Some("--reset-manager") => rtx_fg_manager::reset::apply(&PathBuf::from(arg(2)?)),
        Some("--rename-manager") => rtx_fg_manager::executable_name::apply(&PathBuf::from(arg(2)?)),
        Some("--bundle-check") => {
            // Prepare one chosen entry in the download cache, never deploy it.
            let catalog = rtx_fg_manager::cloud::offline_catalog();
            let scheme = arg(2)?;
            anyhow::ensure!(
                catalog.schemes().iter().any(|p| &p.scheme_id == scheme),
                "Unknown scheme"
            );
            // The x86 package only contains DX9 and DX11 entries. This is a
            // cache-only check; UI installation still needs a detected or
            // explicitly chosen renderer.
            let entry = if scheme == rtx_fg_manager::mfg_unlock::x86::SCHEME {
                let name = args.get(4).map(String::as_str).unwrap_or("d3d11.dll");
                anyhow::ensure!(
                    rtx_fg_manager::mfg_unlock::x86::PROXIES.contains(&name),
                    "请选择 DX9 或 DX11"
                );
                name
            } else {
                "version.dll"
            };
            let mut events = Vec::new();
            let prepared = rtx_fg_manager::cloud::prepare(
                &catalog,
                scheme,
                1,
                &[entry.into()],
                &AtomicBool::new(false),
                |event| events.push(event),
            )?;
            core::atomic_json(
                &PathBuf::from(arg(3)?),
                &serde_json::json!({
                    "scheme":scheme, "version":prepared.version,
                    "files":prepared.files.keys().collect::<Vec<_>>(), "events":events,
                    "deployed":false
                }),
            )
        }
        Some("--catalog-check") => {
            // Metadata only. Never loop over payloads or install into games.
            let catalog = rtx_fg_manager::cloud::refresh()?;
            core::atomic_json(&PathBuf::from(arg(2)?), &serde_json::to_value(catalog)?)
        }
        Some("--metadata-check") => {
            let bytes = rtx_fg_manager::transfer::fetch_metadata(
                vec![rtx_fg_manager::transfer::Source {
                    name: "diagnostic".into(),
                    url: arg(2)?.clone(),
                }],
                rtx_fg_manager::transfer::UrlPolicy::Official,
                &AtomicBool::new(false),
                |_| {},
            )?;
            let value: serde_json::Value = serde_json::from_slice(&bytes)?;
            core::atomic_json(&PathBuf::from(arg(3)?), &value)
        }
        Some("--update-check") => {
            // Read-only updater smoke check; never downloads or starts an EXE.
            let manifest = updater::release(arg(2)?)?;
            core::atomic_json(&PathBuf::from(arg(3)?), &serde_json::to_value(manifest)?)
        }
        Some("--cloud-check") => {
            let mode = args.get(3).map(String::as_str).unwrap_or("normal");
            let mut catalog = if mode.starts_with("bundled") {
                rtx_fg_manager::cloud::offline_catalog()
            } else if mode == "offline" {
                rtx_fg_manager::cloud::cached()
            } else {
                rtx_fg_manager::cloud::refresh()?
            };
            if mode == "fallback" || mode == "offline" || mode == "bundled-fallback" {
                catalog.sources.get_mut("domestic").unwrap().base_url =
                    "https://127.0.0.1:1/".into();
            }
            if mode == "offline" || mode == "domestic-only" {
                catalog.sources.get_mut("github").unwrap().base_url = "https://127.0.0.1:1/".into();
            }
            catalog.prefer_github = mode == "bundled-github";
            let mut results = Vec::new();
            for p in &catalog.packages {
                let series = if p
                    .backends
                    .iter()
                    .any(|b| b == rtx_fg_manager::rtxmfg::BACKEND)
                {
                    2
                } else if p
                    .backends
                    .iter()
                    .any(|b| b.ends_with("30") || b == "upstream_sm86")
                {
                    1
                } else {
                    0
                };
                let result = rtx_fg_manager::cloud::prepare(
                    &catalog,
                    &p.scheme_id,
                    series,
                    std::slice::from_ref(&p.proxy),
                    &AtomicBool::new(false),
                    |_| {},
                )?;
                results.push(serde_json::json!({"package":p.id,"backend":result.backend,"version":result.version,"dll_sha256":core::hash(&result.files[&p.proxy])}));
            }
            core::atomic_json(
                &PathBuf::from(arg(2)?),
                &serde_json::json!({"packages":results,"game_tested":false}),
            )
        }
        Some("--download-check") => {
            // Development-only transfer verification. Never installs/launches the download.
            use std::io::Write;
            let m: updater::Manifest =
                serde_json::from_value(core::read_json(&PathBuf::from(arg(2)?), 16384)?)?;
            m.validate(&m.version)?;
            updater::safe_url(&m.url)?;
            let data = PathBuf::from(arg(3)?);
            std::fs::create_dir_all(&data)?;
            let mut log = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(data.join("transfer.jsonl"))?;
            let cancel = std::sync::Arc::new(AtomicBool::new(false));
            if let Some(ms) = args.get(4) {
                let ms = ms.parse::<u64>()?.min(600_000);
                let flag = cancel.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(ms));
                    flag.store(true, std::sync::atomic::Ordering::Relaxed);
                });
            }
            let started = std::time::Instant::now();
            let mut write_error = None;
            let result = updater::download(&m, &data, &cancel, |p| {
                if let Err(e) = writeln!(
                    log,
                    "{}",
                    serde_json::json!({"seconds":started.elapsed().as_secs_f64(),"progress":p})
                ) {
                    write_error = Some(e);
                }
            });
            if let Some(e) = write_error {
                return Err(e.into());
            }
            core::atomic_json(
                &data.join("result.json"),
                &serde_json::json!({
                    "success":result.is_ok(),"seconds":started.elapsed().as_secs_f64(),
                    "file":result.as_ref().ok(),"error":result.as_ref().err().map(|e|format!("{e:#}"))
                }),
            )?;
            result.map(|_| ())
        }
        #[cfg(feature = "native-probes")]
        Some("--selftest-child") => rtx_fg_manager::selftest::child(&PathBuf::from(arg(2)?)),
        #[cfg(feature = "native-probes")]
        Some("--selftest-run") => {
            let adapters = rtx_fg_manager::selftest::adapters()?;
            let adapter = adapters.into_iter().next().context("No NVIDIA adapter")?;
            let request = rtx_fg_manager::selftest::Request {
                adapter,
                complete: args.iter().any(|s| s == "--complete"),
                forward_sm75: args.iter().any(|s| s == "--forward-sm75"),
                game: None,
            };
            let report = rtx_fg_manager::selftest::run(
                &PathBuf::from(arg(2)?),
                request,
                &AtomicBool::new(false),
                |s| eprintln!("{s}"),
            )?;
            eprintln!("{}", report.folder.display());
            Ok(())
        }
        #[cfg(not(feature = "native-probes"))]
        Some("--selftest-child" | "--selftest-run") => {
            anyhow::bail!("Native GPU diagnostics are not included in this build; see BUILDING.md")
        }
        Some("--gpu-name-action") => rtx_fg_manager::gpu_alias::elevated_action(arg(2)?, arg(3)?),
        Some("--hags-probe") => core::atomic_json(&PathBuf::from(arg(2)?), &hags::probe()?),
        Some("--scan") => {
            let out = PathBuf::from(arg(2)?);
            let roots = args[3..].iter().map(PathBuf::from).collect::<Vec<_>>();
            core::atomic_json(
                &out,
                &scanner::scan(&roots, &AtomicBool::new(false), |_, _, _| {})?,
            )
        }
        Some("--signature") => core::atomic_json(
            &PathBuf::from(arg(3)?),
            &win::verify_signature(&PathBuf::from(arg(2)?))?,
        ),
        Some("--apply-update") => {
            // Older managers launch this asInvoker helper with CreateProcess.
            // Elevate before touching the installation; its final GUI child
            // inherits the token, preserving the existing ready/PID handshake.
            if !rtx_fg_manager::elevation::ensure_admin(&std::env::args_os().collect::<Vec<_>>())? {
                return Ok(());
            }
            updater::apply(&PathBuf::from(arg(2)?))
        }
        Some("--payload-report") => {
            let rows=rtx_fg_manager::assets::EMBEDDED.iter().map(|r|{let bytes=rtx_fg_manager::assets::bytes(r.name)?;Ok(serde_json::json!({"name":r.name,"bytes":bytes.len(),"sha256":core::hash(&bytes)}))}).collect::<anyhow::Result<Vec<_>>>()?;
            core::atomic_json(&PathBuf::from(arg(2)?), &rows)
        }
        _ => {
            let mut data = preferences::directory();
            let mut smoke = None;
            for (i, item) in args.iter().enumerate().skip(1) {
                match item.as_str() {
                    "--data-dir" => data = PathBuf::from(arg(i + 1)?),
                    "--ui-smoke" => smoke = Some(PathBuf::from(arg(i + 1)?)),
                    _ => {}
                }
            }
            // A standard user may approve UAC with another administrator's
            // credentials. Keep that user's library/settings path explicit
            // instead of silently switching to the administrator's profile.
            let mut elevated_args = std::env::args_os().collect::<Vec<_>>();
            if !args.iter().any(|arg| arg == "--data-dir") {
                elevated_args.push("--data-dir".into());
                elevated_args.push(data.as_os_str().to_os_string());
            }
            if !rtx_fg_manager::elevation::ensure_admin(&elevated_args)? {
                return Ok(());
            }
            ui::run(data, smoke)
        }
    }
}

#[cfg(test)]
mod component_locale_tests {
    #[test]
    fn settings_search_extension_keeps_upstream_fallbacks() {
        use gpui::component as gpui_component;
        rust_i18n::extend!(gpui_component);
        for (locale, expected) in [
            ("en", "Search..."),
            ("zh-CN", "搜索..."),
            ("ja", "検索..."),
            ("ko", "검색..."),
            ("ru", "Поиск..."),
        ] {
            assert_eq!(
                gpui_component::_rust_i18n_translate(locale, "Settings.search_placeholder"),
                expected
            );
        }
        // Extending one prompt must not replace the framework's other messages.
        assert_eq!(
            gpui_component::_rust_i18n_translate("zh-CN", "Settings.Reset All"),
            "重置全部"
        );
        assert_eq!(
            gpui_component::_rust_i18n_translate("ru", "Settings.Reset All"),
            "Сбросить все"
        );
    }
}
