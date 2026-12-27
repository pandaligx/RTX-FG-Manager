//! Silver Palace's UE settings belong to the game, not to the patch archive.
//! Only the installed original bugfix2 client owns this reversible adjustment.
use crate::diagnostics::IniSyntax;
use crate::{core, diagnostics, presets, upstream040, win};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{fs, io::Write, path::Path};

const RECEIPT: &str = "silver-palace-engine.json";
const ENGINE: &str = "Saved/Config/WindowsClient/Engine.ini";
const RENDERER: &str = "/Script/Engine.RendererSettings";
// The game requests DLSS-G. Only the patch selects XeSS as its output.
// Native XeFG and FidelityFX would route around the patch before it starts.
const LOADERS: [(&str, &str); 3] = [
    ("r.XeFG.Load", "0"),
    ("r.Streamline.DLSSG.Load", "1"),
    ("r.FidelityFX.FI.Load", "0"),
];
const SETTINGS: &str = "SystemSettings";
const KEYS: [&str; 2] = [
    "r.NGX.DLSS.DilateMotionVectors",
    "r.Streamline.DilateMotionVectors",
];
pub const NOTICE: &str = "将备份 Engine.ini 并设为只读。切回 DLSS 或卸载补丁时自动还原。";

fn project(exe: &Path) -> Option<&Path> {
    let mut path = exe;
    for part in ["SilverPalaceClient-Win64-Shipping.exe", "Win64", "Binaries"] {
        if !path.file_name()?.eq_ignore_ascii_case(part) {
            return None;
        }
        path = path.parent()?;
    }
    path.file_name()?
        .eq_ignore_ascii_case("SilverPalace")
        .then_some(path)
}

pub fn eligible(exe: &Path, scheme: &str, version: Option<&str>) -> bool {
    scheme == upstream040::SCHEME && version == Some(upstream040::BUGFIX2) && project(exe).is_some()
}

pub fn uses_xess(values: &presets::Values) -> bool {
    values.get("enabled").is_none_or(|v| v == "1")
        && values
            .get("fg_engine")
            .is_some_and(|v| v.eq_ignore_ascii_case("XeSS"))
}

fn active(ini: &[u8]) -> Result<bool> {
    let (text, _) = diagnostics::decode_ini(ini)?;
    Ok(
        diagnostics::ini_value(&text, "General", "Enabled")?.is_none_or(|v| v == "1")
            && diagnostics::ini_value(&text, "FrameGeneration", "Engine")?
                .is_some_and(|v| v.eq_ignore_ascii_case("XeSS")),
    )
}

/// Catch invalid or ambiguous game files before a new patch or a shared
/// recipe publishes any files. sync_locked repeats this under the lock.
fn check_engine(target: &core::DeploymentTarget) -> Result<()> {
    let Some(root) = project(&target.game_exe) else {
        return Ok(());
    };
    if !target.is_custom() {
        let path = root.join(ENGINE);
        let current = State::read(&path)?;
        let receipt = core::no_links(&target.directory.join(core::OWN).join(RECEIPT))?;
        if receipt.try_exists()? {
            read_backup(&receipt)?
                .reconcile(&target.game_exe, &current)?
                .with_patch()?;
        } else {
            current.with_patch()?;
        }
    }
    Ok(())
}

pub(crate) fn check_shared(
    target: &core::DeploymentTarget,
    scheme: &str,
    version: &str,
    values: &presets::Values,
) -> Result<()> {
    if eligible(&target.game_exe, scheme, Some(version)) && uses_xess(values) {
        check_engine(target)?;
    }
    Ok(())
}

fn check_scheme(target: &core::DeploymentTarget, record: &core::Record) -> bool {
    record.backend == upstream040::BACKEND
        && record.scheme_id.as_deref() == Some(upstream040::SCHEME)
        && !target.is_custom()
        && project(&target.game_exe).is_some()
}

pub(crate) fn check_install(
    target: &core::DeploymentTarget,
    record: &core::Record,
    ini: &[u8],
) -> Result<()> {
    if check_scheme(target, record)
        && record.upstream_version.as_deref() == Some(upstream040::BUGFIX2)
        && active(ini)?
    {
        check_engine(target)?;
    }
    Ok(())
}

