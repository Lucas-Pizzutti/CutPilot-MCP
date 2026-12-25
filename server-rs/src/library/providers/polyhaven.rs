use crate::error::{AppError, AppResult};
use crate::library::providers::{
    http_get_bytes, http_get_json, read_search_cache, safe_relative_path, write_asset_and_sidecar,
    write_search_cache, AssetCreditRecord, DownloadedAsset, ExternalSearchItem,
    MAX_MODEL_ASSET_BYTES,
};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

const ALLOWED_HOSTS: &[&str] = &["api.polyhaven.com", "dl.polyhaven.org", "cdn.polyhaven.com"];

pub fn parse_polyhaven_catalog(doc: &Value, query: &str, wanted_cat: &str, limit: usize) -> Vec<ExternalSearchItem> {
    let ql = query.trim().to_ascii_lowercase();
    let Some(map) = doc.as_object() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (id, info) in map {
        let name = info.get("name").and_then(Value::as_str).unwrap_or(id);
        let tags: Vec<String> = info
            .get("tags")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
            .unwrap_or_default();
        let cats: Vec<String> = info
            .get("categories")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
            .unwrap_or_default();

        if !ql.is_empty() {
            let hit = id.to_ascii_lowercase().contains(&ql)
                || name.to_ascii_lowercase().contains(&ql)
                || tags.iter().any(|t| t.to_ascii_lowercase().contains(&ql))
                || cats.iter().any(|c| c.to_ascii_lowercase().contains(&ql));
            if !hit {
                continue;
            }
        }
        let mut all_tags = tags;
        all_tags.extend(cats);
        all_tags.push("cc0".to_string());
        all_tags.push("polyhaven".to_string());

        out.push(ExternalSearchItem {
            provider: "polyhaven".to_string(),
            asset_id: id.clone(),
            title: name.to_string(),
            category: wanted_cat.to_string(),
            license: "CC0-1.0".to_string(),
            commercial_ok: true,
            attribution_required: false,
            author: info
                .get("authors")
                .and_then(Value::as_object)
                .map(|m| m.keys().cloned().collect::<Vec<_>>().join(", ")),
            author_url: None,
            source_url: Some(format!("https://polyhaven.com/a/{id}")),
            preview_url: Some(format!("https://cdn.polyhaven.com/asset_img/thumbs/{id}.png?width=512")),
            download_url: None,
            tags: all_tags,
            extra: Some(json!({ "api_credit": "Powered by Poly Haven" })),
        });
        if out.len() >= limit {
            break;
        }
    }
    out
}

pub fn search(query: &str, category: Option<&str>, limit: usize) -> AppResult<Vec<ExternalSearchItem>> {
    let (ph_type, out_cat) = match category.unwrap_or("model").to_ascii_lowercase().as_str() {
        "hdri" | "hdris" | "footage" => ("hdris", "footage"),
        "texture" | "textures" => ("textures", "footage"),
        _ => ("models", "model"),
    };
    let url = format!("https://api.polyhaven.com/assets?t={ph_type}");
    let cache_key = format!("polyhaven:assets:{ph_type}");
    let doc = if let Some(cached) = read_search_cache(&cache_key) {
        cached
    } else {
        let fetched = http_get_json(&url, ALLOWED_HOSTS)?;
        write_search_cache(&cache_key, &fetched);
        fetched
    };
    Ok(parse_polyhaven_catalog(&doc, query, out_cat, limit))
}

