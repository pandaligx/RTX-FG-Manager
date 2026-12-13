//! Older reads may finish after changing an avatar, voting or refreshing.
//! Order successful writes to the same public snapshot across app windows.
//! No lock is held during a network request or while reading a cached page.
use super::{Page, core};
use anyhow::Result;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicU64, Ordering},
    },
};

type LastSaved = Mutex<u64>;

pub(super) struct Pending {
    path: PathBuf,
    serial: u64,
    last: Arc<LastSaved>,
}

impl Pending {
    pub(super) fn start(path: PathBuf) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        static ACTIVE: Mutex<BTreeMap<PathBuf, Weak<LastSaved>>> = Mutex::new(BTreeMap::new());
        let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        active.retain(|_, value| value.strong_count() != 0);
        let last = active
            .get(&path)
            .and_then(Weak::upgrade)
            .unwrap_or_default();
        active.insert(path.clone(), Arc::downgrade(&last));
        Self {
            path,
            serial: NEXT.fetch_add(1, Ordering::Relaxed),
            last,
        }
    }

    pub(super) fn store(self, page: &Page) -> Result<()> {
        let mut saved = self.last.lock().unwrap_or_else(|e| e.into_inner());
        if self.serial > *saved {
            let mut public = page.clone();
            public.make_public();
            core::atomic_json(&self.path, &public)?;
            *saved = self.serial;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recommendations::tests::card;

    #[test]
    fn late_response_cannot_revert_an_avatar_on_reopen() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("likes.json");
        let other = dir.path().join("recent.json");
        let old = Pending::start(path.clone());
        let separate = Pending::start(other.clone());
        let new = Pending::start(path.clone());
        let mut page = Page {
            items: vec![card("RTX 3060", "581.80", 3)],
            total: 1,
            next_offset: None,
            group_keys: Vec::new(),
            my_avatar: Some(48),
            my_profiles: Some(super::super::LinkedProfiles {
                user: uuid::Uuid::new_v4().to_string(),
                revision: 1,
                links: super::super::CreatorLinks {
                    bilibili: "https://space.bilibili.com/8723".into(),
                    ..Default::default()
                },
            }),
        };
        page.items[0].mine = true;
        page.items[0].own_signature = Some("Private previous byline".into());
        page.items[0].avatar = 48;
        new.store(&page)?;
        page.items[0].avatar = 0;
        old.store(&page)?;
        separate.store(&page)?;
        let saved: Page = serde_json::from_slice(&std::fs::read(&path)?)?;
        assert_eq!(saved.items[0].avatar, 48);
        assert!(!saved.items[0].mine);
        assert!(saved.items[0].own_signature.is_none());
        assert!(!std::fs::read_to_string(&path)?.contains("Private previous byline"));
        assert_eq!(saved.my_avatar, None);
        assert!(saved.my_profiles.is_none());
        assert!(!std::fs::read_to_string(&path)?.contains("space.bilibili.com/8723"));
        let recent: Page = serde_json::from_slice(&std::fs::read(other)?)?;
        assert_eq!(recent.items[0].avatar, 0);

        // A later request that fails before saving cannot poison a valid write.
        let pending = Pending::start(path.clone());
        drop(Pending::start(path.clone()));
        page.items[0].avatar = 13;
        pending.store(&page)?;
        let saved: Page = serde_json::from_slice(&std::fs::read(path)?)?;
        assert_eq!(saved.items[0].avatar, 13);
        Ok(())
    }
}
