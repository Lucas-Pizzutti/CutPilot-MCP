use crate::error::{AppError, AppResult};
use crate::library::providers::{
    http_get_bytes, http_get_json, read_search_cache, url_encode_component,
    write_asset_and_sidecar, write_search_cache, AssetCreditRecord, DownloadedAsset,
    ExternalSearchItem, MAX_MODEL_ASSET_BYTES,
};
use serde_json::Value;
use std::fs;
use std::path::Path;

const ALLOWED_HOSTS: &[&str] = &["ambientcg.com", "cdn3.struffelproductions.com"];

pub fn parse_ambientcg_items(doc: &Value, default_cat: &str) -> Vec<ExternalSearchItem> {
    let mut out = Vec::new();
    let Some(arr) = doc.get("foundAssets").and_then(Value::as_array) else {
        return out;
    };
    for item in arr {
        let Some(id) = item.get("assetId").and_then(Value::as_str) else {
            continue;
        };
        let title = item
            .get("displayName")
            .and_then(Value::as_str)
            .unwrap_or(id)
            .to_string();
        let data_type = item.get("dataType").and_then(Value::as_str).unwrap_or("");
        let cat = if data_type.eq_ignore_ascii_case("3dmodel") {
            "model"
        } else {
            default_cat
        };
        let tags: Vec<String> = item
            .get("tags")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
            .unwrap_or_default();
        out.push(ExternalSearchItem {
            provider: "ambientcg".to_string(),
            asset_id: id.to_string(),
            title,
            category: cat.to_string(),
            license: "CC0-1.0".to_string(),
            commercial_ok: true,
            attribution_required: false,
            author: Some("ambientCG".to_string()),
            author_url: Some("https://ambientcg.com".to_string()),
            source_url: Some(format!("https://ambientcg.com/view?id={id}")),
            preview_url: item
                .pointer("/previewImage/256-PNG")
                .and_then(Value::as_str)
                .map(String::from),
            download_url: None,
            tags,
            extra: None,
        });
    }
    out
}

pub fn search(query: &str, category: Option<&str>, limit: usize) -> AppResult<Vec<ExternalSearchItem>> {
    let acg_type = match category.unwrap_or("model").to_ascii_lowercase().as_str() {
        "hdri" | "footage" => "HDRI",
        "material" | "texture" => "Material",
        _ => "3DModel",
    };
    let url = format!(
        "https://ambientcg.com/api/v3/assets?type={}&q={}&limit={}&sort=popular",
        url_encode_component(acg_type),
        url_encode_component(query),
        limit.min(50)
    );
    let cache_key = format!("ambientcg:search:{url}");
    let doc = if let Some(cached) = read_search_cache(&cache_key) {
        cached
    } else {
        let fetched = http_get_json(&url, ALLOWED_HOSTS)?;
        write_search_cache(&cache_key, &fetched);
        fetched
    };
    let default_cat = if acg_type == "3DModel" { "model" } else { "footage" };
    Ok(parse_ambientcg_items(&doc, default_cat))
}

pub fn download(asset_id: &str, variant: Option<&str>, base_dir: &Path) -> AppResult<DownloadedAsset> {
    let url = format!(
        "https://ambientcg.com/api/v3/assets?id={}&include=downloads",
        url_encode_component(asset_id)
    );
    let doc = http_get_json(&url, ALLOWED_HOSTS)?;
    let asset = doc
        .pointer("/foundAssets/0")
        .ok_or_else(|| AppError::not_found(format!("Asset ambientCG '{asset_id}' não encontrado.")))?;

    let mut chosen_url: Option<String> = None;
    let mut chosen_name: Option<String> = None;
    let want = variant.unwrap_or("1K").to_ascii_uppercase();

    if let Some(cats) = asset.pointer("/downloadFolders/default/downloadFiletypeCategories").and_then(Value::as_object) {
        for (_k, cat_obj) in cats {
            if let Some(dls) = cat_obj.get("downloads").and_then(Value::as_array) {
                for dl in dls {
                    let attr = dl.get("attribute").and_then(Value::as_str).unwrap_or("");
                    let link = dl.get("downloadLink").and_then(Value::as_str).unwrap_or("");
                    let fname = dl.get("fileName").and_then(Value::as_str).unwrap_or("asset.zip");
                    if link.starts_with("https://") {
                        if attr.to_ascii_uppercase().contains(&want) || chosen_url.is_none() {
                            chosen_url = Some(link.to_string());
                            chosen_name = Some(fname.to_string());
                            if attr.to_ascii_uppercase().contains(&want) {
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    let dl_url = chosen_url.ok_or_else(|| {
        AppError::not_found(format!("Nenhum link de download encontrado em ambientCG para '{asset_id}'."))
    })?;
    let fname = chosen_name.unwrap_or_else(|| format!("{asset_id}.zip"));
    let ext = Path::new(&fname)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("zip")
        .to_ascii_lowercase();
    let dest_path = base_dir.join("models").join("ambientcg").join(&fname);
    let bytes = http_get_bytes(&dl_url, ALLOWED_HOSTS, MAX_MODEL_ASSET_BYTES)?;

    let credit = AssetCreditRecord {
        provider: "ambientcg".to_string(),
        asset_id: asset_id.to_string(),
        title: asset
            .get("displayName")
            .and_then(Value::as_str)
            .unwrap_or(asset_id)
            .to_string(),
        file_path: String::new(),
        license: "CC0-1.0".to_string(),
        commercial_ok: true,
        attribution_required: false,
        author: Some("ambientCG".to_string()),
        author_url: Some("https://ambientcg.com".to_string()),
        source_url: Some(format!("https://ambientcg.com/view?id={asset_id}")),
        api_credit: None,
        downloaded_at_epoch_s: 0,
        sha256: String::new(),
        tags: vec!["ambientcg".into(), "cc0".into()],
        description: Some("Downloaded from ambientCG API v3".to_string()),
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
