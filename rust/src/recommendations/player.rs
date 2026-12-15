//! Optional public card details. Avatars are bundled assets, never arbitrary URLs.
use super::*;

pub const AVATAR_COUNT: u8 = 148;
// Keep automatic assignments stable even if more designs are added.
const ORIGINAL_AVATARS: u8 = 48;

pub fn avatar_slot(choice: u8, author: &str) -> u8 {
    if (1..=AVATAR_COUNT).contains(&choice) {
        return choice;
    }
    // Use only the already public opaque account ID. No email-based avatar requests.
    Sha256::digest(author.as_bytes())[0] % ORIGINAL_AVATARS + 1
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AvatarResponse {
    avatar: u8,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlayerProfile {
    pub avatar: u8,
    pub nickname: String,
    #[serde(default, rename = "linkedProfiles")]
    pub linked_profiles: Option<LinkedProfiles>,
}

/// Revision zero preserves the original per-card editor. An empty row after
/// unlinking explicitly hides old homepages, but not a card's tutorial.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkedProfiles {
    pub user: String,
    pub revision: u64,
    pub links: CreatorLinks,
}

/// Private, opt-in response used only by the account editor. The regular
/// profile and public cards never carry legacy suggestions.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EditorProfiles {
    user: String,
    revision: u64,
    links: CreatorLinks,
    #[serde(default)]
    suggestions: CreatorLinks,
}

impl LinkedProfiles {
    pub(super) fn validate(&self) -> Result<()> {
        ensure!(
            uuid::Uuid::parse_str(&self.user).is_ok()
                && (self.revision != 0 || self.links.is_empty())
                && self.revision < (1_u64 << 53)
                && self.links.tutorial.is_empty()
                && self.links.normalized()? == self.links,
            "推荐服务返回格式无效"
        );
        Ok(())
    }

    pub fn is_newer_for(&self, author: Option<&str>, current: Option<&Self>) -> bool {
        author == Some(self.user.as_str())
            && current.is_none_or(|old| old.user != self.user || old.revision < self.revision)
    }
}

pub fn valid_nickname(value: &str) -> bool {
    static VISIBLE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"[\p{L}\p{N}\p{S}]").unwrap());
    value.is_empty()
        || (public_text(value, 32, false).is_ok()
            && VISIBLE.is_match(value)
            && !value.chars().any(|c| {
                c.is_control()
                    || matches!(
                        c,
                        '@' | '\u{2028}'
                            | '\u{2029}'
                            | '\u{200b}'
                            | '\u{200e}'
                            | '\u{200f}'
                            | '\u{feff}'
                    )
            }))
}

impl Client {
    fn check_account_links(&self, profiles: &LinkedProfiles) -> Result<()> {
        profiles.validate()?;
        ensure!(
            self.author_id().as_deref() == Some(profiles.user.as_str()),
            "登录账号已更换，请重新打开关联平台"
        );
        Ok(())
    }

    pub fn linked_profiles(&self) -> Result<LinkedProfiles> {
        let value: LinkedProfiles = self.request(Method::GET, "/v1/me/links", None, true)?;
        self.check_account_links(&value)?;
        Ok(value)
    }

    /// Read saved links and separate, uncommitted suggestions for this owner.
    ///
    /// # Errors
    /// Returns an error if authentication, transport or the saved profile is invalid.
    pub fn profile_editor(&self) -> Result<(LinkedProfiles, CreatorLinks)> {
        let EditorProfiles {
            user,
            revision,
            links,
            mut suggestions,
        } = self.request(Method::GET, "/v1/me/links?history=1", None, true)?;
        let saved = LinkedProfiles {
            user,
            revision,
            links,
        };
        self.check_account_links(&saved)?;
        if revision != 0 {
            return Ok((saved, CreatorLinks::default()));
        }
        suggestions.tutorial.clear();
        Ok((saved, suggestions.normalized().unwrap_or_default()))
    }

