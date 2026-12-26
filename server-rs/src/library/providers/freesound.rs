use super::byok::Asset;
use serde_json::Value;
pub fn parse(v: &Value) -> Option<Asset> {
    let license = v["license"].as_str()?.trim_end_matches('/');
    let suffix = license
        .strip_prefix("https://creativecommons.org/")
        .or_else(|| license.strip_prefix("http://creativecommons.org/"))?;
    let (kind, version) = suffix.rsplit_once('/')?;
    if !matches!(version, "1.0" | "2.0" | "2.5" | "3.0" | "4.0") {
        return None;
    }
    let code = match kind {
        "publicdomain/zero" => "CC0",
        "licenses/by" => "CC-BY",
        "licenses/by-nc" => "CC-BY-NC",
        _ => return None,
    };
    let mut item = Asset::new(v, "sfx", &format!("{code}-{version}"))?;
    item.url = ["preview-hq-mp3", "preview-hq-ogg", "preview-lq-mp3"]
        .iter()
        .find_map(|&k| v["previews"][k].as_str())?
        .into();
    item.preview = Some(item.url.clone());
    item.title = v["name"].as_str()?.into();
    item.author = Some(v["username"].as_str()?.into());
    item.page = v["url"].as_str().map(String::from);
    item.tags = v["tags"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t.as_str().map(String::from))
        .collect();
    Some(item)
}
