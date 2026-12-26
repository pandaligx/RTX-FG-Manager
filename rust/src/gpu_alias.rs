//! Reversible GPU display-name changes, preserving existing registry backups.
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};
use windows::{
    Win32::Devices::DeviceAndDriverInstallation::*,
    core::{GUID, PCWSTR},
};
use winreg::{RegKey, RegValue, enums::*};
#[path = "gpu_backups.rs"]
mod backups;
#[path = "gpu_models.rs"]
mod models;
pub use models::NAMES;

pub(crate) fn action_name(action: &str) -> Result<Option<&'static str>> {
    match action {
        "restore" => Ok(None),
        "4060" => Ok(Some(NAMES[0])),
        "5090" => Ok(Some(NAMES[1])),
        _ => action
            .strip_prefix("model:")
            .and_then(|value| value.parse::<usize>().ok())
            .and_then(|index| NAMES.get(index).copied())
            .map(Some)
            .context("请选择支持的显示名称"),
    }
}

/// Compact presentation only; registry values retain the official vendor name.
pub fn display_model(name: &str) -> (&str, bool) {
    if let Some(model) = name.strip_prefix("NVIDIA ") {
        (model.strip_prefix("GeForce ").unwrap_or(model), true)
    } else {
        (name, false)
    }
}

/// UAC helper accepts only a serialized device identity and a fixed action.
/// No caller-supplied output path, registry path or executable is accepted.
pub fn elevated_action(encoded: &str, action: &str) -> Result<()> {
    ensure!(crate::win::is_admin(), "未获得管理员权限，操作未完成");
    ensure!(encoded.len() <= 8192, "显示设备参数过长");
    let target: Device = serde_json::from_slice(&STANDARD.decode(encoded)?)?;
    let name = action_name(action)?;
    apply(target, name)?;
    Ok(())
}

