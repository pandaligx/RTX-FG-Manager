use std::collections::BTreeMap;
pub const LANGUAGES: [(&str, &str); 6] = [
    ("system", "跟随系统 / System"),
    ("zh-CN", "中文"),
    ("en", "English"),
    ("ru", "Русский"),
    ("ja", "日本語"),
    ("ko", "한국어"),
];
#[derive(Clone)]
pub struct Translator {
    pub language: String,
    catalog: std::sync::Arc<BTreeMap<String, String>>,
    patterns: std::sync::Arc<[(regex::Regex, String)]>,
}
impl Translator {
    pub fn new(choice: &str) -> Self {
        let language = if choice == "system" {
            crate::win::language()
        } else {
            choice.into()
        };
        let data = match language.as_str() {
            "ru" => include_str!("../../app/locales/ru.json"),
            "ja" => include_str!("../../app/locales/ja.json"),
            "ko" => include_str!("../../app/locales/ko.json"),
            "zh-CN" => "{}",
            _ => include_str!("../../app/locales/en.json"),
        };
        let mut catalog: BTreeMap<String, String> =
            serde_json::from_str(data).expect("bundled translations");
        if let Some(index) = ["en", "ru", "ja", "ko"].iter().position(|s| *s == language) {
            let extra: BTreeMap<String, [String; 4]> =
                serde_json::from_str(include_str!("../ui-translations.json"))
                    .expect("bundled UI translations");
            catalog.extend(extra.into_iter().map(|(k, v)| (k, v[index].clone())));
            let encore: BTreeMap<String, [String; 4]> =
                serde_json::from_str(include_str!("../assets/encore-translations.json"))
                    .expect("bundled Encore translations");
            for (key, values) in encore {
                catalog.entry(key).or_insert_with(|| values[index].clone());
            }
        }
        if language != "zh-CN" {
            let runtime: BTreeMap<String, String> =
                serde_json::from_str(include_str!("../assets/runtime-translations-en.json"))
                    .expect("runtime English fallback");
            for (key, value) in runtime {
                catalog.entry(key).or_insert(value);
            }
            let recipes: BTreeMap<String, String> = serde_json::from_str(include_str!(
                "../assets/recommendations-translations-en.json"
            ))
            .expect("recommendation English fallback");
            for (key, value) in recipes {
                catalog.entry(key).or_insert(value);
            }
            let fallback: BTreeMap<String, String> =
                serde_json::from_str(include_str!("../assets/community-translations-en.json"))
                    .expect("community English fallback");
            for (key, value) in fallback {
                catalog.entry(key).or_insert(value);
            }
        }
        let mut patterns = Vec::new();
        for (k, v) in &catalog {
            if k.contains("{0}") {
                let mut r = regex::escape(k);
                for i in 0..12 {
                    r = r.replace(&regex::escape(&format!("{{{i}}}")), "(.*?)");
                }
                if let Ok(r) = regex::Regex::new(&format!("(?s)^{r}$")) {
                    patterns.push((r, v.clone()));
                }
            }
        }
        patterns.sort_by_key(|(r, _)| std::cmp::Reverse(r.as_str().len()));
        Self {
            language,
            catalog: catalog.into(),
            patterns: patterns.into(),
        }
    }
    pub fn t(&self, s: &str) -> String {
        if self.language == "zh-CN" {
            return s.into();
        }
        if let Some(v) = self.catalog.get(s) {
            return v.clone();
        }
        if s.contains('\n') {
            return s
                .split('\n')
                .map(|line| self.t(line))
                .collect::<Vec<_>>()
                .join("\n");
        }
        for (r, v) in self.patterns.iter() {
            if let Some(c) = r.captures(s) {
                let mut result = v.clone();
                for i in 1..c.len() {
                    let value = if &c[i] == s {
                        c[i].to_owned()
                    } else {
                        self.t(&c[i])
                    };
                    result = result.replace(&format!("{{{}}}", i - 1), &value);
                }
                return result;
            }
        }
        for delimiter in ["：", " · ", " / "] {
            if s.contains(delimiter) {
                return s
                    .split(delimiter)
                    .map(|p| self.t(p))
                    .collect::<Vec<_>>()
                    .join(delimiter);
            }
        }
        for prefix in [
            "已部署 ",
            "开始扫描：",
            "列表未载入：",
            "已写入显示名称：",
            "请先完全退出游戏及同目录程序：",
        ] {
            if let Some(rest) = s.strip_prefix(prefix)
                && let Some(translated) = self.catalog.get(prefix)
            {
                return format!("{translated}{rest}");
            }
        }
        s.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renodx_compatibility_errors_preserve_the_specific_file_or_setting() {
        for locale in ["en", "ru", "ja", "ko"] {
            let tr = Translator::new(locale);
            for (prefix, detail) in [
                ("此版本不支持分享参数：", "ada_jitter"),
                ("运行库文件校验失败：", "sl.dlss.dll"),
                ("已有其他文件占用 DLL 入口，请先处理冲突：", "dxgi.dll"),
            ] {
                let key = format!("{prefix}{detail}");
                let msg = tr.t(&key);
                assert_ne!(msg, key, "{locale}");
                assert!(
                    msg.contains(detail) && !msg.contains('{'),
                    "{locale}: {msg}"
                );
            }
        }
    }

    #[test]
    fn sharing_and_detection_labels_follow_the_selected_language() {
        let keys = [
            "访问他的抖音",
            "访问他的哔哩哔哩",
            "访问他的小黑盒",
            "分享者名字",
            "CPU 型号",
            "副标题",
            "抖音主页",
            "哔哩哔哩主页",
            "小黑盒主页",
            "视频教程",
            "未识别",
            "DLSS：正在检测…",
            "反作弊：未检测到",
            "加载更多",
            "搜索游戏",
            "收起搜索",
            "全选",
            "全选搜索结果",
            "取消全选",
            "取消全选搜索结果",
            "没有匹配的游戏",
            "更多操作",
            "生成中间帧",
            "未启用原生 DLSS 时估算深度和运动（需重启）",
            "亚像素抖动（文字闪烁时关闭）",
            crate::mfg_unlock::x86::HELP,
            crate::mfg_unlock::x86::BLOCKED,
        ];
        let english = Translator::new("en");
        for locale in ["en", "ru", "ja", "ko"] {
            let translator = Translator::new(locale);
            for key in keys {
                let value = translator.t(key);
                assert_ne!(value, key, "{locale}: {key}");
                if locale != "en" {
                    assert_ne!(value, english.t(key), "{locale}: {key}");
                }
            }
        }
    }
}
