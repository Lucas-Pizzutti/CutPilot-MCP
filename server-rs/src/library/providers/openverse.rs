use crate::error::{AppError, AppResult};
use crate::library::providers::{
    http_get_bytes, http_get_json, is_commercial_safe_license, license_requires_attribution,
    read_search_cache, url_encode_component, write_asset_and_sidecar, write_search_cache,
    AssetCreditRecord, DownloadedAsset, ExternalSearchItem, MAX_AUDIO_ASSET_BYTES,
};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

const ALLOWED_HOSTS: &[&str] = &[
    "api.openverse.org",
    "upload.wikimedia.org",
    "cdn.freesound.org",
    "freesound.org",
    "mp3d.jamendo.com",
    "prod-1.storage.jamendo.com",
    "storage.jamendo.com",
    "live.staticflickr.com",
    "images.unsplash.com",
];

pub fn parse_openverse_results(doc: &Value, default_cat: &str) -> Vec<ExternalSearchItem> {
    let mut out = Vec::new();
    let Some(arr) = doc.get("results").and_then(Value::as_array) else {
        return out;
    };
    for item in arr {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        let title = item.get("title").and_then(Value::as_str).unwrap_or(id).to_string();
        let lic = item.get("license").and_then(Value::as_str).unwrap_or("by");
        let lic_ver = item.get("license_version").and_then(Value::as_str).unwrap_or("4.0");
        let full_lic = if lic.eq_ignore_ascii_case("cc0") {
            "CC0-1.0".to_string()
        } else {
            format!("CC-{}-{}", lic.to_ascii_uppercase(), lic_ver)
        };
        let tags: Vec<String> = item
            .get("tags")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|t| t.get("name").and_then(Value::as_str).map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        out.push(ExternalSearchItem {
            provider: "openverse".to_string(),
            asset_id: id.to_string(),
            title,
            category: default_cat.to_string(),
            commercial_ok: is_commercial_safe_license(&full_lic),
            attribution_required: license_requires_attribution(&full_lic),
            license: full_lic,
            author: item.get("creator").and_then(Value::as_str).map(String::from),
            author_url: item.get("creator_url").and_then(Value::as_str).map(String::from),
            source_url: item
                .get("foreign_landing_url")
                .and_then(Value::as_str)
                .map(String::from),
            preview_url: item.get("thumbnail").and_then(Value::as_str).map(String::from),
            download_url: item.get("url").and_then(Value::as_str).map(String::from),
            tags,
            extra: Some(json!({
                "source": item.get("source"),
                "duration_ms": item.get("duration"),
                "filetype": item.get("filetype"),
            })),
        });
    }
    out
}

pub fn search(
    query: &str,
    category: Option<&str>,
    allow_nc: bool,
    limit: usize,
) -> AppResult<Vec<ExternalSearchItem>> {
    let cat_lower = category.unwrap_or("sfx").to_ascii_lowercase();
    let is_image = matches!(cat_lower.as_str(), "image" | "images" | "footage" | "overlay");
    let endpoint = if is_image { "images" } else { "audio" };
    let lic_filter = if allow_nc { "" } else { "&license_type=commercial" };
    let sub_cat = if !is_image && cat_lower == "sfx" {
        "&category=sound_effect"
    } else if !is_image && cat_lower == "music" {
        "&category=music"
    } else {
        ""
    };
    let url = format!(
        "https://api.openverse.org/v1/{endpoint}/?q={}&page_size={}{lic_filter}{sub_cat}",
        url_encode_component(query),
        limit.min(20)
    );
    let cache_key = format!("openverse:{url}");
    let doc = if let Some(cached) = read_search_cache(&cache_key) {
        cached
    } else {
        let fetched = http_get_json(&url, ALLOWED_HOSTS)?;
        write_search_cache(&cache_key, &fetched);
        fetched
    };
    let out_cat = if is_image {
        "footage"
    } else if cat_lower == "music" {
        "music"
    } else {
        "sfx"
    };
    Ok(parse_openverse_results(&doc, out_cat))
}

pub fn download(asset_id: &str, category: Option<&str>, base_dir: &Path) -> AppResult<DownloadedAsset> {
    let cat_lower = category.unwrap_or("sfx").to_ascii_lowercase();
    let is_image = matches!(cat_lower.as_str(), "image" | "images" | "footage" | "overlay");
    let endpoint = if is_image { "images" } else { "audio" };
    let detail_url = format!(
        "https://api.openverse.org/v1/{endpoint}/{}/",
        url_encode_component(asset_id)
    );
    let item = http_get_json(&detail_url, ALLOWED_HOSTS)?;
    let dl_url = item
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| AppError::not_found(format!("URL ausente para Openverse '{asset_id}'.")))?;
    let ext = item
        .get("filetype")
        .and_then(Value::as_str)
        .map(|s| s.trim_start_matches('.').to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            Path::new(dl_url.split('?').next().unwrap_or(dl_url))
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
        })
        .unwrap_or_else(|| if is_image { "jpg".to_string() } else { "ogg".to_string() });

    let subdir = if is_image {
        "footage"
    } else if cat_lower == "music" {
        "music"
    } else {
        "sfx"
    };
    let dest_dir = base_dir.join(subdir).join("openverse");
    let fname = format!("{asset_id}.{ext}");
    let dest_path = dest_dir.join(&fname);
    let sidecar_guess = dest_dir.join(format!("{fname}.meta.json"));

    if dest_path.is_file() && sidecar_guess.is_file() {
        if let Ok(raw) = fs::read_to_string(&sidecar_guess) {
            if let Ok(credit) = serde_json::from_str::<AssetCreditRecord>(&raw) {
                return Ok(DownloadedAsset {
                    local_path: dest_path,
                    sidecar_path: sidecar_guess,
                    companions: Vec::new(),
                    credit,
                    cache_hit: true,
                });
            }
        }
    }

    let bytes = http_get_bytes(dl_url, ALLOWED_HOSTS, MAX_AUDIO_ASSET_BYTES)?;
    let lic = item.get("license").and_then(Value::as_str).unwrap_or("by");
    let lic_ver = item.get("license_version").and_then(Value::as_str).unwrap_or("4.0");
    let full_lic = if lic.eq_ignore_ascii_case("cc0") {
        "CC0-1.0".to_string()
    } else {
        format!("CC-{}-{}", lic.to_ascii_uppercase(), lic_ver)
    };
    let credit = AssetCreditRecord {
        provider: "openverse".to_string(),
        asset_id: asset_id.to_string(),
        title: item
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or(asset_id)
            .to_string(),
        file_path: String::new(),
        commercial_ok: is_commercial_safe_license(&full_lic),
        attribution_required: license_requires_attribution(&full_lic),
        license: full_lic,
        author: item.get("creator").and_then(Value::as_str).map(String::from),
        author_url: item.get("creator_url").and_then(Value::as_str).map(String::from),
        source_url: item
            .get("foreign_landing_url")
            .and_then(Value::as_str)
            .map(String::from),
        api_credit: None,
        downloaded_at_epoch_s: 0,
        sha256: String::new(),
        tags: vec!["openverse".into(), subdir.into()],
        description: Some("Downloaded via Openverse API v1".to_string()),
    };
    let sidecar_path = write_asset_and_sidecar(&dest_path, &bytes, &ext, credit.clone())?;
    let saved_credit = fs::read_to_string(&sidecar_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(credit);

    Ok(DownloadedAsset {
        local_path: dest_path,
        sidecar_path,
        companions: Vec::new(),
        credit: saved_credit,
        cache_hit: false,
    })
}