pub fn apply_with_elevation(target: Device, name: Option<&str>) -> Result<String> {
    if crate::win::is_admin() {
        return apply(target, name);
    }
    let action = match name {
        None => "restore".to_owned(),
        Some(n) => format!(
            "model:{}",
            NAMES
                .iter()
                .position(|&candidate| candidate == n)
                .context("请选择支持的显示名称")?
        ),
    };
    let encoded = STANDARD.encode(serde_json::to_vec(&target)?);
    crate::win::elevated_gpu_action(&encoded, &action)?;
    Ok(if let Some(n) = name {
        format!("已写入显示名称：{n}")
    } else {
        "已还原原始显示名称".into()
    })
}
pub const FIELDS: [&str; 4] = [
    "FriendlyName",
    "DriverDesc",
    "HardwareInformation.AdapterString",
    "DeviceDesc",
];
const CLASS: &str = "{4d36e968-e325-11ce-bfc1-08002be10318}";
const BACKUPS: &str = "SOFTWARE\\RTXFGManager\\GpuNameBackups";
fn flush(key: &RegKey) -> Result<()> {
    // SAFETY: The borrowed live registry key owns this handle throughout the flush.
    unsafe {
        windows::Win32::System::Registry::RegFlushKey(windows::Win32::System::Registry::HKEY(
            key.raw_handle().cast(),
        ))
        .ok()?;
    }
    Ok(())
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub instance: String,
    pub driver: String,
    pub version: String,
    pub inf: String,
    pub name: String,
    #[serde(default)]
    pub original_name: Option<String>,
    #[serde(default)]
    pub modified_name: Option<String>,
}
impl Device {
    fn identity(&self) -> serde_json::Value {
        serde_json::json!({"instance":self.instance,"driver":self.driver,"version":self.version,"inf":self.inf})
    }
    fn path(&self, field: &str) -> Result<String> {
        ensure!(FIELDS.contains(&field), "未知名称字段");
        if field == "DeviceDesc" {
            ensure!(
                regex::Regex::new(r"(?i)^PCI\\VEN_10DE&[A-Z0-9_&]+\\[A-Z0-9_&]+$")?
                    .is_match(&self.instance),
                "显示设备注册表位置无效"
            );
            Ok(format!(
                "SYSTEM\\CurrentControlSet\\Enum\\{}",
                self.instance
            ))
        } else {
            ensure!(
                regex::Regex::new(&format!(r"(?i)^{}\\\d{{4}}$", regex::escape(CLASS)))?
                    .is_match(&self.driver),
                "显示驱动注册表位置无效"
            );
            Ok(format!(
                "SYSTEM\\CurrentControlSet\\Control\\Class\\{}",
                self.driver
            ))
        }
    }
}
struct Set(HDEVINFO);
impl Drop for Set {
    fn drop(&mut self) {
        // SAFETY: This set is created once and destroyed once by this owner.
        unsafe {
            let _ = SetupDiDestroyDeviceInfoList(self.0);
        }
    }
}
fn devices(mut f: impl FnMut(HDEVINFO, &mut SP_DEVINFO_DATA, &str) -> Result<()>) -> Result<()> {
    let guid = GUID::from_u128(0x4d36e968_e325_11ce_bfc1_08002be10318);
    // SAFETY: SetupAPI structures use ABI sizes, bounded UTF-16 buffers and a valid owned device set.
    unsafe {
        let set = Set(SetupDiGetClassDevsW(
            Some(&guid),
            PCWSTR::null(),
            None,
            DIGCF_PRESENT,
        )?);
        for i in 0..128 {
            let mut dev = SP_DEVINFO_DATA {
                cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            match SetupDiEnumDeviceInfo(set.0, i, &mut dev) {
                Ok(()) => {}
                Err(e) if e.code() == windows::core::HRESULT::from_win32(259) => break,
                Err(e) => return Err(e.into()),
            }
            let mut buf = [0; 4096];
            SetupDiGetDeviceInstanceIdW(set.0, &dev, Some(&mut buf), None)?;
            let id = crate::win::from_wide(&buf);
            if id.to_uppercase().starts_with("PCI\\VEN_10DE&") {
                f(set.0, &mut dev, &id)?;
            }
        }
    }
    Ok(())
}
fn property(
    set: HDEVINFO,
    dev: &SP_DEVINFO_DATA,
    p: SETUP_DI_REGISTRY_PROPERTY,
) -> Result<Option<String>> {
    let mut buf = [0; 8192];
    let (mut kind, mut size) = (0, 0);
    // SAFETY: The property destination is sized and mutable for the duration of the call.
    match unsafe {
        SetupDiGetDeviceRegistryPropertyW(
            set,
            dev,
            p,
            Some(&mut kind),
            Some(&mut buf),
            Some(&mut size),
        )
    } {
        Ok(()) => {
            ensure!(
                kind == 1 && size <= 8192 && size % 2 == 0,
                "设备属性类型异常"
            );
            Ok(Some(crate::win::from_wide(
                &buf[..size as usize]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| u16::from_le_bytes([b[0], b[1]]))
                    .collect::<Vec<_>>(),
            )))
        }
        Err(e)
            if [2, 13, 1168]
                .iter()
                .any(|c| e.code() == windows::core::HRESULT::from_win32(*c)) =>
        {
            Ok(None)
        }
        Err(e) => Err(e.into()),
    }
}
fn device_rows() -> Result<Vec<Device>> {
    let mut rows = Vec::new();
    devices(|set, dev, id| {
        let driver = property(set, dev, SPDRP_DRIVER)?.context("显示驱动注册表位置无效")?;
        let mut d = Device {
            instance: id.into(),
            driver,
            version: String::new(),
            inf: String::new(),
            name: String::new(),
            original_name: None,
            modified_name: None,
        };
        let key = RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags(d.path("DriverDesc")?, KEY_READ | KEY_WOW64_64KEY)?;
        d.version = key.get_value("DriverVersion")?;
        d.inf = key.get_value("InfPath")?;
        d.name = property(set, dev, SPDRP_FRIENDLYNAME)?
            .or(property(set, dev, SPDRP_DEVICEDESC)?)
            .unwrap_or_else(|| id.into());
        rows.push(d);
        Ok(())
    })?;
    Ok(rows)
}

