//! Selection only. Backups belong to an adapter instance, not a product name
//! or class-slot number. They live in HKLM (or the Wine hive), outside the
//! manager's data directory, and survive a reset while the adapter is away.
use super::{Device, Record};
use anyhow::{Context, Result, ensure};

pub(super) fn token(instance: &str) -> String {
    crate::core::hash(instance.to_ascii_uppercase().as_bytes())
}

pub(super) fn is_nvidia_instance(instance: &str) -> bool {
    let upper = instance.to_ascii_uppercase();
    let Some((device, location)) = upper
        .strip_prefix("PCI\\VEN_10DE&")
        .and_then(|s| s.split_once('\\'))
    else {
        return false;
    };
    [device, location].iter().all(|s| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'&'))
    })
}

pub(super) fn attached<'a>(
    key: &str,
    backup: &Record,
    devices: &'a [Device],
) -> Result<Option<&'a Device>> {
    backup.validate(&backup.identity)?;
    let instance = backup.identity["instance"]
        .as_str()
        .context("显卡名称备份无效")?;
    ensure!(
        is_nvidia_instance(instance) && key.eq_ignore_ascii_case(&token(instance)),
        "显卡名称备份无效"
    );
    Ok(devices
        .iter()
        .find(|d| d.instance.eq_ignore_ascii_case(instance)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu_alias::FIELDS;

    fn card(slot: &str) -> Device {
        Device {
            instance: format!("PCI\\VEN_10DE&DEV_2484&SUBSYS_000110DE\\4&{slot}&0&0008"),
            name: "NVIDIA GeForce RTX 3070".into(),
            driver: "{4d36e968-e325-11ce-bfc1-08002be10318}\\0000".into(),
            version: "1".into(),
            inf: "oem2.inf".into(),
            original_name: None,
            modified_name: None,
        }
    }

    fn record(device: &Device) -> Record {
        let fields = FIELDS
            .into_iter()
            .map(|f| (f.to_owned(), None))
            .collect::<super::super::Fields>();
        Record {
            schema: 2,
            identity: device.identity(),
            original: fields.clone(),
            previous: fields.clone(),
            written: fields,
        }
    }

    #[test]
    fn system_disk_move_keeps_old_card_recoverable_without_touching_second_3070() -> Result<()> {
        let old = card("ABC");
        let new = card("DEF");
        let stored = record(&old);
        let key = token(&old.instance);
        let present = [new.clone()];
        assert!(attached(&key, &stored, &present)?.is_none());
        assert!(attached(&key, &stored, &[])?.is_none());
        let current = record(&new);
        assert_eq!(
            attached(&token(&new.instance), &current, &present)?,
            Some(&new)
        );
        let mut reconnected = old.clone();
        reconnected.inf = "oem9.inf".into();
        let both = [new, reconnected.clone()];
        assert_eq!(attached(&key, &stored, &both)?, Some(&reconnected));
        Ok(())
    }

    #[test]
    fn malformed_or_misfiled_backups_do_not_count_as_disconnected() {
        let device = card("ABC");
        let key = token(&device.instance);
        let mut stored = record(&device);
        assert!(attached(&token(&card("DEF").instance), &stored, &[]).is_err());
        for bad in [
            r"PCI\VEN_10DE&DEV_2484\..",
            r"PCI\VEN_10DE&\ABC",
            r"PCI\VEN_10DE&DEV_2484\ABC\OTHER",
            r"PCI\VEN_8086&DEV_2484\ABC",
        ] {
            let mut corrupt = stored.clone();
            corrupt.identity["instance"] = bad.into();
            assert!(attached(&token(bad), &corrupt, &[]).is_err());
        }
        stored.original.remove("DriverDesc");
        assert!(attached(&key, &stored, &[]).is_err());
    }
}