    pub fn set_linked_profiles(
        &self,
        previous: &LinkedProfiles,
        input: &CreatorLinks,
    ) -> Result<LinkedProfiles> {
        self.check_account_links(previous)?;
        ensure!(input.tutorial.is_empty(), "请输入该平台的个人主页地址");
        let links = input.prepare_for_sharing()?;
        let saved: LinkedProfiles = self.request(
            Method::PUT,
            "/v1/me/links",
            Some(json!({"user":previous.user,"revision":previous.revision,"links":links})),
            true,
        )?;
        self.check_account_links(&saved)?;
        ensure!(
            saved.revision == previous.revision + u64::from(links != previous.links)
                && saved.links == links,
            "推荐服务返回格式无效"
        );
        if let Some(path) = self.profile_defaults_path(&saved.user) {
            let _ = core::atomic_json(&path, &saved.links);
        }
        Ok(saved)
    }

    pub fn player_profile(&self) -> Result<PlayerProfile> {
        let profile: PlayerProfile = self.request(Method::GET, "/v1/me/profile", None, true)?;
        ensure!(
            valid_nickname(&profile.nickname) && profile.avatar <= AVATAR_COUNT,
            "推荐服务返回格式无效"
        );
        if let Some(value) = &profile.linked_profiles {
            self.check_account_links(value)?;
        }
        Ok(profile)
    }

    pub fn set_nickname(&self, nickname: &str) -> Result<PlayerProfile> {
        ensure!(
            valid_nickname(nickname),
            "昵称最多 32 个字符，请勿使用邮箱或链接"
        );
        ensure!(
            self.player_card_capabilities()?["playerProfile"] == 1,
            "推荐服务尚未支持修改昵称，请稍后再试"
        );
        let profile: PlayerProfile = self.request(
            Method::PUT,
            "/v1/me/profile",
            Some(json!({"nickname":nickname})),
            true,
        )?;
        ensure!(
            profile.nickname == nickname.trim() && profile.avatar <= AVATAR_COUNT,
            "推荐服务返回格式无效"
        );
        if let Some(value) = &profile.linked_profiles {
            self.check_account_links(value)?;
        }
        Ok(profile)
    }
    pub fn author_id(&self) -> Option<String> {
        self.auth
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .session
            .as_ref()
            .filter(|s| s.expires_at > chrono::Utc::now().timestamp())
            .map(|s| s.user.id.clone())
    }

    pub fn avatar(&self) -> Result<u8> {
        let selected: AvatarResponse = self.request(Method::GET, "/v1/me/avatar", None, true)?;
        ensure!(selected.avatar <= AVATAR_COUNT, "头像不可用，请重新选择");
        Ok(selected.avatar)
    }

    pub fn set_avatar(&self, slot: u8) -> Result<u8> {
        ensure!(slot <= AVATAR_COUNT, "头像不可用，请重新选择");
        let capabilities = self.player_card_capabilities()?;
        ensure!(
            capabilities["playerCards"].as_u64().unwrap_or_default() >= 2
                && u64::from(slot)
                    <= capabilities["avatarCount"]
                        .as_u64()
                        .unwrap_or(u64::from(ORIGINAL_AVATARS)),
            "推荐服务尚未支持更换头像，请稍后再试"
        );
        let result: AvatarResponse = self.request(
            Method::PUT,
            "/v1/me/avatar",
            Some(json!({"avatar":slot})),
            true,
        )?;
        ensure!(result.avatar == slot, "头像更新失败，请刷新后重试");
        Ok(slot)
    }
}

#[cfg(windows)]
fn processor_name() -> Option<String> {
    use winreg::{RegKey, enums::HKEY_LOCAL_MACHINE};
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0")
        .ok()?
        .get_value("ProcessorNameString")
        .ok()
}

#[cfg(not(windows))]
fn processor_name() -> Option<String> {
    fs::read_to_string("/proc/cpuinfo")
        .ok()?
        .lines()
        .find_map(|line| {
            let (key, value) = line.split_once(':')?;
            (key.trim() == "model name").then(|| value.trim().to_owned())
        })
}

fn compact_cpu(name: &str) -> String {
    let model = name
        .split_once(" @ ")
        .map_or(name, |(n, _)| n)
        .replace(['®', '™'], "")
        .replace("(R)", "")
        .replace("(TM)", "")
        .replace("(tm)", "")
        .replace(" CPU", "");
    let model = model.split_whitespace().collect::<Vec<_>>().join(" ");
    let model = model
        .strip_suffix("-Core Processor")
        .and_then(|s| s.rsplit_once(' '))
        .filter(|(name, cores)| !name.is_empty() && cores.parse::<u16>().is_ok())
        .map_or_else(|| model.clone(), |(name, _)| name.to_owned());
    if public_text(&model, 80, true).is_err() {
        String::new()
    } else {
        model
    }
}