fn patched(bytes: &[u8], renderer: Option<IniSyntax>) -> Result<Vec<u8>> {
    let mut out = bytes.to_vec();
    // Schema 1/2 only wrote the motion-vector keys. Reproduce those exact
    // bytes when checking an existing backup, even if it selected native XeFG.
    if let Some(syntax) = renderer {
        let (text, encoding) = diagnostics::decode_ini(bytes)?;
        // Put a missing renderer section before the other sections. Appending
        // it would also add a newline to the user's last, unrelated setting.
        let mut has_renderer = false;
        for line in text.lines() {
            if syntax
                .section(line.trim())?
                .is_some_and(|s| s.eq_ignore_ascii_case(RENDERER))
            {
                has_renderer = true;
                break;
            }
        }
        if !has_renderer {
            let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
            let start: usize = text
                .split_inclusive('\n')
                .take_while(|line| !line.trim_start().starts_with('['))
                .map(str::len)
                .sum();
            let (head, rest) = text.split_at(start);
            let join = if head.is_empty() || head.ends_with('\n') {
                ""
            } else {
                eol
            };
            out =
                diagnostics::encode_ini(&format!("{head}{join}[{RENDERER}]{eol}{rest}"), encoding);
        }
        for (key, value) in LOADERS {
            if diagnostics::ini_value(&text, RENDERER, key)?.as_deref() != Some(value) {
                out = diagnostics::edit_ini(&out, RENDERER, key, value)?;
            }
        }
    }
    for key in KEYS {
        out = diagnostics::edit_ini(&out, SETTINGS, key, "0")?;
    }
    ensure!(
        out.len() as u64 <= core::CONFIG_LIMIT,
        "Engine.ini 文件过大"
    );
    Ok(out)
}

// The game rewrites this specific three-switch file in arbitrary order on exit.
// Never sort general UE config: array entries and repeated settings can be ordered.
fn renderer_switches(bytes: &[u8]) -> Option<[u8; 3]> {
    let mut lines = std::str::from_utf8(bytes).ok()?.lines();
    if lines.next()? != "[/Script/Engine.RendererSettings]" {
        return None;
    }
    let mut values = [None; 3];
    for line in lines {
        let (name, v) = line.split_once('=')?;
        let slot = match name {
            "r.Streamline.DLSSG.Load" => 0,
            "r.XeFG.Load" => 1,
            "r.FidelityFX.FI.Load" => 2,
            _ => return None,
        };
        if !matches!(v, "0" | "1") || values[slot].replace(v.as_bytes()[0]).is_some() {
            return None;
        }
    }
    Some([values[0]?, values[1]?, values[2]?])
}

