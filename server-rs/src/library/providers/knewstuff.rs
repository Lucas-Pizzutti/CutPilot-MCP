use crate::error::{AppError, AppResult};
use crate::library::providers::{
    http_get_bytes, http_get_json, is_commercial_safe_license, license_requires_attribution,
    read_search_cache, url_encode_component, write_asset_and_sidecar, write_search_cache,
    AssetCreditRecord, DownloadedAsset, ExternalSearchItem, MAX_SMALL_ASSET_BYTES,
};
use serde_json::{json, Value};
use std::path::Path;

const ALLOWED_HOSTS: &[&str] = &[
    "api.kde-look.org",
    "api.opendesktop.org",
    "store.kde.org",
    "files.kde.org",
    "cn.pling.com",
    "dl.opendesktop.org",
    "pling.com",
    "github.com",
    "raw.githubusercontent.com",
    "objects.githubusercontent.com",
];

fn resolve_category_ids(category: Option<&str>) -> AppResult<Vec<String>> {
    let cache_key = "kde_store:categories";
    let doc = if let Some(cached) = read_search_cache(cache_key) {
        cached
    } else {
        let fetched = http_get_json(
            "https://api.kde-look.org/ocs/v1/content/categories?format=json",
            ALLOWED_HOSTS,
        )?;
        write_search_cache(cache_key, &fetched);
        fetched
    };

    let wanted = category.unwrap_or("all").trim().to_ascii_lowercase();
    let mut ids = Vec::new();
    if let Some(arr) = doc.pointer("/ocs/data").and_then(Value::as_array) {
        for c in arr {
            let name = c.get("name").and_then(Value::as_str).unwrap_or("");
            let nl = name.to_ascii_lowercase();
            let id = c.get("id").and_then(Value::as_str).unwrap_or("");
            if id.is_empty() {
                continue;
            }
            let matched = match wanted.as_str() {
                "lut" | "luts" => nl.contains("kdenlive") && nl.contains("lut"),
                "luma" | "lumas" | "wipe" | "wipes" => nl.contains("kdenlive") && (nl.contains("fx") || nl.contains("wipe") || nl.contains("luma")),
                "title" | "titles" => nl.contains("kdenlive") && nl.contains("title"),
                "preset" | "presets" | "effect" | "effects" => nl.contains("kdenlive") && nl.contains("effect"),
                _ => nl.contains("kdenlive"),
            };
            if matched {
                ids.push(id.to_string());
            }
        }
    }
    Ok(ids)
}

pub fn parse_ocs_items(doc: &Value, default_category: &str) -> Vec<ExternalSearchItem> {
    let mut out = Vec::new();
    let Some(arr) = doc.pointer("/ocs/data").and_then(Value::as_array) else {
        return out;
    };
    for item in arr {
        let id = item.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        if id.is_empty() {
            continue;
        }
        let title = item
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(&id)
            .to_string();
        let license = item
            .get("license")
            .and_then(Value::as_str)
            .unwrap_or("Unknown")
            .to_string();
        let author = item.get("personid").and_then(Value::as_str).map(String::from);
        let source_url = item.get("detailpage").and_then(Value::as_str).map(String::from);
        let preview_url = item.get("previewpic1").and_then(Value::as_str).map(String::from);
        let download_url = item.get("downloadlink1").and_then(Value::as_str).map(String::from);
        let typename = item.get("typename").and_then(Value::as_str).unwrap_or("");
        let cat = if typename.to_ascii_lowercase().contains("lut") {
            "lut"
        } else if typename.to_ascii_lowercase().contains("title") {
            "title"
        } else if typename.to_ascii_lowercase().contains("fx") || typename.to_ascii_lowercase().contains("wipe") {
            "luma"
        } else {
            default_category
        };
        out.push(ExternalSearchItem {
            provider: "kde_store".to_string(),
            asset_id: id,
            title,
            category: cat.to_string(),
            commercial_ok: is_commercial_safe_license(&license),
            attribution_required: license_requires_attribution(&license),
            license,
            author,
            author_url: None,
            source_url,
            preview_url,
            download_url,
            tags: vec!["kdenlive".into(), "kde-store".into(), cat.into()],
            extra: Some(json!({ "typename": typename })),
        });
    }
    out
}

pub fn search(query: &str, category: Option<&str>, limit: usize) -> AppResult<Vec<ExternalSearchItem>> {
    let cat_ids = resolve_category_ids(category)?;
    let cats_param = cat_ids.join("x");
    let url = format!(
        "https://api.kde-look.org/ocs/v1/content/data?categories={}&search={}&sortmode=high&page=0&pagesize={}&format=json",
        url_encode_component(&cats_param),
        url_encode_component(query),
        limit.min(50)
    );
    let cache_key = format!("kde_store:search:{url}");
    let doc = if let Some(cached) = read_search_cache(&cache_key) {
        cached
    } else {
        let fetched = http_get_json(&url, ALLOWED_HOSTS)?;
        write_search_cache(&cache_key, &fetched);
        fetched
    };
    Ok(parse_ocs_items(&doc, category.unwrap_or("lut")))
}

pub fn download(asset_id: &str, category: Option<&str>, base_dir: &Path) -> AppResult<DownloadedAsset> {
    let url = format!(
        "https://api.kde-look.org/ocs/v1/content/data/{}?format=json",
        url_encode_component(asset_id)
    );
    let doc = http_get_json(&url, ALLOWED_HOSTS)?;
    let items = parse_ocs_items(&doc, category.unwrap_or("lut"));
    let item = items.into_iter().next().ok_or_else(|| {
        AppError::not_found(format!("Item KDE Store '{asset_id}' não encontrado."))
    })?;
    let dl_url = item
        .download_url
        .as_deref()
        .filter(|s| s.starts_with("https://"))
        .ok_or_else(|| AppError::not_found("Item KDE Store não possui link de download HTTPS."))?;

    let raw_fname = dl_url
        .split('?')
        .next()
        .unwrap_or(dl_url)
        .rsplit('/')
        .next()
        .unwrap_or("kde_asset.dat");
    let ext = Path::new(raw_fname)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("dat")
        .to_ascii_lowercase();
    let subdir = match item.category.as_str() {
        "luma" => "lumas",
        "title" => "titles",
        "preset" => "presets",
        _ => "luts",
    };
    let dest_path = base_dir
        .join(subdir)
        .join("kde_store")
        .join(format!("{asset_id}_{raw_fname}"));
    let sidecar_guess = dest_path
        .parent()
        .unwrap()
        .join(format!("{asset_id}_{raw_fname}.meta.json"));

    if dest_path.is_file() && sidecar_guess.is_file() {
        if let Ok(raw) = std::fs::read_to_string(&sidecar_guess) {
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

    let bytes = http_get_bytes(dl_url, ALLOWED_HOSTS, MAX_SMALL_ASSET_BYTES)?;
    let credit = AssetCreditRecord {
        provider: "kde_store".to_string(),
        asset_id: item.asset_id,
        title: item.title,
        file_path: String::new(),
        license: item.license,
        commercial_ok: item.commercial_ok,
        attribution_required: item.attribution_required,
        author: item.author,
        author_url: item.author_url,
        source_url: item.source_url,
        api_credit: None,
        downloaded_at_epoch_s: 0,
        sha256: String::new(),
        tags: item.tags,
        description: Some("Downloaded from KDE Store (OCS v1)".to_string()),
    };
    let sidecar_path = write_asset_and_sidecar(&dest_path, &bytes, &ext, credit.clone())?;
    let saved_credit = std::fs::read_to_string(&sidecar_path)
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
