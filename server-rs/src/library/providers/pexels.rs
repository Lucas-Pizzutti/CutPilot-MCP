use super::byok::Asset;
use serde_json::Value;
pub fn parse(v: &Value, photo: bool) -> Option<Asset> {
    let mut item = Asset::new(v, if photo { "photo" } else { "video" }, "Pexels License")?;
    item.url = if photo {
        v["src"]["original"].as_str()?
    } else {
        v["video_files"]
            .as_array()?
            .iter()
            .filter(|f| f["file_type"] == "video/mp4")
            .min_by_key(|f| f["width"].as_u64().unwrap_or(0).abs_diff(1920))?["link"]
            .as_str()?
    }
    .into();
    item.author = if photo {
        v["photographer"].as_str()
    } else {
        v["user"]["name"].as_str()
    }
    .map(String::from);
    item.title = v["alt"].as_str().unwrap_or(&item.id).into();
    item.page = v["url"].as_str().map(String::from);
    item.preview = if photo {
        v["src"]["small"].as_str()
    } else {
        v["image"].as_str()
    }
    .map(String::from);
    Some(item)
}
