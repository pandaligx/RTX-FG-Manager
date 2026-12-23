#![cfg(windows)]
//! Run the real default-directory lookups in a separate process. The system
//! profile and the test runner's environment are never changed.
use anyhow::{Context, Result};
use rtx_fg_manager::{assets, core, preferences};
use std::{fs, os::windows::process::CommandExt, path::Path, process::Command};

fn junction(from: &Path, to: &Path) -> Result<()> {
    let output = Command::new(std::env::var_os("ComSpec").unwrap())
        .args(["/d", "/c", "mklink", "/J"])
        .arg(from)
        .arg(to)
        .creation_flags(0x08000000)
        .output()?;
    anyhow::ensure!(output.status.success(), "junction: {output:?}");
    Ok(())
}

#[test]
fn redirected_profile_is_resolved_but_manager_subdirectories_and_games_are_not() -> Result<()> {
    if let Some(dest) = std::env::var_os("RTXFG_TEST_MOVED_PROFILE") {
        let base = std::path::PathBuf::from(dest);
        let local = base.join("AppData/Local");
        let data = preferences::directory();
        let physical = local.join("RTXFGManager");
        let alias = std::path::PathBuf::from(std::env::var_os("USERPROFILE").unwrap());
        assert!(core::no_links(&alias.join("Games/game.exe")).is_err());
        assert!(core::no_links(&alias.join("AppData/Local/RTXFGManager")).is_err());
        assert_eq!(preferences::load(&data)?["theme"], "redirect-test");
        assert_eq!(data, physical);
        assert_eq!(assets::cache_root()?, physical.join("runtime-rust"));
        assert_eq!(rtx_fg_manager::delta::root()?, local.join("RTXFG-Delta4X"));
        let other = base.join("external");
        fs::create_dir_all(&other)?;
        let sub = physical.join("runtime-rust");
        junction(&sub, &other)?;
        assert!(core::no_links(&assets::cache_root()?).is_err());
        fs::remove_dir(sub)?;
        fs::rename(&physical, local.join("original"))?;
        junction(&physical, &other)?;
        assert!(preferences::load(&preferences::directory()).is_err());
        assert!(fs::read_dir(&other)?.next().is_none());
        fs::remove_dir(&physical)?;
        Ok(())
    } else {
        let t = tempfile::tempdir()?;
        let actual = t.path().join("真实 用户");
        let logical = t.path().join("UserX");
        let data = actual.join("AppData/Local/RTXFGManager");
        fs::create_dir_all(&data)?;
        fs::write(
            data.join("games.json"),
            br#"{"schema":3,"games":[],"theme":"redirect-test"}"#,
        )?;
        junction(&logical, &actual)?;
        // TEMP may contain an 8.3 alias on Windows runners. Resolve the fixture
        // alone so every path returned by the manager is still checked as-is.
        let physical = fs::canonicalize(&actual)?;
        let path = physical.to_str().context("non-Unicode test profile")?;
        let expected = path.strip_prefix(r"\\?\").unwrap_or(path);
        for suffix in ["AppData/Local", "AppData/Local/"] {
            let output = Command::new(std::env::current_exe()?)
                .env("RTXFG_TEST_MOVED_PROFILE", expected)
                .env("USERPROFILE", &logical)
                .env("LOCALAPPDATA", logical.join(suffix))
                .args([
                    "--exact",
                    "redirected_profile_is_resolved_but_manager_subdirectories_and_games_are_not",
                    "--nocapture",
                ])
                .output()?;
            anyhow::ensure!(
                output.status.success(),
                "child: {} {}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            fs::rename(actual.join("AppData/Local/original"), &data)?;
        }
        fs::remove_dir(&logical)?;
        Ok(())
    }
}