/// Only called when composing a new share, never during browsing.
pub fn local_cpu_model() -> String {
    processor_name()
        .as_deref()
        .map(compact_cpu)
        .unwrap_or_default()
}

/// Wire values remain stable even if the desktop model picker is reordered.
pub fn alias_key(model: &str) -> &str {
    match model {
        "NVIDIA GeForce RTX 4060" => "rtx4060",
        "NVIDIA GeForce RTX 5090" => "rtx5090",
        _ if crate::gpu_alias::NAMES.contains(&model) => model,
        _ => "unknown",
    }
}

impl Card {
    /// Only for local rendering. An empty ID can never pass publication validation.
    pub fn draft(content: Recipe, author: String, avatar: u8, editing: Option<&Self>) -> Self {
        let now = chrono::Utc::now().timestamp() as u64;
        Self {
            id: String::new(),
            author,
            avatar,
            own_signature: None,
            own_game_icon: false,
            revision: 0,
            updated_at: now,
            created_at: editing.map_or(Some(now), |c| c.created_at),
            likes: editing.map_or(0, |c| c.likes),
            downloads: editing.map_or(Some(0), |c| c.downloads),
            dislikes: editing.map_or(0, |c| c.dislikes),
            liked: false,
            disliked: false,
            reported: false,
            mine: false,
            status: "public".into(),
            content,
        }
    }
}

impl Recipe {
    pub fn card_lines(&self) -> (String, String) {
        let title = self.display_title();
        let project = self.project_title();
        let gpu = self
            .gpu_model
            .trim()
            .strip_prefix("NVIDIA GeForce ")
            .or_else(|| self.gpu_model.trim().strip_prefix("NVIDIA "))
            .unwrap_or(self.gpu_model.trim());
        let mut details = Vec::new();
        for part in [self.subtitle.trim(), gpu, self.cpu_model.trim(), &project] {
            if !part.is_empty()
                && !part.eq_ignore_ascii_case("unknown")
                && part != "未知"
                && !title.contains(part)
                && !details.contains(&part)
            {
                details.push(part);
            }
        }
        (title, details.join("  /  "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nickname_is_a_public_label_not_contact_information() {
        for valid in [
            "",
            "小南瓜🎃",
            "MyPlayer🎮",
            "Пилот",
            "プレイヤー",
            "모험가",
        ] {
            assert!(valid_nickname(valid));
        }
        assert!(valid_nickname(&"🎃".repeat(32)));
        for invalid in [
            "\u{200b}",
            "---",
            "a@b.com",
            "http://test",
            "c:/Users",
            "x\ny",
            "<svg/>",
            &"中".repeat(33),
        ] {
            assert!(!valid_nickname(invalid));
        }
    }

    #[test]
    fn local_cpu_label_keeps_the_model_only() {
        assert_eq!(
            compact_cpu("  13th Gen Intel(R) Core(TM) i7-13700KF CPU @ 3.4GHz  "),
            "13th Gen Intel Core i7-13700KF"
        );
        assert_eq!(
            compact_cpu(" AMD Ryzen 7  5800X3D  "),
            "AMD Ryzen 7 5800X3D"
        );
        assert_eq!(
            compact_cpu("AMD Ryzen 7 9800X3D 8-Core Processor"),
            "AMD Ryzen 7 9800X3D"
        );
        assert!(compact_cpu(r"C:\Users\private").is_empty());
        assert!(compact_cpu(&"x".repeat(81)).is_empty());
    }

    #[test]
    fn avatar_index_handles_every_choice_and_falls_back_to_stable_defaults() {
        for choice in 1..=AVATAR_COUNT {
            assert_eq!(avatar_slot(choice, "ignored"), choice);
        }
        assert_eq!(avatar_slot(0, "same"), avatar_slot(255, "same"));
        assert!((1..=ORIGINAL_AVATARS).contains(&avatar_slot(0, "same")));
        assert_eq!(avatar_slot(149, "same"), avatar_slot(0, "same"));
    }
}