pub fn enumerate() -> Result<Vec<Device>> {
    let mut rows = device_rows()?;
    for device in &mut rows {
        let backend = WindowsBackend(device.clone());
        // Read the installed driver's description, not its mutable display
        // name. A matching manager backup is a fallback for older drivers.
        let original = backend.driver_description().ok().flatten().or_else(|| {
            let record = backend.load().ok().flatten()?;
            record.validate(&device.identity()).ok()?;
            record
                .original
                .get("DriverDesc")?
                .as_ref()
                .map(|v| v.data.clone())
        });
        if let Some(stock) = &original {
            let fields = FIELDS.map(|f| backend.read(f).ok().flatten());
            device.modified_name = displayed_alias(&fields, stock);
            if let Some(alias) = &device.modified_name {
                device.name.clone_from(alias);
            }
        }
        device.original_name = original;
    }
    Ok(rows)
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Value {
    #[serde(rename = "type")]
    pub kind: u32,
    pub data: String,
}
impl Value {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            [1, 2, 3].contains(&self.kind) && self.data.len() <= 32768,
            "显卡名称注册表类型不支持，未修改"
        );
        if self.kind == 3 {
            ensure!(
                STANDARD.decode(&self.data)?.len() <= 8192,
                "显卡名称数据异常"
            )
        } else {
            ensure!(self.data.chars().count() <= 8192, "显卡名称数据异常")
        }
        Ok(())
    }
    fn raw(&self) -> Result<RegValue> {
        self.validate()?;
        let bytes = if self.kind == 3 {
            STANDARD.decode(&self.data)?
        } else {
            crate::win::wide(&self.data)
                .into_iter()
                .flat_map(u16::to_le_bytes)
                .collect()
        };
        Ok(RegValue {
            bytes,
            vtype: match self.kind {
                2 => REG_EXPAND_SZ,
                3 => REG_BINARY,
                _ => REG_SZ,
            },
        })
    }
    fn from_raw(v: RegValue) -> Result<Self> {
        let kind = v.vtype as u32;
        let data = if kind == 3 {
            STANDARD.encode(&v.bytes)
        } else {
            ensure!(v.bytes.len().is_multiple_of(2), "显卡名称数据异常");
            crate::win::from_wide(
                &v.bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| u16::from_le_bytes([b[0], b[1]]))
                    .collect::<Vec<_>>(),
            )
        };
        let v = Self { kind, data };
        v.validate()?;
        Ok(v)
    }
}
type Fields = BTreeMap<String, Option<Value>>;
#[derive(Clone, Serialize, Deserialize)]
pub struct Record {
    pub schema: u32,
    pub identity: serde_json::Value,
    pub original: Fields,
    pub previous: Fields,
    pub written: Fields,
}
impl Record {
    pub fn validate(&self, id: &serde_json::Value) -> Result<()> {
        ensure!(
            [1, 2].contains(&self.schema) && self.identity == *id,
            "显卡或驱动已变化，不能套用旧名称备份"
        );
        let names = if self.schema == 1 {
            &FIELDS[..3]
        } else {
            &FIELDS[..]
        };
        for g in [&self.original, &self.previous, &self.written] {
            ensure!(
                g.len() == names.len() && names.iter().all(|n| g.contains_key(*n)),
                "名称备份损坏，未修改"
            );
            for v in g.values().flatten() {
                v.validate()?;
            }
        }
        Ok(())
    }
}
pub trait Backend {
    fn identity(&self) -> Result<serde_json::Value>;
    fn read(&self, field: &str) -> Result<Option<Value>>;
    fn write(&mut self, field: &str, value: Option<&Value>) -> Result<()>;
    fn load(&self) -> Result<Option<Record>>;
    fn save(&mut self, r: &Record) -> Result<()>;
    fn clear(&mut self) -> Result<()>;
    /// The installed driver node description, not the editable display name.
    fn driver_description(&self) -> Result<Option<String>> {
        Ok(None)
    }
}
fn named_value(name: &str, value: &Option<Value>) -> Option<Value> {
    let kind = value.as_ref().map(|v| v.kind).unwrap_or(1);
    let data = if kind == 3 {
        STANDARD.encode(
            crate::win::wide(name)
                .into_iter()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>(),
        )
    } else {
        name.into()
    };
    Some(Value { kind, data })
}
fn is_our_alias(value: &Option<Value>) -> bool {
    known_name(value).is_some()
}
fn known_name(value: &Option<Value>) -> Option<&'static str> {
    let v = value.as_ref()?;
    if v.kind == 3 {
        return NAMES
            .iter()
            .copied()
            .find(|n| *value == named_value(n, value));
    }
    NAMES.iter().copied().find(|n| *n == v.data)
}
fn displayed_alias(values: &[Option<Value>; 4], stock: &str) -> Option<String> {
    // FriendlyName can outlive DriverDesc after a partial restore.
    values
        .iter()
        .filter_map(known_name)
        .find(|n| *n != stock)
        .map(str::to_owned)
        .or_else(|| {
            values[1]
                .as_ref()
                .filter(|v| v.kind != 3 && v.data != stock)
                .map(|v| v.data.clone())
        })
}
fn same_instance(a: &serde_json::Value, b: &serde_json::Value) -> bool {
    match (a["instance"].as_str(), b["instance"].as_str()) {
        (Some(a), Some(b)) => {
            a.to_uppercase().starts_with("PCI\\VEN_10DE&") && a.eq_ignore_ascii_case(b)
        }
        _ => false,
    }
}
// A clean reinstall may reuse the instance, driver slot, version AND INF.
// Accept only fields that the installed driver has verifiably reset. Never
// promote an arbitrary third-party name to the new restoration baseline.
fn stock_value(field: &str, value: &Option<Value>, installed: &str) -> bool {
    if value.is_none() {
        return matches!(field, "FriendlyName" | "HardwareInformation.AdapterString");
    }
    *value == named_value(installed, value)
        || (field == "DeviceDesc"
            && value.as_ref().is_some_and(|v| {
                matches!(v.kind, 1 | 2)
                    && v.data.starts_with('@')
                    && v.data.rsplit_once(';').is_some_and(|(_, n)| n == installed)
            }))
}