pub fn download(asset_id: &str, variant: Option<&str>, base_dir: &Path) -> AppResult<DownloadedAsset> {
    let res = variant.unwrap_or("1k").trim().to_ascii_lowercase();
    let files_url = format!("https://api.polyhaven.com/files/{asset_id}");
    let files_doc = http_get_json(&files_url, ALLOWED_HOSTS)?;

    // Support 3D models (`gltf`) or HDRIs (`hdri`)
    if let Some(gltf_node) = files_doc
        .pointer(&format!("/gltf/{res}/gltf"))
        .or_else(|| files_doc.pointer("/gltf/1k/gltf"))
        .or_else(|| files_doc.pointer("/gltf/2k/gltf"))
    {
        let main_url = gltf_node
            .get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::not_found(format!("URL .gltf ausente em Poly Haven '{asset_id}'.")))?;

        let bundle_dir = base_dir.join("models").join("polyhaven").join(format!("{asset_id}_{res}"));
        let main_fname = main_url.rsplit('/').next().unwrap_or("model.gltf");
        let dest_path = bundle_dir.join(main_fname);
        let sidecar_guess = bundle_dir.join(format!("{main_fname}.meta.json"));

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

        let main_bytes = http_get_bytes(main_url, ALLOWED_HOSTS, MAX_MODEL_ASSET_BYTES)?;
        let mut companions: Vec<PathBuf> = Vec::new();
        if let Some(include_map) = gltf_node.get("include").and_then(Value::as_object) {
            for (rel_key, inc_obj) in include_map {
                let rel_clean = safe_relative_path(rel_key)?;
                let Some(inc_url) = inc_obj.get("url").and_then(Value::as_str) else {
                    continue;
                };
                let inc_bytes = http_get_bytes(inc_url, ALLOWED_HOSTS, MAX_MODEL_ASSET_BYTES)?;
                let inc_dst = bundle_dir.join(&rel_clean);
                if let Some(p) = inc_dst.parent() {
                    fs::create_dir_all(p)?;
                }
                fs::write(&inc_dst, &inc_bytes)?;
                companions.push(inc_dst);
            }
        }

        let credit = AssetCreditRecord {
            provider: "polyhaven".to_string(),
            asset_id: asset_id.to_string(),
            title: asset_id.replace('_', " "),
            file_path: String::new(),
            license: "CC0-1.0".to_string(),
            commercial_ok: true,
            attribution_required: false,
            author: Some("Poly Haven".to_string()),
            author_url: Some("https://polyhaven.com".to_string()),
            source_url: Some(format!("https://polyhaven.com/a/{asset_id}")),
            api_credit: Some("Powered by Poly Haven".to_string()),
            downloaded_at_epoch_s: 0,
            sha256: String::new(),
            tags: vec!["3d".into(), "gltf".into(), "cc0".into(), "polyhaven".into()],
            description: Some(format!("Poly Haven 3D Model ({res} glTF)")),
        };
        let sidecar_path = write_asset_and_sidecar(&dest_path, &main_bytes, "gltf", credit.clone())?;
        let saved_credit = fs::read_to_string(&sidecar_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(credit);

        return Ok(DownloadedAsset {
            local_path: dest_path,
            sidecar_path,
            companions,
            credit: saved_credit,
            cache_hit: false,
        });
    }

    // Fallback: HDRI (.hdr)
    if let Some(hdr_url) = files_doc
        .pointer(&format!("/hdri/{res}/hdr/url"))
        .or_else(|| files_doc.pointer("/hdri/1k/hdr/url"))
        .and_then(Value::as_str)
    {
        let dest_dir = base_dir.join("footage").join("polyhaven");
        let fname = format!("{asset_id}_{res}.hdr");
        let dest_path = dest_dir.join(&fname);
        let bytes = http_get_bytes(hdr_url, ALLOWED_HOSTS, MAX_MODEL_ASSET_BYTES)?;
        let credit = AssetCreditRecord {
            provider: "polyhaven".to_string(),
            asset_id: asset_id.to_string(),
            title: asset_id.replace('_', " "),
            file_path: String::new(),
            license: "CC0-1.0".to_string(),
            commercial_ok: true,
            attribution_required: false,
            author: Some("Poly Haven".to_string()),
            author_url: Some("https://polyhaven.com".to_string()),
            source_url: Some(format!("https://polyhaven.com/a/{asset_id}")),
            api_credit: Some("Powered by Poly Haven".to_string()),
            downloaded_at_epoch_s: 0,
            sha256: String::new(),
            tags: vec!["hdri".into(), "cc0".into(), "polyhaven".into()],
            description: Some(format!("Poly Haven HDRI ({res})")),
        };
        let sidecar_path = write_asset_and_sidecar(&dest_path, &bytes, "hdr", credit.clone())?;
        let saved_credit = fs::read_to_string(&sidecar_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(credit);
        return Ok(DownloadedAsset {
            local_path: dest_path,
            sidecar_path,
            companions: Vec::new(),
            credit: saved_credit,
            cache_hit: false,
        });
    }

    Err(AppError::not_found(format!(
        "Nenhum arquivo glTF ou HDRI disponível para Poly Haven '{asset_id}' (variant='{res}')."
    )))
}
