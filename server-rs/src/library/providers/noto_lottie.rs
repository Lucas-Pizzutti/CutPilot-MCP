use crate::error::{AppError, AppResult};
use crate::library::providers::{
    http_get_bytes, http_get_json, read_search_cache, write_asset_and_sidecar, write_search_cache,
    AssetCreditRecord, DownloadedAsset, ExternalSearchItem, MAX_SMALL_ASSET_BYTES,
};
use serde_json::Value;
use std::fs;
use std::path::Path;

const ALLOWED_HOSTS: &[&str] = &["googlefonts.github.io", "fonts.gstatic.com"];

pub fn parse_noto_icons(doc: &Value, query: &str, limit: usize) -> Vec<ExternalSearchItem> {
    let ql = query.trim().to_ascii_lowercase();
    let Some(arr) = doc.get("icons").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        let Some(cp) = item.get("codepoint").and_then(Value::as_str) else {
            continue;
        };
        let tags: Vec<String> = item
            .get("tags")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
            .unwrap_or_default();
        let title = tags
            .first()
            .cloned()
            .unwrap_or_else(|| format!("emoji_{cp}"));
        if !ql.is_empty()
            && !cp.to_ascii_lowercase().contains(&ql)
            && !tags.iter().any(|t| t.to_ascii_lowercase().contains(&ql))
        {
            continue;
        }
        let dl_url = format!("https://fonts.gstatic.com/s/e/notoemoji/latest/{cp}/lottie.json");
        out.push(ExternalSearchItem {
            provider: "noto_lottie".to_string(),
            asset_id: cp.to_string(),
            title,
            category: "lottie".to_string(),
            license: "Apache-2.0".to_string(),
            commercial_ok: true,
            attribution_required: false,
            author: Some("Google Noto Emoji".to_string()),
            author_url: Some("https://googlefonts.github.io/noto-emoji-animation/".to_string()),
            source_url: Some("https://googlefonts.github.io/noto-emoji-animation/".to_string()),
            preview_url: Some(format!(
                "https://fonts.gstatic.com/s/e/notoemoji/latest/{cp}/512.gif"
            )),
            download_url: Some(dl_url),
            tags,
            extra: None,
        });
        if out.len() >= limit {
            break;
        }
    }
    out
}

pub fn search(query: &str, limit: usize) -> AppResult<Vec<ExternalSearchItem>> {
    let cache_key = "noto_lottie:index";
    let doc = if let Some(cached) = read_search_cache(cache_key) {
        cached
    } else {
        let fetched = http_get_json(
            "https://googlefonts.github.io/noto-emoji-animation/data/api.json",
            ALLOWED_HOSTS,
        )?;
        write_search_cache(cache_key, &fetched);
        fetched
    };
    Ok(parse_noto_icons(&doc, query, limit))
}

pub fn download(asset_id: &str, base_dir: &Path) -> AppResult<DownloadedAsset> {
    let cp = asset_id.trim().to_ascii_lowercase();
    if cp.is_empty() || !cp.chars().all(|c| c.is_ascii_hexdigit() || c == '_') {
        return Err(AppError::invalid_arg(format!(
            "asset_id inválido para noto_lottie: '{asset_id}' (use o codepoint retornado na busca, ex.: '1f525')."
        )));
    }
    let dl_url = format!("https://fonts.gstatic.com/s/e/notoemoji/latest/{cp}/lottie.json");
    let dest_dir = base_dir.join("lottie").join("noto_emoji");
    let fname = format!("noto_{cp}.json");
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
        provider: "noto_lottie".to_string(),
        asset_id: cp.clone(),
        title: format!("Noto Animated Emoji ({cp})"),
        file_path: String::new(),
        license: "Apache-2.0".to_string(),
        commercial_ok: true,
        attribution_required: false,
        author: Some("Google Noto Emoji".to_string()),
        author_url: Some("https://googlefonts.github.io/noto-emoji-animation/".to_string()),
        source_url: Some(dl_url),
        api_credit: None,
        downloaded_at_epoch_s: 0,
        sha256: String::new(),
        tags: vec!["lottie".into(), "emoji".into(), "noto".into()],
        description: Some("Google Noto Animated Emoji (Lottie JSON for EffectCraft)".to_string()),
    };
    let sidecar_path = write_asset_and_sidecar(&dest_path, &bytes, "json", credit.clone())?;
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