fn driver_reset_fields(b: &impl Backend, record: &Record, current: &Fields) -> Result<bool> {
    let mut changed = record
        .original
        .keys()
        .filter(|f| {
            ![
                &record.original[*f],
                &record.previous[*f],
                &record.written[*f],
            ]
            .contains(&&current[*f])
        })
        .peekable();
    if changed.peek().is_none() {
        return Ok(false);
    }
    let installed = b
        .driver_description()?
        .context("无法读取当前驱动的原始显卡名称，未修改；请确认驱动安装完成后重试")?;
    ensure!(
        !installed.trim().is_empty()
            && installed.len() <= 8192
            && current["DriverDesc"] == named_value(&installed, &current["DriverDesc"])
            && changed.all(|f| stock_value(f, &current[f], &installed)),
        "名称已被其他程序或驱动修改，未覆盖；请检查驱动状态"
    );
    Ok(true)
}
fn migrate_record(
    b: &impl Backend,
    r: &Record,
    identity: &serde_json::Value,
    current: &Fields,
) -> Result<Record> {
    // Validate the old record before considering driver migration. Never move a
    // backup to another PnP instance, even if the model/slot looks similar.
    r.validate(&r.identity)?;
    ensure!(
        same_instance(&r.identity, identity),
        "显卡或驱动已变化，不能套用旧名称备份"
    );
    let mut original = current.clone();
    let mut installed_name = None;
    for (f, old) in &r.original {
        let value = &current[f];
        if value != old && is_our_alias(value) && [&r.written[f], &r.previous[f]].contains(&value) {
            if old.is_none() {
                original.insert(f.clone(), None);
            } else {
                if installed_name.is_none() {
                    let name = b.driver_description()?.context(
                        "无法读取当前驱动的原始显卡名称，未修改；请确认驱动安装完成后重试",
                    )?;
                    ensure!(
                        !name.trim().is_empty() && name.len() <= 8192,
                        "显卡名称数据异常"
                    );
                    installed_name = Some(name);
                }
                original.insert(
                    f.clone(),
                    named_value(installed_name.as_deref().unwrap(), value),
                );
            }
        }
        // Other values belong to the newly installed driver (or another tool).
        // Preserve them as the new baseline instead of restoring stale fields.
    }
    Ok(Record {
        schema: 2,
        identity: identity.clone(),
        original,
        previous: current.clone(),
        written: current.clone(),
    })
}
// Only an explicit restore can repair missing history. Never infer a name from
// another card, a UI selection, or a stale backup from another PCI instance.
fn orphan_restore(
    b: &impl Backend,
    identity: &serde_json::Value,
    current: &Fields,
) -> Result<Option<Fields>> {
    if !current.values().any(is_our_alias) {
        return Ok(None);
    }
    let Ok(Some(installed)) = b.driver_description() else {
        return Ok(None);
    };
    if !installed.starts_with("NVIDIA ")
        || installed.len() > 256
        || installed.chars().any(char::is_control)
        || !identity["instance"]
            .as_str()
            .is_some_and(backups::is_nvidia_instance)
    {
        return Ok(None);
    }
    let mut original = current.clone();
    let mut alias = None;
    for (field, value) in current {
        if stock_value(field, value, &installed) {
            continue;
        }
        let Some(candidate) = known_name(value) else {
            return Ok(None);
        };
        if alias
            .replace(candidate)
            .is_some_and(|prior| prior != candidate)
        {
            return Ok(None);
        }
        // Remove the display override. Keep any intact localized INF reference
        // and preserve the type of other fields, including UTF-16 REG_BINARY.
        original.insert(
            field.clone(),
            if field == "FriendlyName" {
                None
            } else {
                named_value(&installed, value)
            },
        );
    }
    Ok(alias.map(|_| original))
}

