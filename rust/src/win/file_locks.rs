//! File ownership, not executable names, selects external cleanup blockers.
use super::{BlockingProcess, Handle, from_wide, process_created, wide};
use anyhow::{Context, Result, bail, ensure};
use std::{collections::BTreeMap, fs::OpenOptions, os::windows::fs::OpenOptionsExt, path::PathBuf};
use windows::{
    Win32::{
        Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS},
        System::{
            RestartManager::{
                CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmCritical, RmEndSession, RmExplorer,
                RmGetList, RmRegisterResources, RmService, RmStartSession,
            },
            Threading::{
                OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW,
            },
        },
    },
    core::{PCWSTR, PWSTR},
};

struct Session(u32);
// Restart Manager can report Windows Search alongside the program that
// actually prevents deletion. Never offer to end an indexing process.
pub(super) fn search_reader(name: &str) -> bool {
    [
        "SearchProtocolHost.exe",
        "SearchFilterHost.exe",
        "SearchIndexer.exe",
    ]
    .iter()
    .any(|image| name.eq_ignore_ascii_case(image))
}

fn protected_process(pid: u32, info: &RM_PROCESS_INFO) -> bool {
    [0, 4, std::process::id()].contains(&pid)
        || [RmService, RmCritical, RmExplorer].contains(&info.ApplicationType)
        || info.strServiceShortName[0] != 0
}
impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: This wrapper owns the successfully opened RM session.
        unsafe {
            let _ = RmEndSession(self.0);
        }
    }
}

/// Discover processes holding these exact files, including inherited handles in
/// helpers outside the game folder. Does not close handles or stop processes.
/// Services, Explorer and critical/unidentified processes are never terminable.
/// Errors retain the caller's recovery records instead of assuming no blockers.
pub fn processes_holding_files(paths: &[PathBuf]) -> Result<Vec<BlockingProcess>> {
    let processes = lock_snapshot(paths)?;
    if processes.iter().any(|p| search_reader(&p.name)) {
        // Restart Manager lists readers as well as blockers. Refresh both
        // DELETE access and process identities once, outside the RM session.
        // A persistent reader remains visible and protected.
        std::thread::sleep(std::time::Duration::from_millis(120));
        return lock_snapshot(paths);
    }
    Ok(processes)
}

