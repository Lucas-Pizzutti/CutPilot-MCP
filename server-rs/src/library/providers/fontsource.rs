use crate::error::AppResult;
use crate::library::providers::{
    http_get_bytes, http_get_json, read_search_cache, url_encode_component,
    write_asset_and_sidecar, write_search_cache, AssetCreditRecord, DownloadedAsset,
    ExternalSearchItem, MAX_SMALL_ASSET_BYTES,
};
use serde_json::Value;
use std::fs;
use std::path::Path;

const ALLOWED_HOSTS: &[&str] = &[
    "api.fontsource.org",
    "cdn.jsdelivr.net",
    "cdn.fontsource.org",
    "fonts.gstatic.com",
];

pub fn parse_fontsource_list(doc: &Value, query: &str, limit: usize) -> Vec<ExternalSearchItem> {
    let ql = query.trim().to_ascii_lowercase();
    let Some(arr) = doc.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        let family = item.get("family").and_then(Value::as_str).unwrap_or(id);
        let category = item.get("category").and_then(Value::as_str).unwrap_or("sans-serif");
        if !ql.is_empty()
            && !id.to_ascii_lowercase().contains(&ql)
            && !family.to_ascii_lowercase().contains(&ql)
            && !category.to_ascii_lowercase().contains(&ql)
        {
            continue;
        }
        out.push(ExternalSearchItem {
            provider: "fontsource".to_string(),
            asset_id: id.to_string(),
            title: family.to_string(),
            category: "font".to_string(),
            license: "OFL-1.1".to_string(),
            commercial_ok: true,
            attribution_required: false,
            author: None,
            author_url: None,
            source_url: Some(format!("https://fontsource.org/fonts/{id}")),
            preview_url: None,
            download_url: None,
            tags: vec!["font".into(), category.to_string(), "fontsource".into()],
            extra: item.get("weights").cloned(),
        });
        if out.len() >= limit {
            break;
        }
    }
    out
}

pub fn search(query: &str, limit: usize) -> AppResult<Vec<ExternalSearchItem>> {
    let cache_key = "fontsource:all";
    let doc = if let Some(cached) = read_search_cache(cache_key) {
        cached
    } else {
        let fetched = http_get_json("https://api.fontsource.org/v1/fonts", ALLOWED_HOSTS)?;
        write_search_cache(cache_key, &fetched);
        fetched
    };
    Ok(parse_fontsource_list(&doc, query, limit))
}

pub fn download(asset_id: &str, variant: Option<&str>, base_dir: &Path) -> AppResult<DownloadedAsset> {
    let weight = variant.unwrap_or("400").trim();
    let detail_url = format!(
        "https://api.fontsource.org/v1/fonts/{}",
        url_encode_component(asset_id)
    );
    let doc = http_get_json(&detail_url, ALLOWED_HOSTS)?;
    let family = doc
        .get("family")
        .and_then(Value::as_str)
        .unwrap_or(asset_id)
        .to_string();
    let license = doc
        .get("license")
        .and_then(Value::as_str)
        .unwrap_or("OFL-1.1")
        .to_string();

    // Fontsource detail JSON exposes variants.<weight>.normal.latin.url.{woff2,woff,ttf}
    let url_node = doc
        .pointer(&format!("/variants/{weight}/normal/latin/url"))
        .or_else(|| doc.pointer("/variants/400/normal/latin/url"))
        .or_else(|| doc.pointer("/variants/700/normal/latin/url"));

    let (dl_url, ext) = if let Some(u) = url_node.and_then(|n| n.get("ttf")).and_then(Value::as_str) {
        (u.to_string(), "ttf")
    } else if let Some(u) = url_node.and_then(|n| n.get("woff2")).and_then(Value::as_str) {
        (u.to_string(), "woff2")
    } else {
        // Fallback direct jsDelivr CDN path for Fontsource latin woff2
        (
            format!("https://cdn.jsdelivr.net/fontsource/fonts/{asset_id}@latest/latin-{weight}-normal.woff2"),
            "woff2",
        )
    };

    let dest_dir = base_dir.join("fonts").join("fontsource");
    let fname = format!("{asset_id}_{weight}.{ext}");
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

    let bytes = http_get_bytes(&dl_url, ALLOWED_HOSTS, MAX_SMALL_ASSET_BYTES)?;
    let credit = AssetCreditRecord {
        provider: "fontsource".to_string(),
        asset_id: asset_id.to_string(),
        title: format!("{family} ({weight})"),
        file_path: String::new(),
        license,
        commercial_ok: true,
        attribution_required: false,
        author: None,
        author_url: None,
        source_url: Some(format!("https://fontsource.org/fonts/{asset_id}")),
        api_credit: None,
        downloaded_at_epoch_s: 0,
        sha256: String::new(),
        tags: vec!["font".into(), "fontsource".into()],
        description: Some(format!("Fontsource open-source font: {family}")),
    };
    let sidecar_path = write_asset_and_sidecar(&dest_path, &bytes, ext, credit.clone())?;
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