// Keep settings added while the game was writable. The three renderer
// switches are one selection: never combine parts of two different engines.
fn restore_edits(original: &[u8], current: &[u8], manage_loaders: bool) -> Result<Vec<u8>> {
    if let Some(old) = renderer_switches(original)
        && let Some(live) = renderer_switches(current)
        && (live == old || (manage_loaders && live == *b"100"))
    {
        return Ok(original.to_vec());
    }
    let (before, _) = diagnostics::decode_ini(original)?;
    let (now, _) = diagnostics::decode_ini(current)?;
    let mut restored = current.to_vec();
    for key in KEYS {
        let prev = diagnostics::ini_value(&before, SETTINGS, key)?;
        let live = diagnostics::ini_value(&now, SETTINGS, key)?;
        if live == prev {
            continue;
        }
        ensure!(
            live.as_deref() == Some("0"),
            "Engine.ini 中的运动矢量设置已被其他程序修改，原文件和备份均已保留。"
        );
        restored = if let Some(prev) = prev {
            diagnostics::edit_ini(&restored, SETTINGS, key, &prev)?
        } else {
            diagnostics::remove_ini_key(&restored, SETTINGS, key)?
        };
    }
    let mut undo_loaders = manage_loaders;
    if manage_loaders {
        for (key, value) in LOADERS {
            if diagnostics::ini_value(&now, RENDERER, key)?.as_deref() != Some(value) {
                // A player or the game selected another renderer after the install.
                undo_loaders = false;
            }
        }
    }
    if undo_loaders {
        for (key, value) in LOADERS {
            let prev = diagnostics::ini_value(&before, RENDERER, key)?;
            match prev.as_deref() {
                Some(v) if v == value => {}
                Some(v) => restored = diagnostics::edit_ini(&restored, RENDERER, key, v)?,
                None => restored = diagnostics::remove_ini_key(&restored, RENDERER, key)?,
            }
        }
    }
    for header in ["[SystemSettings]", "[/Script/Engine.RendererSettings]"] {
        if (header != "[SystemSettings]" && !undo_loaders)
            || before
                .lines()
                .any(|l| l.trim().eq_ignore_ascii_case(header))
        {
            continue;
        }
        let (text, encoding) = diagnostics::decode_ini(&restored)?;
        let mut lines = text.split_inclusive('\n').peekable();
        let mut out = String::with_capacity(text.len());
        while let Some(line) = lines.next() {
            if line.trim_end_matches(['\r', '\n']) == header
                && lines.peek().is_none_or(|l| l.trim().starts_with('['))
            {
                continue;
            }
            out.push_str(line);
        }
        restored = diagnostics::encode_ini(&out, encoding);
    }
    Ok(restored)
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Backup {
    schema: u8,
    game: String,
    original: Option<String>,
    readonly: bool,
    #[cfg(unix)]
    mode: u32,
    created_dirs: u8,
    applied_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    original_hash: Option<String>,
}

fn read_backup(receipt: &Path) -> Result<Backup> {
    Ok(serde_json::from_slice(&core::read_bounded(
        receipt,
        2 * core::CONFIG_LIMIT,
    )?)?)
}

impl Backup {
    fn new(exe: &Path, path: &Path, file: &State, applied: &[u8]) -> Result<Self> {
        let mut created_dirs = 0;
        for dir in path.ancestors().skip(1).take(3) {
            if dir.try_exists()? {
                break;
            }
            created_dirs += 1;
        }
        Ok(Self {
            schema: 3,
            game: core::key(exe),
            original: file.bytes.as_deref().map(|v| STANDARD.encode(v)),
            readonly: file.readonly,
            #[cfg(unix)]
            mode: file.mode,
            created_dirs,
            applied_hash: core::hash(applied),
            original_hash: file.bytes.as_deref().map(core::hash),
        })
    }

    fn original_state(&self, exe: &Path) -> Result<State> {
        ensure!(
            matches!(self.schema, 1..=3)
                && self.game == core::key(exe)
                && self.created_dirs <= 3
                && (self.original.is_none() || self.created_dirs == 0),
            "Engine.ini 备份与当前游戏不匹配"
        );
        let bytes = self
            .original
            .as_ref()
            .map(|v| STANDARD.decode(v))
            .transpose()?;
        // Some schema-3 receipts were issued after inserting a second header
        // ahead of a commented header. Reproduce that layout only to verify
        // the exact recorded bytes. Never use the old syntax for a new edit.
        let matches = |renderer| -> Result<bool> {
            let applied = patched(bytes.as_deref().unwrap_or_default(), renderer)?;
            Ok(core::hash(&applied) == self.applied_hash)
        };
        ensure!(
            bytes
                .as_ref()
                .is_none_or(|b| b.len() as u64 <= core::CONFIG_LIMIT)
                && (self.schema == 1 || bytes.as_deref().map(core::hash) == self.original_hash)
                && (matches((self.schema >= 3).then_some(IniSyntax::Current))?
                    || (self.schema == 3 && matches(Some(IniSyntax::LegacyReceipt))?)),
            "Engine.ini 备份校验失败"
        );
        Ok(State {
            bytes,
            readonly: self.readonly,
            #[cfg(unix)]
            mode: self.mode & 0o777,
        })
    }

    fn reconcile(&self, exe: &Path, current: &State) -> Result<State> {
        let mut original = self.original_state(exe)?;
        if current.bytes == original.bytes
            || current
                .bytes
                .as_deref()
                .is_some_and(|v| core::hash(v) == self.applied_hash)
        {
            return Ok(original);
        }
        let live = current
            .bytes
            .as_deref()
            .context("Engine.ini 不存在，原备份已保留。")?;
        let merged = restore_edits(
            original.bytes.as_deref().unwrap_or_default(),
            live,
            self.schema >= 3,
        )?;
        original.bytes = (original.bytes.is_some() || !merged.is_empty()).then_some(merged);
        Ok(original)
    }

    fn prune(&self, path: &Path) {
        for dir in path
            .ancestors()
            .skip(1)
            .take(usize::from(self.created_dirs))
        {
            if core::no_links(dir).is_err() || fs::remove_dir(dir).is_err() {
                break;
            }
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct State {
    bytes: Option<Vec<u8>>,
    readonly: bool,
    #[cfg(unix)]
    mode: u32,
}

impl State {
    fn read(path: &Path) -> Result<Self> {
        core::no_links(path)?;
        if !path.try_exists()? {
            return Ok(Self {
                bytes: None,
                readonly: false,
                #[cfg(unix)]
                mode: 0o600,
            });
        }
        let meta = fs::symlink_metadata(path)?;
        ensure!(meta.is_file(), "Engine.ini 不是普通文件");
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows::Win32::{
                Foundation::HANDLE,
                Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle},
            };
            let file = fs::File::open(path)?;
            let mut info = BY_HANDLE_FILE_INFORMATION::default();
            // SAFETY: the open file owns the handle for the duration of the query.
            unsafe {
                GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info)?;
            }
            ensure!(info.nNumberOfLinks == 1, "Engine.ini 为硬链接，未修改");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            ensure!(meta.nlink() == 1, "Engine.ini 为硬链接，未修改");
        }
        Ok(Self {
            bytes: Some(core::read_config(path)?),
            readonly: meta.permissions().readonly(),
            #[cfg(unix)]
            mode: std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o777,
        })
    }

    fn with_patch(&self) -> Result<Self> {
        Ok(Self {
            bytes: Some(patched(
                self.bytes.as_deref().unwrap_or_default(),
                Some(IniSyntax::Current),
            )?),
            readonly: true,
            #[cfg(unix)]
            mode: self.mode & !0o222,
        })
    }

    #[cfg(windows)]
    fn permissions(&self, path: &Path) -> Result<()> {
        set_readonly(path, self.readonly)
    }

    #[cfg(unix)]
    fn permissions(&self, path: &Path) -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        core::no_links(path)?;
        fs::set_permissions(path, fs::Permissions::from_mode(self.mode))?;
        Ok(())
    }
}