pub fn change(b: &mut impl Backend, name: Option<&str>) -> Result<String> {
    if let Some(n) = name {
        ensure!(NAMES.contains(&n), "请选择支持的显示名称")
    }
    let identity = b.identity()?;
    let mut record = b.load()?;
    let current = FIELDS
        .iter()
        .map(|f| Ok(((*f).into(), b.read(f)?)))
        .collect::<Result<Fields>>()?;
    let mut migrated = false;
    if let Some(r) = &record {
        r.validate(&r.identity)?;
        if r.identity != identity || driver_reset_fields(b, r, &current)? {
            record = Some(migrate_record(b, r, &identity, &current)?);
            migrated = true;
        }
    } else if let Some(original) = orphan_restore(b, &identity, &current)? {
        ensure!(name.is_none(), "检测到上次修改的名称，请先还原原始名称");
        record = Some(Record {
            schema: 2,
            identity: identity.clone(),
            original: original.clone(),
            previous: current.clone(),
            written: original,
        });
        migrated = true;
    }
    let target = if let Some(name) = name {
        let target = current
            .iter()
            .map(|(f, v)| (f.clone(), named_value(name, v)))
            .collect::<Fields>();
        let mut original = current.clone();
        if let Some(r) = record {
            original.extend(r.original)
        }
        ensure!(b.identity()? == identity, "驱动已变化，请刷新后重试");
        b.save(&Record {
            schema: 2,
            identity: identity.clone(),
            original,
            previous: current.clone(),
            written: target.clone(),
        })?;
        target
    } else {
        let mut r = record.context("没有名称备份或无法确认需要还原的名称，未修改")?;
        if migrated {
            r.written = r.original.clone();
            ensure!(b.identity()? == identity, "驱动已变化，请刷新后重试");
            b.save(&r)?;
        }
        r.original
    };
    let mut touched = Vec::new();
    let result = (|| {
        for (f, v) in &target {
            ensure!(b.identity()? == identity, "驱动已变化，请刷新后重试");
            ensure!(
                b.read(f)? == current[f],
                "名称已被其他程序或驱动修改，未覆盖；请检查驱动状态"
            );
            if current[f] != *v {
                touched.push(f.clone());
                b.write(f, v.as_ref())?;
            }
            ensure!(b.read(f)? == *v, "名称写入后核对失败：{f}")
        }
        ensure!(b.identity()? == identity, "驱动已变化，请刷新后重试");
        for (f, value) in &target {
            ensure!(b.read(f)? == *value, "名称写入后核对失败：{f}");
        }
        Ok(())
    })();
    if let Err(e) = result {
        for f in touched.iter().rev() {
            if b.identity().is_ok_and(|id| id == identity)
                && b.read(f).is_ok_and(|v| v == target[f])
            {
                let _ = b.write(f, current[f].as_ref());
            }
        }
        return Err(anyhow::anyhow!(
            "操作未完成，已尝试回滚；原值备份已保留，可点击还原。{e}"
        ));
    }
    if name.is_none() {
        b.clear()?;
    }
    Ok(if let Some(n) = name {
        format!("已写入显示名称：{n}")
    } else {
        "已还原原始显示名称".into()
    })
}
struct WindowsBackend(Device);
impl WindowsBackend {
    fn token(&self) -> String {
        backups::token(&self.0.instance)
    }
    fn decode_record(value: &RegValue) -> Result<Record> {
        ensure!(
            value.vtype == REG_SZ
                && value.bytes.len() <= 131072
                && value.bytes.len().is_multiple_of(2),
            "显卡名称备份无效"
        );
        let units = value
            .bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes(*b))
            .collect::<Vec<_>>();
        let text = String::from_utf16(&units)?;
        Ok(serde_json::from_str(text.trim_end_matches('\0'))?)
    }
    fn friendly<T>(
        &self,
        mut f: impl FnMut(HDEVINFO, &mut SP_DEVINFO_DATA) -> Result<T>,
    ) -> Result<T> {
        let mut result = None;
        devices(|set, dev, id| {
            if id == self.0.instance {
                result = Some(f(set, dev)?);
            }
            Ok(())
        })?;
        result.context("目标显卡不再存在")
    }
}
// Match both the driver section and its exact hardware ID. Several GPU
// variants and multiple Windows builds commonly share one NVIDIA INF.
fn inf_model(text: &str, section: &str, hardware: &str, instance: &str) -> Option<String> {
    let hardware = hardware.to_ascii_uppercase();
    let instance = instance.to_ascii_uppercase();
    if !hardware.starts_with(r"PCI\VEN_10DE&DEV_")
        || !instance
            .strip_prefix(&hardware)
            .is_some_and(|s| s.starts_with(['&', '\\']))
    {
        return None;
    }
    let mut key = None;
    let mut strings = false;
    let mut model = None;
    for line in text.lines() {
        let line = line.split(';').next()?.trim();
        if line.starts_with('[') {
            strings = line.eq_ignore_ascii_case("[Strings]");
            continue;
        }
        let Some((token, value)) = line.split_once('=') else {
            continue;
        };
        let token = token.trim();
        if strings {
            if key.is_some_and(|k: &str| k.eq_ignore_ascii_case(token)) {
                let value = value.trim().trim_matches('"');
                if !value.starts_with("NVIDIA ")
                    || value.contains(['%', '"'])
                    || model.replace(value).is_some_and(|old| old != value)
                {
                    return None;
                }
            }
        } else if let Some((name, ids)) = value.split_once(',')
            && name.trim().eq_ignore_ascii_case(section)
            && ids
                .split(',')
                .next()?
                .trim()
                .eq_ignore_ascii_case(&hardware)
        {
            let token = token.strip_prefix('%')?.strip_suffix('%')?;
            if key
                .replace(token)
                .is_some_and(|old| !old.eq_ignore_ascii_case(token))
            {
                return None;
            }
        }
    }
    model.map(str::to_owned)
}

