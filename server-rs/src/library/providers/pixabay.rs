use super::byok::Asset;
use serde_json::Value;
// A API pública não lista SFX. Para áudio, PIXABAY_AUDIO_CATALOG aponta
// para um JSON local {"hits":[{"id":1,"tags":"...","user":"...",
// "pageURL":"https://pixabay.com/...","audioURL":"https://cdn.pixabay.com/...mp3"}]}.
pub fn parse(v: &Value, audio: bool) -> Option<Asset> {
    let mut item = Asset::new(
        v,
        if audio { "sfx" } else { "video" },
        "Pixabay Content License",
    )?;
    item.url = if audio {
        v["audioURL"].as_str()?
    } else {
        ["large", "medium", "small", "tiny"]
            .iter()
            .find_map(|&size| v["videos"][size]["url"].as_str().filter(|s| !s.is_empty()))?
    }
    .into();
    item.author = v["user"].as_str().map(String::from);
    item.title = v["tags"].as_str().unwrap_or(&item.id).into();
    item.tags = item.title.split(',').map(|s| s.trim().to_owned()).collect();
    item.page = v["pageURL"].as_str().map(String::from);
    item.preview = v["videos"]["medium"]["thumbnail"]
        .as_str()
        .map(String::from);
    Some(item)
}
