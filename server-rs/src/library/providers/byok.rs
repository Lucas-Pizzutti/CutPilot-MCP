use serde_json::Value;
pub struct Asset {
    pub id: String,
    pub kind: &'static str,
    pub title: String,
    pub license: String,
    pub url: String,
    pub author: Option<String>,
    pub page: Option<String>,
    pub preview: Option<String>,
    pub tags: Vec<String>,
}
impl Asset {
    pub fn new(v: &Value, kind: &'static str, license: &str) -> Option<Self> {
        Some(Self {
            id: v["id"].as_u64()?.to_string(),
            kind,
            title: String::new(),
            license: license.into(),
            url: String::new(),
            author: None,
            page: None,
            preview: None,
            tags: vec![],
        })
    }
    pub fn extension(&self, provider: &str) -> Option<String> {
        let (host, path) = self.url.strip_prefix("https://")?.split_once('/')?;
        if self
            .url
            .bytes()
            .any(|b| b <= 32 || b == 127 || b == b'\\' || b == b'"')
        {
            return None;
        }
        let ext = path
            .split(['?', '#'])
            .next()?
            .rsplit_once('.')?
            .1
            .to_ascii_lowercase();
        match (provider, self.kind, host, ext.as_str()) {
            ("pexels", "photo", "images.pexels.com", "jpg" | "jpeg" | "png")
            | ("pexels", "video", "videos.pexels.com" | "player.vimeo.com", "mp4")
            | (
                "pixabay",
                "video",
                "cdn.pixabay.com" | "videos.pixabay.com" | "pixabay.com",
                "mp4",
            )
            | ("pixabay", "sfx", "cdn.pixabay.com", "mp3" | "ogg" | "wav")
            | ("freesound", "sfx", "cdn.freesound.org", "mp3" | "ogg") => Some(ext),
            _ => None,
        }
    }
}
pub fn valid_mp4(b: &[u8]) -> bool {
    b.len() >= 16
        && &b[4..8] == b"ftyp"
        && matches!(
            &b[8..12],
            b"isom"
                | b"iso2"
                | b"iso4"
                | b"iso5"
                | b"iso6"
                | b"avc1"
                | b"mp41"
                | b"mp42"
                | b"M4V "
                | b"dash"
        )
}
