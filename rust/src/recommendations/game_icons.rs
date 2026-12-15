//! A game can contribute one 64 px thumbnail per public recipe. The service
//! never receives a source file, executable, location, URL or image metadata.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{RgbaImage, imageops};
use std::collections::BTreeMap;

const SIDE: u32 = 64;
const BYTES: usize = (SIDE * SIDE * 4) as usize;
pub const BATCH: usize = 12;

#[derive(Clone)]
pub struct Thumbnail(RgbaImage);

#[derive(Default)]
pub enum Change {
    #[default]
    Preserve,
    Clear,
    Attach(Thumbnail),
}

impl Change {
    pub fn apply(&self, mut body: Value) -> Result<Value> {
        match self {
            Self::Preserve => return Ok(body),
            Self::Clear => body["icon"] = Value::Null,
            Self::Attach(icon) => body["icon"] = STANDARD.encode(icon.0.as_raw()).into(),
        }
        ensure!(
            serde_json::to_vec(&body)?.len() <= 65536,
            "分享内容过长，请缩短备注或取消附带图标"
        );
        Ok(body)
    }
}

impl Thumbnail {
    /// The source is the real game artwork already displayed by the library.
    pub fn from_bgra(width: u32, height: u32, data: &[u8]) -> Option<Self> {
        if !(1..=1024).contains(&width)
            || !(1..=1024).contains(&height)
            || data.len() != width as usize * height as usize * 4
        {
            return None;
        }
        let mut src = RgbaImage::from_raw(width, height, data.to_vec())?;
        for pixel in src.pixels_mut() {
            pixel.0.swap(0, 2);
            let a = u32::from(pixel[3]);
            for c in &mut pixel.0[..3] {
                *c = ((u32::from(*c) * a + 127) / 255) as u8;
            }
        }
        let largest = width.max(height);
        let scale = |n: u32| ((n * SIDE + largest / 2) / largest).clamp(1, SIDE);
        let (w, h) = (scale(width), scale(height));
        let mut icon = RgbaImage::new(SIDE, SIDE);
        let thumb = imageops::resize(&src, w, h, imageops::FilterType::Lanczos3);
        imageops::replace(
            &mut icon,
            &thumb,
            ((SIDE - w) / 2).into(),
            ((SIDE - h) / 2).into(),
        );
        for pixel in icon.pixels_mut() {
            let a = u32::from(pixel[3]);
            for c in &mut pixel.0[..3] {
                *c = (u32::from(*c) * 255 + a / 2)
                    .checked_div(a)
                    .unwrap_or(0)
                    .min(255) as u8;
            }
        }
        (icon.pixels().filter(|p| p[3] >= 32).take(64).count() == 64).then_some(Self(icon))
    }
    pub fn into_bgra(mut self) -> RgbaImage {
        for p in self.0.pixels_mut() {
            p.0.swap(0, 2);
        }
        self.0
    }
}

pub(crate) fn valid_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn parse(hash: &str, data: &str) -> Option<Thumbnail> {
    if !valid_hash(hash) || data.len() != BYTES.div_ceil(3) * 4 {
        return None;
    }
    let bytes = STANDARD.decode(data).ok()?;
    if bytes.len() != BYTES || format!("{:x}", Sha256::digest(&bytes)) != hash {
        return None;
    }
    Some(Thumbnail(RgbaImage::from_raw(SIDE, SIDE, bytes)?))
}

#[derive(Deserialize)]
struct Icons {
    icons: BTreeMap<String, String>,
}
fn decode(keys: &[String], response: Icons) -> Vec<(String, Thumbnail)> {
    keys.iter()
        .filter_map(|hash| Some((hash.clone(), parse(hash, response.icons.get(hash)?)?)))
        .collect()
}
/// The UI test mode never contacts the live service.
pub fn preview(keys: &[String], values: &Value) -> Vec<(String, Thumbnail)> {
    keys.iter()
        .filter_map(|hash| Some((hash.clone(), parse(hash, values.get(hash)?.as_str()?)?)))
        .collect()
}
impl Client {
    pub fn discover_icons(&self, keys: &[String]) -> Result<Vec<(String, Thumbnail)>> {
        ensure!(
            (1..=BATCH).contains(&keys.len()) && keys.iter().all(|s| valid_hash(s)),
            "推荐请求无效"
        );
        let route = format!("/v1/discover/icons?ids={}", keys.join(","));
        Ok(decode(
            keys,
            self.request(Method::GET, &route, None, false)?,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rendered_game_only_round_trips_as_square_rgba_without_hidden_data() -> Result<()> {
        let mut input = [17, 65, 99, 255].repeat(96 * 48);
        input[..80].fill(0);
        let logo = Thumbnail::from_bgra(96, 48, &input).unwrap();
        assert_eq!(logo.0.dimensions(), (64, 64));
        assert_eq!(logo.0.get_pixel(0, 0).0, [0; 4]);
        assert_eq!(logo.0.get_pixel(32, 32).0, [99, 65, 17, 255]);
        let hash = format!("{:x}", Sha256::digest(logo.0.as_raw()));
        let request = Change::Attach(logo).apply(json!({"content":{"title":"Steam"}}))?;
        assert_eq!(request["icon"].as_str().unwrap().len(), 21848);
        assert!(request["content"].get("icon").is_none());
        assert_eq!(
            parse(&hash, request["icon"].as_str().unwrap())
                .unwrap()
                .into_bgra()
                .get_pixel(32, 32)
                .0,
            [17, 65, 99, 255]
        );
        assert!(Change::Preserve.apply(json!({}))?.get("icon").is_none());
        assert!(
            Change::Clear
                .apply(json!({}))?
                .get("icon")
                .unwrap()
                .is_null()
        );
        Ok(())
    }
    #[test]
    fn malformed_or_unrequested_icons_do_not_become_game_logos() {
        assert!(Thumbnail::from_bgra(32, 32, &[0; 4096]).is_none());
        assert!(Thumbnail::from_bgra(u32::MAX, 1, &[]).is_none());
        assert!(Thumbnail::from_bgra(2, 2, &[1, 2, 3]).is_none());
        let bytes = vec![255; BYTES];
        let hash = format!("{:x}", Sha256::digest(&bytes));
        let data = STANDARD.encode(&bytes);
        assert!(parse("../../x", &data).is_none());
        assert!(parse(&hash, "file://bad").is_none());
        assert!(parse(&"0".repeat(64), &data).is_none());
        let icons = BTreeMap::from([(hash, data)]);
        assert!(decode(&["0".repeat(64)], Icons { icons }).is_empty());
        let change = Change::Attach(Thumbnail::from_bgra(SIDE, SIDE, &bytes).unwrap());
        assert!(change.apply(json!({"title":"x".repeat(65536)})).is_err());
    }
}