#[cfg(windows)]
fn set_readonly(path: &Path, readonly: bool) -> Result<()> {
    core::no_links(path)?;
    let mut perms = fs::metadata(path)?.permissions();
    if perms.readonly() != readonly {
        perms.set_readonly(readonly);
        fs::set_permissions(path, perms)?;
    }
    Ok(())
}

// All edits replace a single checked file, never truncate a game-owned file in place.
fn replace(path: &Path, before: &State, after: &State) -> Result<()> {
    if before == after {
        return Ok(());
    }
    let dir = path.parent().context("Engine.ini 路径无效")?;
    let staged = if let Some(bytes) = &after.bytes
        && before.bytes != after.bytes
    {
        core::no_links(dir)?;
        fs::create_dir_all(dir)?;
        core::no_links(dir)?;
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(bytes)?;
        temp.as_file().sync_all()?;
        Some(temp)
    } else {
        None
    };
    ensure!(
        State::read(path)? == *before,
        "Engine.ini 已变化，请刷新后重试"
    );
    if before.bytes == after.bytes {
        return after.permissions(path);
    }
    #[cfg(windows)]
    if before.readonly {
        set_readonly(path, false)?;
    }
    let result = match staged {
        Some(temp) if before.bytes.is_none() => {
            temp.persist_noclobber(path).map(drop).map_err(|e| e.error)
        }
        Some(temp) => temp.persist(path).map(drop).map_err(|e| e.error),
        None => fs::remove_file(path),
    };
    if let Err(error) = result {
        #[cfg(windows)]
        if before.readonly {
            before.permissions(path)?;
        }
        return Err(error.into());
    }
    if after.bytes.is_some() {
        after.permissions(path)?;
    }
    Ok(())
}

