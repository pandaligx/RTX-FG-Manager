use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeSet,
    ffi::OsStr,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};
use windows::{
    Win32::{
        Foundation::*,
        Security::{Cryptography::*, WinTrust::*},
        Storage::FileSystem::*,
        System::{Diagnostics::ToolHelp::*, Threading::*},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{PCWSTR, PWSTR, w},
};
mod file_locks;
pub use file_locks::processes_holding_files;
pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}
/// Read Windows' animation preference without changing any system setting.
pub fn reduced_motion() -> bool {
    let mut enabled = windows::core::BOOL(1);
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL to this live buffer.
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut enabled as *mut windows::core::BOOL).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
            && !enabled.as_bool()
    }
}
/// Match GPUI's Windows DisplayId to the monitor under the launch pointer.
pub fn launch_monitor() -> Option<u64> {
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
    let mut point = POINT::default();
    // SAFETY: point is writable; MonitorFromPoint returns a borrowed monitor handle.
    unsafe {
        GetCursorPos(&mut point).ok()?;
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        (!monitor.0.is_null()).then_some(monitor.0 as u64)
    }
}
pub fn from_wide(s: &[u16]) -> String {
    String::from_utf16_lossy(&s[..s.iter().position(|n| *n == 0).unwrap_or(s.len())])
}
pub struct Handle(pub HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: This wrapper owns its valid handle and closes it exactly once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
pub struct GameLock(Handle);
impl Drop for GameLock {
    fn drop(&mut self) {
        // SAFETY: Successful construction acquired this mutex on the same thread.
        unsafe {
            let _ = ReleaseMutex(self.0.0);
        }
    }
}
pub fn game_lock(dir: &Path) -> Result<GameLock> {
    named_lock(&format!(
        "Local\\RTXFG-v3-{}",
        crate::core::hash(crate::core::key(dir).as_bytes())
    ))
}
/// Queue background cache operations without weakening the fail-fast game lock.
/// The callback runs once on contention, on the waiting worker thread.
pub fn cache_lock_wait(
    dir: &Path,
    cancel: &std::sync::atomic::AtomicBool,
    mut waiting: impl FnMut(),
) -> Result<GameLock> {
    use std::{
        sync::atomic::Ordering,
        time::{Duration, Instant},
    };
    let name = wide(format!(
        "Local\\RTXFG-v3-{}",
        crate::core::hash(crate::core::key(dir).as_bytes())
    ));
    let deadline = Instant::now() + Duration::from_secs(15 * 60);
    let mut notified = false;
    // SAFETY: The named mutex handle stays owned on this thread. A successful
    // wait transfers ownership to GameLock, whose Drop releases the mutex.
    unsafe {
        let handle = Handle(CreateMutexW(None, false, PCWSTR(name.as_ptr()))?);
        loop {
            ensure!(!cancel.load(Ordering::Relaxed), "操作已取消");
            match WaitForSingleObject(handle.0, 100) {
                WAIT_OBJECT_0 | WAIT_ABANDONED => {
                    let guard = GameLock(handle);
                    ensure!(!cancel.load(Ordering::Relaxed), "操作已取消");
                    return Ok(guard);
                }
                WAIT_TIMEOUT => {
                    if !notified {
                        waiting();
                        notified = true;
                    }
                    ensure!(
                        Instant::now() < deadline,
                        "等待其他下载任务超时，请稍后重试"
                    );
                }
                _ => return Err(windows::core::Error::from_thread().into()),
            }
        }
    }
}
fn named_lock(name: &str) -> Result<GameLock> {
    named_lock_timeout(name, 0)
}
/// Resource extraction happens on workers; concurrent startup checks may share it.
pub fn resource_lock(dir: &Path) -> Result<GameLock> {
    named_lock_timeout(
        &format!(
            "Local\\RTXFG-v3-{}",
            crate::core::hash(crate::core::key(dir).as_bytes())
        ),
        5_000,
    )
}
fn named_lock_timeout(name: &str, timeout_ms: u32) -> Result<GameLock> {
    let name = wide(name);
    // SAFETY: Name is NUL-terminated; acquired handle remains owned by GameLock.
    unsafe {
        let h = Handle(CreateMutexW(None, false, PCWSTR(name.as_ptr()))?);
        let code = WaitForSingleObject(h.0, timeout_ms);
        ensure!(
            code == WAIT_OBJECT_0 || code == WAIT_ABANDONED,
            "另一个管理器正在操作该游戏"
        );
        Ok(GameLock(h))
    }
}
pub fn instance_lock(data: &Path) -> Result<GameLock> {
    named_lock(&format!(
        "Local\\RTXFG-UI-{}{}",
        crate::core::hash(crate::core::key(data).as_bytes()),
        if is_admin() { "True" } else { "False" }
    ))
}
pub fn rename_no_replace(src: &Path, dst: &Path) -> Result<()> {
    let a = wide(src);
    let b = wide(dst);
    // SAFETY: Both paths have stable NUL-terminated buffers. Flags prohibit overwrite.
    unsafe {
        MoveFileExW(
            PCWSTR(a.as_ptr()),
            PCWSTR(b.as_ptr()),
            MOVEFILE_WRITE_THROUGH,
        )?;
    }
    Ok(())
}
pub fn replace_existing(src: &Path, dst: &Path) -> Result<()> {
    let a = wide(src);
    let b = wide(dst);
    // SAFETY: Both paths have stable NUL-terminated buffers. The source is a
    // fully written staging file on the same volume as the destination.
    unsafe {
        MoveFileExW(
            PCWSTR(a.as_ptr()),
            PCWSTR(b.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )?;
    }
    Ok(())
}
pub fn running_in_directory(dir: &Path) -> Result<Vec<String>> {
    running_in_directory_impl(dir, None)
}
/// Cleanup of a separately selected plugin folder still checks a game's process
/// after its original installation directory was removed. Access-denied and
/// other filesystem errors remain errors, never an assumed stopped process.
pub fn running_in_directory_or_missing(dir: &Path, expected_exe: &Path) -> Result<Vec<String>> {
    running_in_directory_impl(dir, Some(expected_exe))
}
#[derive(Clone, Debug)]
pub struct BlockingProcess {
    pub pid: u32,
    pub name: String,
    pub path: Option<PathBuf>,
    pub created: Option<u64>,
    locked_files: Vec<PathBuf>,
    protected: bool,
}
impl BlockingProcess {
    pub fn holds_patch_files(&self) -> bool {
        !self.locked_files.is_empty()
    }
    pub fn can_terminate(&self) -> bool {
        !self.protected
            && !file_locks::search_reader(&self.name)
            && self.path.is_some()
            && self.created.is_some()
            && ![0, 4, std::process::id()].contains(&self.pid)
    }
}
fn running_in_directory_impl(dir: &Path, expected_exe: Option<&Path>) -> Result<Vec<String>> {
    Ok(processes_in_directory(dir, expected_exe)?
        .into_iter()
        .map(|p| p.name)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect())
}
fn process_created(handle: HANDLE) -> Result<u64> {
    let (mut created, mut exit, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: The caller owns a live process handle; all FILETIME outputs are valid.
    unsafe {
        GetProcessTimes(handle, &mut created, &mut exit, &mut kernel, &mut user)?;
    }
    Ok((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}
/// Only invoked after the UI confirms this exact process snapshot. Recheck path
/// and creation time on the same handle used to terminate, preventing PID reuse.
pub fn terminate_confirmed(process: &BlockingProcess) -> Result<()> {
    ensure!(
        process.can_terminate(),
        "无法核实进程身份，请在任务管理器中处理"
    );
    // A user may leave the confirmation open. Do not stop a helper which has
    // already released this game's files, or a service identified by a recheck.
    if !process.locked_files.is_empty() {
        let current = processes_holding_files(&process.locked_files)?;
        let Some(holder) = current.iter().find(|p| p.pid == process.pid) else {
            return Ok(());
        };
        ensure!(
            holder.can_terminate() && holder.created == process.created,
            "进程身份已变化，未结束任何新进程；请重新检测"
        );
    }
    // SAFETY: Every acquired handle is owned by RAII. Paths, time and wait result
    // are checked before terminating only the user-confirmed process instance.
    unsafe {
        let handle = match OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE,
            false,
            process.pid,
        ) {
            Ok(h) => Handle(h),
            Err(e) if e.code() == windows::core::HRESULT::from_win32(ERROR_INVALID_PARAMETER.0) => {
                return Ok(());
            }
            Err(e) => return Err(e.into()),
        };
        if WaitForSingleObject(handle.0, 0) == WAIT_OBJECT_0 {
            return Ok(());
        }
        let mut buf = vec![0; 32768];
        let mut size = buf.len() as u32;
        QueryFullProcessImageNameW(
            handle.0,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut size,
        )?;
        let current = PathBuf::from(from_wide(&buf[..size as usize]));
        ensure!(
            process
                .path
                .as_ref()
                .is_some_and(|p| crate::core::key(p) == crate::core::key(&current))
                && process.created == Some(process_created(handle.0)?),
            "进程身份已变化，未结束任何新进程；请重新检测"
        );
        let mut critical = windows::core::BOOL::default();
        IsProcessCritical(handle.0, &mut critical)?;
        ensure!(!critical.as_bool(), "不能结束系统关键进程");
        TerminateProcess(handle.0, 1)?;
        ensure!(
            WaitForSingleObject(handle.0, 5000) == WAIT_OBJECT_0,
            "进程尚未完全退出，请稍后重新检测"
        );
    }
    Ok(())
}
pub fn processes_in_directory(
    dir: &Path,
    expected_exe: Option<&Path>,
) -> Result<Vec<BlockingProcess>> {
    let mut names: BTreeSet<_> = match std::fs::read_dir(dir) {
        Ok(entries) => entries
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.path()
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("exe"))
            })
            .map(|e| e.file_name().to_string_lossy().to_lowercase())
            .collect(),
        Err(error) if expected_exe.is_some() && error.kind() == std::io::ErrorKind::NotFound => {
            BTreeSet::new()
        }
        Err(error) => return Err(error.into()),
    };
    if let Some(name) = expected_exe.and_then(Path::file_name) {
        names.insert(name.to_string_lossy().to_lowercase());
    }
    let mut result = Vec::new();
    // SAFETY: All Win32 structures are initialized to their ABI sizes, buffers stay
    // live for each call, and every snapshot/process handle is released by RAII.
    unsafe {
        let snapshot = Handle(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?);
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot.0, &mut entry).is_ok();
        while more {
            if ![0, 4, std::process::id()].contains(&entry.th32ProcessID) {
                let name = from_wide(&entry.szExeFile);
                let mut resolved = false;
                if let Ok(h) = OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION,
                    false,
                    entry.th32ProcessID,
                ) {
                    let h = Handle(h);
                    let mut buf = vec![0; 32768];
                    let mut size = buf.len() as u32;
                    if QueryFullProcessImageNameW(
                        h.0,
                        PROCESS_NAME_WIN32,
                        PWSTR(buf.as_mut_ptr()),
                        &mut size,
                    )
                    .is_ok()
                    {
                        resolved = true;
                        let p = PathBuf::from(from_wide(&buf[..size as usize]));
                        if p.parent()
                            .is_some_and(|p| crate::core::key(p) == crate::core::key(dir))
                        {
                            result.push(BlockingProcess {
                                pid: entry.th32ProcessID,
                                name: name.clone(),
                                path: Some(p),
                                created: process_created(h.0).ok(),
                                locked_files: Vec::new(),
                                protected: false,
                            });
                        }
                    }
                }
                if !resolved && names.contains(&name.to_lowercase()) {
                    result.push(BlockingProcess {
                        pid: entry.th32ProcessID,
                        name,
                        path: None,
                        created: None,
                        locked_files: Vec::new(),
                        protected: true,
                    });
                }
            }
            more = Process32NextW(snapshot.0, &mut entry).is_ok();
        }
    }
    Ok(result)
}
/// One fresh snapshot for the library. Never terminate a game to change a GPU name.
pub fn ensure_games_stopped_for_gpu(games: &[crate::scanner::Game]) -> Result<()> {
    let mut paths = BTreeSet::new();
    let mut names = BTreeSet::new();
    for g in games {
        for exe in std::iter::once(&g.exe)
            .chain(&g.targets)
            .chain(&g.cleanup_only)
        {
            let path = Path::new(exe);
            if let Some(file) = path.file_name() {
                names.insert(file.to_string_lossy().to_lowercase());
                paths.insert(crate::core::key(path));
            }
        }
    }
    if names.is_empty() {
        return Ok(());
    }
    // SAFETY: Snapshot and process handles are scoped by Handle. Each call
    // receives an initialized entry or a live, sized UTF-16 buffer.
    unsafe {
        let snapshot = Handle(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?);
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        Process32FirstW(snapshot.0, &mut entry)?;
        loop {
            let name = from_wide(&entry.szExeFile);
            if names.contains(&name.to_lowercase()) && entry.th32ProcessID != std::process::id() {
                let path = OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION,
                    false,
                    entry.th32ProcessID,
                )
                .ok()
                .map(Handle)
                .and_then(|handle| {
                    let mut buf = vec![0; 32768];
                    let mut len = buf.len() as u32;
                    QueryFullProcessImageNameW(
                        handle.0,
                        PROCESS_NAME_WIN32,
                        PWSTR(buf.as_mut_ptr()),
                        &mut len,
                    )
                    .ok()?;
                    Some(PathBuf::from(from_wide(&buf[..len as usize])))
                });
                ensure!(
                    path.is_some_and(|p| !paths.contains(&crate::core::key(&p))),
                    "请先退出游戏再修改或还原显卡名称：{name}"
                );
            }
            match Process32NextW(snapshot.0, &mut entry) {
                Ok(()) => {}
                Err(e) if e.code() == windows::core::HRESULT::from_win32(ERROR_NO_MORE_FILES.0) => {
                    break;
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
    Ok(())
}

pub fn is_admin() -> bool {
    // SAFETY: IsUserAnAdmin takes no pointers and only queries the current token.
    unsafe { IsUserAnAdmin().as_bool() }
}
pub fn open(target: &str) -> Result<()> {
    let s = wide(target);
    // SAFETY: Fixed verb and owned NUL-terminated target; this does not invoke a shell command string.
    unsafe {
        ensure!(
            ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(s.as_ptr()),
                None,
                None,
                SW_SHOWNORMAL
            )
            .0 as isize
                > 32,
            "无法打开目标"
        );
    }
    Ok(())
}
pub fn elevate(data: &Path) -> Result<()> {
    let exe = wide(std::env::current_exe()?);
    let s = data.to_string_lossy();
    ensure!(!s.contains('"'), "无效路径");
    let params = wide(format!("--data-dir \"{}\"", s.trim_end_matches('\\')));
    // SAFETY: runas is the Windows UAC verb. No arbitrary command concatenation is used.
    unsafe {
        ensure!(
            ShellExecuteW(
                None,
                w!("runas"),
                PCWSTR(exe.as_ptr()),
                PCWSTR(params.as_ptr()),
                None,
                SW_SHOWNORMAL
            )
            .0 as isize
                > 32,
            "未获得管理员权限，原窗口保留"
        );
    }
    Ok(())
}

pub fn elevated_gpu_action(encoded: &str, action: &str) -> Result<()> {
    ensure!(
        encoded.len() <= 8192
            && encoded
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"+/=".contains(&c)),
        "无效设备参数"
    );
    ensure!(
        crate::gpu_alias::action_name(action).is_ok()
            && action
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b':'),
        "无效名称操作"
    );
    let exe = wide(std::env::current_exe()?);
    let params = wide(format!("--gpu-name-action {encoded} {action}"));
    // SAFETY: Run only this executable with fixed-mode, base64-only arguments.
    // Worker waits on its own owned helper handle; the GUI remains responsive.
    unsafe {
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            lpVerb: w!("runas"),
            lpFile: PCWSTR(exe.as_ptr()),
            lpParameters: PCWSTR(params.as_ptr()),
            nShow: SW_HIDE.0,
            ..Default::default()
        };
        ShellExecuteExW(&mut info).context("未获得管理员权限，操作未完成")?;
        ensure!(!info.hProcess.is_invalid(), "无法跟踪显卡名称操作");
        let process = Handle(info.hProcess);
        ensure!(
            WaitForSingleObject(process.0, INFINITE) == WAIT_OBJECT_0,
            "无法等待显卡名称操作完成"
        );
        let mut code = 1;
        GetExitCodeProcess(process.0, &mut code)?;
        ensure!(
            code == 0,
            "显卡名称操作未完成，请检查管理员权限、驱动状态及原名备份"
        );
    }
    Ok(())
}
pub fn language() -> String {
    // SAFETY: Query-only API with no memory parameters.
    let id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() } & 0x3ff;
    match id {
        4 => "zh-CN",
        25 => "ru",
        17 => "ja",
        18 => "ko",
        _ => "en",
    }
    .into()
}
pub fn region() -> String {
    let mut buf = [0; 16]; // SAFETY: The API receives a sized, mutable UTF-16 slice.
    let count = unsafe { windows::Win32::Globalization::GetUserDefaultGeoName(&mut buf) };
    if count <= 0 || from_wide(&buf).eq_ignore_ascii_case("CN") {
        "domestic"
    } else {
        "github"
    }
    .into()
}
pub fn dark() -> bool {
    use winreg::{RegKey, enums::*};
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize")
        .and_then(|k| k.get_value::<u32, _>("AppsUseLightTheme"))
        .unwrap_or(1)
        == 0
}
pub fn build() -> u32 {
    use winreg::{RegKey, enums::*};
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion")
        .and_then(|k| k.get_value::<String, _>("CurrentBuildNumber"))
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}
pub fn drives() -> Vec<PathBuf> {
    // SAFETY: System enumeration and fixed three-character drive-root strings.
    unsafe {
        let mask = GetLogicalDrives();
        (0..26)
            .filter_map(|i| {
                let p = format!("{}:\\", (b'A' + i) as char);
                let w = wide(&p);
                if mask & (1 << i) != 0 && GetDriveTypeW(PCWSTR(w.as_ptr())) == 3 {
                    Some(PathBuf::from(p))
                } else {
                    None
                }
            })
            .collect()
    }
}
pub fn gpu_names() -> Result<Vec<(String, i32)>> {
    let root = PathBuf::from(std::env::var_os("SystemRoot").context("Missing SystemRoot")?);
    let path = root.join("System32/nvcuda.dll");
    // SAFETY: Load only the system CUDA driver; symbols use the documented CUDA
    // driver ABI, sized writable buffers and handles valid for the library lifetime.
    unsafe {
        let dll = libloading::Library::new(path)?;
        let init: libloading::Symbol<unsafe extern "system" fn(u32) -> i32> =
            dll.get(b"cuInit\0")?;
        ensure!(init(0) == 0, "CUDA 初始化失败");
        let count_fn: libloading::Symbol<unsafe extern "system" fn(*mut i32) -> i32> =
            dll.get(b"cuDeviceGetCount\0")?;
        let get: libloading::Symbol<unsafe extern "system" fn(*mut i32, i32) -> i32> =
            dll.get(b"cuDeviceGet\0")?;
        let name_fn: libloading::Symbol<unsafe extern "system" fn(*mut u8, i32, i32) -> i32> =
            dll.get(b"cuDeviceGetName\0")?;
        let cc: libloading::Symbol<unsafe extern "system" fn(*mut i32, *mut i32, i32) -> i32> =
            dll.get(b"cuDeviceComputeCapability\0")?;
        let mut n = 0;
        ensure!(
            count_fn(&mut n) == 0 && (0..32).contains(&n),
            "CUDA 查询失败"
        );
        let mut rows = Vec::new();
        for i in 0..n {
            let (mut dev, mut major, mut minor) = (0, 0, 0);
            let mut name = [0; 256];
            ensure!(
                get(&mut dev, i) == 0
                    && name_fn(name.as_mut_ptr(), 256, dev) == 0
                    && cc(&mut major, &mut minor, dev) == 0,
                "CUDA 查询失败"
            );
            rows.push((
                String::from_utf8_lossy(&name[..name.iter().position(|b| *b == 0).unwrap_or(256)])
                    .into(),
                major * 10 + minor,
            ));
        }
        Ok(rows)
    }
}
#[derive(Debug, serde::Serialize)]
pub struct Signature {
    pub status: String,
    pub thumbprint: String,
    pub version: String,
    pub name: String,
}
pub fn file_version(path: &Path) -> Result<(String, String)> {
    let wpath = wide(path);
    // SAFETY: Windows validates its version resource; all returned pointers are used
    // only while the backing buffer lives and checked against its address range.
    unsafe {
        let size = GetFileVersionInfoSizeW(PCWSTR(wpath.as_ptr()), None);
        ensure!(size > 0 && size < 1024 * 1024, "文件版本信息无效");
        let mut block = vec![0u8; size as usize];
        GetFileVersionInfoW(
            PCWSTR(wpath.as_ptr()),
            None,
            size,
            block.as_mut_ptr().cast(),
        )?;
        let query = |s: &str| -> Result<Vec<u8>> {
            let w = wide(s);
            let (mut ptr, mut len) = (std::ptr::null_mut(), 0);
            ensure!(
                VerQueryValueW(
                    block.as_ptr().cast(),
                    PCWSTR(w.as_ptr()),
                    &mut ptr,
                    &mut len
                )
                .as_bool(),
                "缺少文件版本字段"
            );
            let bytes = if s == "\\" || s == "\\VarFileInfo\\Translation" {
                len as usize
            } else {
                len as usize * 2
            };
            ensure!(
                !ptr.is_null()
                    && (ptr as usize) >= block.as_ptr() as usize
                    && (ptr as usize)
                        .checked_add(bytes)
                        .is_some_and(|end| end <= block.as_ptr() as usize + block.len()),
                "版本字段越界"
            );
            Ok(std::slice::from_raw_parts(ptr.cast::<u8>(), bytes).to_vec())
        };
        let fixed = query("\\")?;
        ensure!(fixed.len() >= 16, "无效固定版本信息");
        let ms = u32::from_le_bytes(fixed[8..12].try_into()?);
        let ls = u32::from_le_bytes(fixed[12..16].try_into()?);
        let version = format!("{}.{}.{}", ms >> 16, ms & 65535, ls >> 16);
        let translations = query("\\VarFileInfo\\Translation")?;
        let mut name = String::new();
        for t in translations.as_chunks::<4>().0 {
            let locale = u16::from_le_bytes([t[0], t[1]]);
            let page = u16::from_le_bytes([t[2], t[3]]);
            if let Ok(v) = query(&format!(
                "\\StringFileInfo\\{locale:04x}{page:04x}\\InternalName"
            )) {
                name = from_wide(
                    &v.as_chunks::<2>()
                        .0
                        .iter()
                        .map(|b| u16::from_le_bytes([b[0], b[1]]))
                        .collect::<Vec<_>>(),
                );
                break;
            }
        }
        Ok((version, name))
    }
}
pub(crate) fn authenticode_thumbprint(path: &Path) -> Result<String> {
    let wpath = wide(path);
    // SAFETY: Trust structures use exact ABI sizes, the file-name buffer lives until
    // WTD_STATEACTION_CLOSE, and provider pointers are read only after success.
    unsafe {
        let mut file = WINTRUST_FILE_INFO {
            cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
            pcwszFilePath: PCWSTR(wpath.as_ptr()),
            ..Default::default()
        };
        let mut data = WINTRUST_DATA {
            cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
            dwUIChoice: WTD_UI_NONE,
            fdwRevocationChecks: WTD_REVOKE_NONE,
            dwUnionChoice: WTD_CHOICE_FILE,
            dwStateAction: WTD_STATEACTION_VERIFY,
            ..Default::default()
        };
        data.Anonymous.pFile = &mut file;
        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let status = WinVerifyTrust(
            HWND(std::ptr::null_mut()),
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        );
        let outcome = (|| -> Result<String> {
            ensure!(status == 0, "更新文件的发布者签名无效：{status:#x}");
            let provider = WTHelperProvDataFromStateData(data.hWVTStateData);
            ensure!(!provider.is_null(), "签名提供程序无效");
            let signer = WTHelperGetProvSignerFromChain(provider, 0, false, 0);
            ensure!(
                !signer.is_null() && (*signer).csCertChain > 0 && !(*signer).pasCertChain.is_null(),
                "签名证书链无效"
            );
            let cert = (*(*signer).pasCertChain).pCert;
            ensure!(!cert.is_null(), "签名证书缺失");
            let mut hash = [0u8; 20];
            let mut len = 20;
            CertGetCertificateContextProperty(
                cert,
                CERT_SHA1_HASH_PROP_ID,
                Some(hash.as_mut_ptr().cast()),
                &mut len,
            )?;
            ensure!(len == 20, "证书指纹无效");
            Ok(hash.iter().map(|b| format!("{b:02X}")).collect())
        })();
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        let _ = WinVerifyTrust(
            HWND(std::ptr::null_mut()),
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        );
        outcome
    }
}
pub fn verify_signature(path: &Path) -> Result<Signature> {
    let thumbprint = authenticode_thumbprint(path)?;
    let (version, name) = file_version(path)?;
    ensure!(
        thumbprint == crate::updater::PUBLISHER && name == "RTXManager",
        "更新文件的发布者签名无效"
    );
    Ok(Signature {
        status: "Valid".into(),
        thumbprint,
        version,
        name,
    })
}
pub fn wait_process(pid: u32, timeout: u32) -> Result<()> {
    // SAFETY: This only opens a synchronization handle; it never terminates a process.
    unsafe {
        match OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            Ok(h) => {
                let h = Handle(h);
                ensure!(
                    WaitForSingleObject(h.0, timeout) == WAIT_OBJECT_0,
                    "请先退出旧版管理器"
                );
            }
            Err(e) => ensure!(
                e.code() == windows::core::HRESULT::from_win32(87),
                "无法等待旧版管理器退出"
            ),
        }
    }
    Ok(())
}
pub fn message(title: &str, text: &str) {
    let t = wide(title);
    let b = wide(text);
    // SAFETY: Stable NUL-terminated strings and no owner pointer.
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(b.as_ptr()),
            PCWSTR(t.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}