// Request DELETE access without setting a delete disposition. This succeeds
// for readers sharing deletion. OPEN_REPARSE_POINT does not follow links.
fn probe_removal(path: &std::path::Path) -> std::io::Result<()> {
    match OpenOptions::new()
        .access_mode(0x10080)
        .share_mode(7)
        .custom_flags(0x00200000)
        .open(path)
    {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn confirm_released(files: &[PathBuf]) -> Result<()> {
    for file in files {
        let path = crate::core::no_links(file)?;
        if let Err(error) = probe_removal(&path) {
            let reason = match error.raw_os_error() {
                Some(5) => format!(
                    "没有权限移除这个文件，请检查文件权限后重试：{0}",
                    path.display()
                ),
                Some(32 | 33) => {
                    format!("文件仍在使用中，请关闭相关程序后重试：{0}", path.display())
                }
                _ => format!("无法检查占用：{0}", path.display()),
            };
            return Err(error).context(reason);
        }
    }
    Ok(())
}

fn lock_snapshot(paths: &[PathBuf]) -> Result<Vec<BlockingProcess>> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    ensure!(paths.len() <= 4096, "待检查文件过多，请先关闭游戏后重试");
    let paths = paths
        .iter()
        .map(|p| crate::core::no_links(p))
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        paths.iter().all(|p| p.is_absolute() && !p.is_dir()),
        "占用检查需要完整文件路径"
    );
    let mut files = Vec::new();
    for path in paths {
        match probe_removal(&path) {
            Ok(()) => {}
            Err(e) if matches!(e.raw_os_error(), Some(5 | 32 | 33)) => files.push(path),
            Err(e) => return Err(e).with_context(|| format!("无法检查占用：{}", path.display())),
        }
    }
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let names = files.iter().map(wide).collect::<Vec<_>>();
    let names = names.iter().map(|p| PCWSTR(p.as_ptr())).collect::<Vec<_>>();
    let mut handle = 0;
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    // SAFETY: Correctly sized outputs and NUL-terminated owned strings remain
    // alive throughout registration. RM only queries; never calls RmShutdown.
    unsafe {
        RmStartSession(&mut handle, None, PWSTR(key.as_mut_ptr()))
            .ok()
            .context("无法检查文件占用，请关闭游戏及其后台进程后重试")?;
    }
    let session = Session(handle);
    // SAFETY: The session is live and all name buffers outlive this call.
    unsafe {
        RmRegisterResources(session.0, Some(&names), None, None).ok()?;
    }
    let mut entries = Vec::<RM_PROCESS_INFO>::new();
    for _ in 0..4 {
        let (mut needed, mut count, mut reboot) = (0, entries.len() as u32, 0);
        // SAFETY: count is the initialized allocation length; RM may write at
        // most that many entries. For the initial sizing call the pointer is NULL.
        let result = unsafe {
            RmGetList(
                session.0,
                &mut needed,
                &mut count,
                (!entries.is_empty()).then_some(entries.as_mut_ptr()),
                &mut reboot,
            )
        };
        if result == ERROR_MORE_DATA {
            ensure!(needed <= 4096, "占用进程过多，请关闭游戏后重试");
            entries.resize(needed as usize, RM_PROCESS_INFO::default());
            continue;
        }
        result.ok().context("无法读取文件占用进程")?;
        ensure!(
            result == ERROR_SUCCESS && count as usize <= entries.len(),
            "占用检查结果无效"
        );
        entries.truncate(count as usize);
        if entries.is_empty() {
            // An empty Restart Manager report does not establish that the
            // original access denial or sharing violation is gone.
            confirm_released(&files)?;
            return Ok(Vec::new());
        }
        let mut processes = BTreeMap::new();
        for info in entries {
            let pid = info.Process.dwProcessId;
            let created = (u64::from(info.Process.ProcessStartTime.dwHighDateTime) << 32)
                | u64::from(info.Process.ProcessStartTime.dwLowDateTime);
            let protected = protected_process(pid, &info);
            let mut process = BlockingProcess {
                pid,
                name: from_wide(&info.strAppName),
                path: None,
                created: None,
                locked_files: files.clone(),
                protected,
            };
            // SAFETY: Read-only process handle is RAII-owned; query buffer is
            // initialized, bounded, and used only on API success. RM creation
            // time is compared to avoid substituting a reused PID.
            unsafe {
                if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                    let h = Handle(h);
                    let mut buf = vec![0; 32768];
                    let mut size = buf.len() as u32;
                    if process_created(h.0).ok() == Some(created)
                        && QueryFullProcessImageNameW(
                            h.0,
                            PROCESS_NAME_WIN32,
                            PWSTR(buf.as_mut_ptr()),
                            &mut size,
                        )
                        .is_ok()
                    {
                        let path = PathBuf::from(from_wide(&buf[..size as usize]));
                        process.name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or(process.name);
                        process.path = Some(path);
                        process.created = Some(created);
                    }
                }
            }
            processes.insert(pid, process);
        }
        return Ok(processes.into_values().collect());
    }
    bail!("占用进程正在变化，请稍后重试")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_named_holder_does_not_clear_an_unreleased_lock() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("test.log");
        std::fs::write(&file, b"unchanged")?;
        let paths = std::slice::from_ref(&file);
        let held = OpenOptions::new().read(true).share_mode(3).open(&file)?;
        let error = confirm_released(paths).unwrap_err();
        assert_eq!(
            error
                .downcast_ref::<std::io::Error>()
                .unwrap()
                .raw_os_error(),
            Some(32)
        );
        drop(held);
        confirm_released(paths)?;
        assert_eq!(std::fs::read(&file)?, b"unchanged");
        std::fs::remove_file(&file)?;
        confirm_released(paths)
    }

    #[test]
    fn indexing_helpers_cannot_be_ended_even_with_a_verified_identity() {
        let mut process = BlockingProcess {
            pid: 10001,
            name: "game.exe".into(),
            path: Some(PathBuf::from(r"C:\test\game.exe")),
            created: Some(1),
            locked_files: vec![PathBuf::from(r"C:\test\game.log")],
            protected: false,
        };
        assert!(process.can_terminate());
        for name in [
            "SearchProtocolHost.exe",
            "SEARCHFILTERHOST.EXE",
            "searchindexer.exe",
        ] {
            process.name = name.into();
            process.path = Some(PathBuf::from(r"C:\Windows\System32").join(name));
            assert!(!process.can_terminate());
        }
    }

    #[test]
    fn services_shell_critical_and_self_are_never_terminable() {
        let mut info = RM_PROCESS_INFO::default();
        assert!(!protected_process(12345, &info));
        for pid in [0, 4, std::process::id()] {
            assert!(protected_process(pid, &info));
        }
        for kind in [RmService, RmCritical, RmExplorer] {
            info.ApplicationType = kind;
            assert!(protected_process(12345, &info));
        }
        info = RM_PROCESS_INFO::default();
        info.strServiceShortName[0] = b'x' as u16;
        assert!(protected_process(12345, &info));
    }
}