/// Called under the patch directory lock. Read the *final* local INI so a
/// shared preset and a manual edit cannot choose different game settings.
pub(crate) fn sync_locked<T>(
    target: &core::DeploymentTarget,
    record: &core::Record,
    patch: Option<&[u8]>,
    commit: impl FnOnce() -> Result<T>,
) -> Result<T> {
    if !check_scheme(target, record) {
        return commit();
    }
    let Some(root) = project(&target.game_exe) else {
        return commit();
    };
    let enable = record.upstream_version.as_deref() == Some(upstream040::BUGFIX2)
        && patch.map(active).transpose()?.unwrap_or(false);
    let receipt = core::no_links(&target.directory.join(core::OWN).join(RECEIPT))?;
    let existing = receipt.try_exists()?;
    if !enable && !existing {
        return commit();
    }
    let path = core::no_links(&root.join(ENGINE))?;
    let _lock = win::game_lock(&path)?;
    let current = State::read(&path)?;
    let mut previous = None;
    let (backup, original, applied) = if existing {
        let b = read_backup(&receipt)?;
        let original = b.reconcile(&target.game_exe, &current)?;
        if enable {
            let applied = original.with_patch()?;
            let mut latest = Backup::new(
                &target.game_exe,
                &path,
                &original,
                applied.bytes.as_deref().unwrap_or_default(),
            )?;
            if original.bytes.is_none() {
                latest.created_dirs = b.created_dirs;
            }
            if latest != b {
                // Preserve the user's new choice before overriding it again.
                // This also upgrades a validated motion-only receipt in place.
                ensure!(read_backup(&receipt)? == b, "Engine.ini 备份已变化，未修改");
                core::atomic_json(&receipt, &latest)?;
                previous = Some(b);
            }
            (latest, original, applied)
        } else {
            (b, original, current.clone())
        }
    } else {
        let applied = current.with_patch()?;
        if applied == current {
            return commit();
        }
        let b = Backup::new(
            &target.game_exe,
            &path,
            &current,
            applied.bytes.as_deref().unwrap_or_default(),
        )?;
        let mut temp = tempfile::NamedTempFile::new_in(receipt.parent().context("备份目录无效")?)?;
        serde_json::to_writer(&mut temp, &b)?;
        temp.as_file().sync_all()?;
        temp.persist_noclobber(&receipt)?;
        (b, current.clone(), applied)
    };
    let desired = if enable { &applied } else { &original };
    let result = (|| {
        core::assert_target_stopped(target)?;
        replace(&path, &current, desired)?;
        ensure!(State::read(&path)? == *desired, "Engine.ini 写入后校验失败");
        commit()
    })();
    if result.is_err() {
        let now = State::read(&path)?;
        if now != current {
            ensure!(
                now.bytes == desired.bytes || now.bytes == current.bytes,
                "Engine.ini 已变化，备份已保留"
            );
            replace(&path, &now, &current).context("Engine.ini 还原失败，备份已保留")?;
        }
        if let Some(previous) = previous {
            ensure!(
                read_backup(&receipt)? == backup,
                "Engine.ini 备份已变化，未修改"
            );
            core::atomic_json(&receipt, &previous)?;
        }
    }
    if (result.is_ok() && !enable) || (result.is_err() && !existing) {
        ensure!(
            read_backup(&receipt)? == backup,
            "Engine.ini 备份已变化，未删除"
        );
        fs::remove_file(&receipt)?;
        backup.prune(&path);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_only_applies_to_this_release_game_and_active_engine() {
        let exe = Path::new("silverpalace/binaries/WIN64/SILVERPALACECLIENT-WIN64-SHIPPING.EXE");
        assert!(eligible(
            exe,
            upstream040::SCHEME,
            Some(upstream040::BUGFIX2)
        ));
        assert!(!eligible(exe, upstream040::SCHEME, Some("0.4.2")));
        assert!(!eligible(exe, "other", Some(upstream040::BUGFIX2)));
        let mut values = presets::Values::from([("fg_engine".into(), "xess".into())]);
        assert!(uses_xess(&values));
        values.insert("enabled".into(), "0".into());
        assert!(!uses_xess(&values));
    }

    #[test]
    fn preserve_crlf_and_reconcile_later_renderer_changes() -> Result<()> {
        let original = b"[User]\r\nMusic=0\r\n";
        let stage = patched(original, Some(IniSyntax::Current))?;
        assert!(
            !std::str::from_utf8(&stage)?
                .replace("\r\n", "")
                .contains('\n')
        );
        let previous=b"[/Script/Engine.RendererSettings]\nr.XeFG.Load=1\nr.Streamline.DLSSG.Load=0\nr.FidelityFX.FI.Load=0\n";
        let trimmed=b"[/Script/Engine.RendererSettings]\nr.XeFG.Load=0\nr.Streamline.DLSSG.Load=1\nr.FidelityFX.FI.Load=0\n";
        assert_eq!(restore_edits(previous, trimmed, true)?, previous);
        let fsr=b"[/Script/Engine.RendererSettings]\nr.XeFG.Load=0\nr.Streamline.DLSSG.Load=0\nr.FidelityFX.FI.Load=1\n[User]\nVolume=4\n";
        assert_eq!(restore_edits(previous, fsr, true)?, fsr);
        Ok(())
    }

    #[test]
    fn loader_checks_and_edits_agree_on_commented_headers() -> Result<()> {
        for suffix in [" ; launcher", " # custom"] {
            let sample = format!(
                "[{RENDERER}]{suffix}\r\nr.XeFG.Load=1\r\nr.Streamline.DLSSG.Load=0\r\nr.FidelityFX.FI.Load=0\r\n"
            );
            assert_eq!(
                diagnostics::ini_value(&sample, RENDERER, "r.XeFG.Load")?.as_deref(),
                Some("1")
            );
            let out = patched(sample.as_bytes(), Some(IniSyntax::Current))?;
            let text = std::str::from_utf8(&out)?;
            assert!(text.contains(suffix));
            assert_eq!(text.matches(RENDERER).count(), 1);
            for (k, v) in LOADERS {
                assert_eq!(
                    diagnostics::ini_value(text, RENDERER, k)?.as_deref(),
                    Some(v)
                );
            }
        }
        Ok(())
    }
}