impl WindowsBackend {
    fn inf_description(&self) -> Result<Option<String>> {
        let inf = &self.0.inf;
        if !regex::Regex::new(r"(?i)^oem[0-9]+\.inf$")?.is_match(inf) {
            return Ok(None);
        }
        let driver = RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags(self.0.path("DriverDesc")?, KEY_READ | KEY_WOW64_64KEY)?;
        let section: String = driver.get_value("InfSection")?;
        let hardware: String = driver.get_value("MatchingDeviceId")?;
        let mut buf = [0; 1024];
        // SAFETY: API receives a bounded output slice. Use the system directory,
        // never an environment override or a caller-supplied directory.
        let len = unsafe {
            windows::Win32::System::SystemInformation::GetSystemWindowsDirectoryW(Some(&mut buf))
        } as usize;
        if len == 0 || len >= buf.len() {
            return Ok(None);
        }
        let path = Path::new(&String::from_utf16(&buf[..len])?)
            .join("INF")
            .join(inf);
        let bytes = crate::core::read_bounded(&path, 16 * 1024 * 1024)?;
        let (text, _) = crate::diagnostics::decode_ini(&bytes)?;
        Ok(inf_model(&text, &section, &hardware, &self.0.instance))
    }

    fn installed_description(&self) -> Result<Option<String>> {
        self.friendly(|set, dev| {
            // SAFETY: Operates on an owned temporary SetupAPI set. Building the
            // installed-driver list only reads metadata; no install/restart API.
            unsafe {
                let mut params = SP_DEVINSTALL_PARAMS_W {
                    cbSize: std::mem::size_of::<SP_DEVINSTALL_PARAMS_W>() as u32,
                    ..Default::default()
                };
                SetupDiGetDeviceInstallParamsW(set, Some(dev), &mut params)?;
                params.FlagsEx |= DI_FLAGSEX_INSTALLEDDRIVER | DI_FLAGSEX_ALLOWEXCLUDEDDRVS;
                SetupDiSetDeviceInstallParamsW(set, Some(dev), &params)?;
                SetupDiBuildDriverInfoList(set, Some(dev), SPDIT_CLASSDRIVER)?;
                let mut info = SP_DRVINFO_DATA_V2_W {
                    cbSize: std::mem::size_of::<SP_DRVINFO_DATA_V2_W>() as u32,
                    ..Default::default()
                };
                let result =
                    SetupDiEnumDriverInfoW(set, Some(dev), SPDIT_CLASSDRIVER, 0, &mut info);
                let _ = SetupDiDestroyDriverInfoList(set, Some(dev), SPDIT_CLASSDRIVER);
                result?;
                Ok(Some(crate::win::from_wide(&info.Description)))
            }
        })
    }
}
impl Backend for WindowsBackend {
    fn driver_description(&self) -> Result<Option<String>> {
        // Some driver installations expose the mutable label or no class
        // driver entry. Prefer the exact model from the installed INF.
        match self.inf_description() {
            Ok(Some(name)) => Ok(Some(name)),
            _ => self.installed_description(),
        }
    }
    fn identity(&self) -> Result<serde_json::Value> {
        let current = device_rows()?
            .into_iter()
            .find(|d| d.instance == self.0.instance)
            .context("显卡已断开，请刷新后重试")?;
        ensure!(
            current.identity() == self.0.identity(),
            "驱动已变化，请刷新后重试"
        );
        Ok(current.identity())
    }
    fn read(&self, field: &str) -> Result<Option<Value>> {
        if field == "FriendlyName" {
            return self.friendly(|s, d| {
                Ok(property(s, d, SPDRP_FRIENDLYNAME)?.map(|data| Value { kind: 1, data }))
            });
        }
        let key = RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags(self.0.path(field)?, KEY_READ | KEY_WOW64_64KEY)?;
        match key.get_raw_value(field) {
            Ok(v) => Ok(Some(Value::from_raw(v)?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
    fn write(&mut self, field: &str, value: Option<&Value>) -> Result<()> {
        if field == "FriendlyName" {
            let raw = value.map(Value::raw).transpose()?;
            let key = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(
                self.0.path("DeviceDesc")?,
                KEY_QUERY_VALUE | KEY_WOW64_64KEY,
            )?;
            self.friendly(|s, d| {
                // SAFETY: Only the enumerated GPU's FriendlyName property is changed, with a stable encoded buffer.
                unsafe {
                    SetupDiSetDeviceRegistryPropertyW(
                        s,
                        d,
                        SPDRP_FRIENDLYNAME,
                        raw.as_ref().map(|v| v.bytes.as_slice()),
                    )?;
                }
                Ok(())
            })?;
            return flush(&key);
        }
        let key = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(
            self.0.path(field)?,
            KEY_SET_VALUE | KEY_QUERY_VALUE | KEY_WOW64_64KEY,
        )?;
        if let Some(v) = value {
            key.set_raw_value(field, &v.raw()?)?;
        } else {
            match key.delete_value(field) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        flush(&key)?;
        Ok(())
    }
    fn load(&self) -> Result<Option<Record>> {
        let result = RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags(BACKUPS, KEY_READ | KEY_WOW64_64KEY)
            .and_then(|k| k.get_raw_value(self.token()));
        match result {
            Ok(v) => Self::decode_record(&v).map(Some),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
    fn save(&mut self, r: &Record) -> Result<()> {
        let (k, _) = RegKey::predef(HKEY_LOCAL_MACHINE)
            .create_subkey_with_flags(BACKUPS, KEY_SET_VALUE | KEY_QUERY_VALUE | KEY_WOW64_64KEY)?;
        let serialized = serde_json::to_string(r)?;
        ensure!(
            serialized.encode_utf16().count() < 65536,
            "显卡名称备份无效"
        );
        k.set_value(self.token(), &serialized)?;
        flush(&k)?;
        ensure!(
            k.get_value::<String, _>(self.token())? == serialized,
            "显卡名称备份无效"
        );
        Ok(())
    }
    fn clear(&mut self) -> Result<()> {
        let k = RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags(BACKUPS, KEY_SET_VALUE | KEY_QUERY_VALUE | KEY_WOW64_64KEY)?;
        k.delete_value(self.token())?;
        flush(&k)?;
        Ok(())
    }
}
pub fn apply(target: Device, name: Option<&str>) -> Result<String> {
    ensure!(crate::win::is_admin(), "修改系统显示名称需要管理员权限");
    let _lock = crate::win::game_lock(Path::new("RTXFG-global-gpu-name"))?;
    let current = enumerate()?
        .into_iter()
        .find(|d| d.instance.eq_ignore_ascii_case(&target.instance))
        .context("显卡已断开，请刷新后重试")?;
    ensure!(
        current.identity() == target.identity(),
        "驱动已变化，请刷新后重试"
    );
    change(&mut WindowsBackend(current), name)
}

/// Restore connected adapters only. Inactive HKLM records are retained in
/// place and become usable again when the original instance reconnects.
pub fn restore_all() -> Result<()> {
    ensure!(crate::win::is_admin(), "还原显卡名称需要管理员权限");
    let _lock = crate::win::game_lock(Path::new("RTXFG-global-gpu-name"))?;
    let key = match RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(BACKUPS, KEY_READ | KEY_WOW64_64KEY)
    {
        Ok(key) => key,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    let records = key.enum_values().collect::<std::io::Result<Vec<_>>>()?;
    if records.is_empty() {
        return Ok(());
    }
    let devices = enumerate()?;
    let mut backends = Vec::new();
    for (token, value) in records {
        let record = WindowsBackend::decode_record(&value)?;
        let Some(device) = backups::attached(&token, &record, &devices)? else {
            continue;
        };
        let backend = WindowsBackend(device.clone());
        ensure!(backend.load()?.is_some(), "显卡名称备份已变化，请重试");
        backends.push(backend);
    }
    for backend in &mut backends {
        change(backend, None)?;
        ensure!(backend.load()?.is_none(), "显卡名称还原记录尚未清理");
    }
    Ok(())
}

#[cfg(test)]
mod windows_read_only_tests {
    use super::*;
    #[test]
    fn partial_gpu_restore_exposes_the_alias_even_with_original_driver_desc() {
        let stock = "NVIDIA GeForce RTX 3070";
        let clean = [
            None,
            named_value(stock, &None),
            None,
            named_value("@oem1.inf,%gpu%;NVIDIA GeForce RTX 3070", &None),
        ];
        assert_eq!(displayed_alias(&clean, stock), None);
        for index in 0..4 {
            let mut values = clean.clone();
            values[index] = named_value(NAMES[1], &None);
            assert_eq!(displayed_alias(&values, stock).as_deref(), Some(NAMES[1]));
        }
    }
    #[test]
    fn gpu_inf_requires_exact_hardware_section_and_unambiguous_model() {
        let text = "[Models]\n%Other%=Section002,PCI\\VEN_10DE&DEV_2484\n%Card%=Section001, PCI\\VEN_10DE&DEV_2484\n[Strings]\nOther=\"NVIDIA GeForce RTX 5090\"\nCard = \"NVIDIA GeForce RTX 3070\" ; installed";
        let instance = r"PCI\VEN_10DE&DEV_2484&SUBSYS_000110DE\4&123&0&0008";
        let parse = |s: &str| inf_model(s, "Section001", r"pci\ven_10de&dev_2484", instance);
        assert_eq!(parse(text).as_deref(), Some("NVIDIA GeForce RTX 3070"));
        assert_eq!(parse(&text.replace("Section001", "Section010")), None);
        assert_eq!(
            parse(&format!("{text}\nCard=NVIDIA GeForce RTX 5090")),
            None
        );
        assert_eq!(
            inf_model(
                text,
                "Section001",
                r"PCI\VEN_10DE&DEV_2484",
                r"PCI\VEN_10DE&DEV_24840\1"
            ),
            None
        );
    }
    #[test]
    fn desktop_catalogue_and_helper_reject_unknown_names() {
        let unique = NAMES.iter().collect::<std::collections::BTreeSet<_>>();
        assert_eq!(unique.len(), NAMES.len());
        for n in [
            "NVIDIA GeForce RTX 5090",
            "NVIDIA GeForce RTX 4060 Ti",
            "NVIDIA CMP 30HX",
            "NVIDIA CMP 70HX",
            "NVIDIA CMP 90HX",
            "NVIDIA CMP 170HX",
            "NVIDIA P102-100",
            "NVIDIA P102-101",
            "NVIDIA P104-100",
            "NVIDIA P104-101",
            "NVIDIA P106-090",
            "NVIDIA P106-100",
        ] {
            let index = NAMES.iter().position(|&s| s == n).unwrap();
            assert_eq!(action_name(&format!("model:{index}")).unwrap(), Some(n));
        }
        assert_eq!(
            action_name("4060").unwrap(),
            Some("NVIDIA GeForce RTX 4060")
        );
        assert_eq!(action_name("restore").unwrap(), None);
        for bad in [
            "model:-1",
            "model:99999999",
            "model:C:\\",
            "NVIDIA GeForce RTX 5090",
        ] {
            assert!(action_name(bad).is_err());
        }
        assert!(
            !NAMES
                .iter()
                .any(|n| n.contains("Laptop") || n.contains("Max-Q") || n.ends_with("1000M"))
        );
        assert_eq!(
            display_model("NVIDIA GeForce RTX 4060 Ti"),
            ("RTX 4060 Ti", true)
        );
        assert_eq!(display_model("NVIDIA CMP 90HX"), ("CMP 90HX", true));
        assert_eq!(display_model("NVIDIA P106-090"), ("P106-090", true));
        assert_eq!(
            display_model("AMD Radeon RX 9070"),
            ("AMD Radeon RX 9070", false)
        );
    }
    #[test]
    #[ignore = "Explicit Windows installed-driver metadata read; no registry writes"]
    fn installed_driver_description_does_not_change_display_names() -> Result<()> {
        let devices = enumerate()?;
        ensure!(
            !devices.is_empty(),
            "No NVIDIA device for this explicit check"
        );
        for device in devices {
            let backend = WindowsBackend(device);
            let before = FIELDS
                .iter()
                .map(|f| backend.read(f))
                .collect::<Result<Vec<_>>>()?;
            let description = backend
                .driver_description()?
                .context("No installed-driver description")?;
            ensure!(
                !description.is_empty(),
                "Empty installed-driver description"
            );
            println!("installed_driver_description={description}");
            assert_eq!(
                before,
                FIELDS
                    .iter()
                    .map(|f| backend.read(f))
                    .collect::<Result<Vec<_>>>()?
            );
        }
        Ok(())
    }
}
