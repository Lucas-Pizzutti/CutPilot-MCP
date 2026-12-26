//! Transporte autenticado separado dos downloads públicos. Sem redirects,
// arquivos curlrc, chaves em argv, mensagens de erro ou cache.
use super::*;
use std::{
    io::Write,
    process::{Command, Stdio},
};

fn request(url: &str, header: Option<&str>, max: u64) -> AppResult<Vec<u8>> {
    let mut config = format!("url = \"{url}\"\n");
    if let Some(h) = header {
        config.push_str(&format!("header = \"Authorization: {h}\"\n"))
    }
    let mut child = Command::new(if cfg!(windows) { "curl.exe" } else { "curl" })
        .args([
            "-q",
            "--globoff",
            "--silent",
            "--fail",
            "--proto",
            "=https",
            "--connect-timeout",
            "10",
            "--max-time",
            "90",
            "--max-filesize",
            &max.to_string(),
            "--user-agent",
            USER_AGENT,
            "--config",
            "-",
            "--write-out",
            "%{http_code}",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    child.stdin.take().unwrap().write_all(config.as_bytes())?;
    let out = child.wait_with_output()?;
    let mut bytes = out.stdout;
    if !out.status.success() || !bytes.ends_with(b"200") || bytes.len() as u64 > max + 3 {
        return Err(AppError::process(
            "Falha HTTP no provedor. Confira chave, cota e tamanho do arquivo.",
        ));
    }
    bytes.truncate(bytes.len() - 3);
    Ok(bytes)
}
fn api(provider: &str, url: &str, key: &str) -> AppResult<Value> {
    if let Some(doc) = read_search_cache(url) {
        return Ok(doc);
    }
    let bytes = match provider {
        "pexels" => request(url, Some(key), MAX_SMALL_ASSET_BYTES)?,
        "pixabay" => request(
            &format!("{url}&key={}", url_encode_component(key)),
            None,
            MAX_SMALL_ASSET_BYTES,
        )?,
        "freesound" => request(url, Some(&format!("Token {key}")), MAX_SMALL_ASSET_BYTES)?,
        _ => return Err(AppError::invalid_arg("provider")),
    };
    let doc = serde_json::from_slice(&bytes)
        .map_err(|_| AppError::process("JSON inválido do provedor"))?;
    if !String::from_utf8_lossy(&bytes).contains(key) {
        write_search_cache(url, &doc)
    }
    Ok(doc)
}
pub(super) fn search(
    provider: &str,
    category: Option<&str>,
    query: &str,
    id: Option<&str>,
    limit: usize,
) -> AppResult<Vec<ExternalSearchItem>> {
    let env = format!("{}_API_KEY", provider.to_ascii_uppercase());
    let key = std::env::var(&env)
        .ok()
        .filter(|k| {
            !k.is_empty()
                && k.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._=".contains(&b))
        })
        .ok_or_else(|| AppError::invalid_arg(format!("Configure {env}")))?;
    let q = url_encode_component(query);
    let cat = category.unwrap_or("").to_ascii_lowercase();
    let photo = matches!(cat.as_str(), "photo" | "photos" | "image" | "images");
    let audio = matches!(cat.as_str(), "sfx" | "audio" | "music");
    let local = provider == "pixabay" && audio;
    let (url, field) = match provider {
        "pexels" => {
            let root = if photo {
                "https://api.pexels.com/v1"
            } else {
                "https://api.pexels.com/v1/videos"
            };
            let field = if photo { "photos" } else { "videos" };
            (
                if let Some(id) = id {
                    format!("{root}/{field}/{id}")
                } else {
                    format!("{root}/search?query={q}&per_page={limit}")
                },
                field,
            )
        }
        "pixabay" => {
            let args = id.map_or_else(
                || format!("q={q}&per_page={}", limit.max(3)),
                |v| format!("id={v}"),
            );
            (format!("https://pixabay.com/api/videos/?{args}"), "hits")
        }
        "freesound" => {
            let fields = "fields=id,name,username,url,license,previews,tags";
            (
                if let Some(id) = id {
                    format!("https://freesound.org/apiv2/sounds/{id}/?{fields}")
                } else {
                    format!("https://freesound.org/apiv2/search/?query={q}&page_size={limit}&{fields}")
                },
                "results",
            )
        }
        _ => return Err(AppError::invalid_arg("provider")),
    };
    let doc = if local {
        let file=std::env::var_os("PIXABAY_AUDIO_CATALOG").ok_or_else(||AppError::missing_tool("A API pública do Pixabay não lista SFX. Configure PIXABAY_AUDIO_CATALOG com o catálogo JSON local ou use Freesound."))?;
        serde_json::from_slice(&fs::read(file)?)?
    } else {
        api(provider, &url, &key)?
    };
    let rows = if id.is_some() && provider != "pixabay" {
        std::slice::from_ref(&doc)
    } else {
        doc[field]
            .as_array()
            .ok_or_else(|| AppError::process("Resposta inválida do provedor"))?
            .as_slice()
    };
    let mut out = vec![];
    for row in rows {
        let Some(item) = (match provider {
            "pexels" => pexels::parse(row, photo),
            "pixabay" => pixabay::parse(row, audio),
            _ => freesound::parse(row),
        }) else {
            continue;
        };
        if item.extension(provider).is_none()
            || id.is_some_and(|v| v != item.id)
            || local && !item.title.to_lowercase().contains(&query.to_lowercase())
        {
            continue;
        }
        let preview = provider == "freesound";
        out.push(ExternalSearchItem {
            provider: provider.into(),
            asset_id: item.id,
            title: item.title,
            category: if item.kind == "sfx" { "sfx" } else { "footage" }.into(),
            commercial_ok: is_commercial_safe_license(&item.license),
            attribution_required: preview && license_requires_attribution(&item.license),
            license: item.license,
            author: item.author,
            author_url: None,
            source_url: item.page,
            preview_url: item.preview,
            download_url: Some(item.url),
            tags: item.tags,
            extra: Some(json!({"kind":item.kind,"preview_only":preview})),
        });
    }
    Ok(out)
}
pub(super) fn download(
    provider: &str,
    id: &str,
    category: Option<&str>,
    base: &Path,
    allow_nc: bool,
) -> AppResult<DownloadedAsset> {
    if id.parse::<u64>().is_err() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AppError::invalid_arg("asset_id numérico obrigatório"));
    }
    let item = search(provider, category, "", Some(id), 1)?
        .into_iter()
        .next()
        .ok_or_else(|| AppError::not_found("Mídia indisponível ou URL bloqueada"))?;
    if !item.commercial_ok && !allow_nc {
        return Err(AppError::invalid_arg("Licença não comercial"));
    }
    let url = item.download_url.as_deref().unwrap();
    let ext = url
        .split(['?', '#'])
        .next()
        .unwrap()
        .rsplit_once('.')
        .unwrap()
        .1
        .to_ascii_lowercase();
    let dest = base
        .join(&item.category)
        .join(provider)
        .join(format!("{id}.{ext}"));
    let sidecar = dest.with_extension(format!("{ext}.meta.json"));
    if dest.is_symlink() || sidecar.is_symlink() {
        return Err(AppError::invalid_arg("Link simbólico"));
    }
    let max = match ext.as_str() {
        "mp4" => MAX_VIDEO_ASSET_BYTES,
        "jpg" | "jpeg" | "png" => MAX_SMALL_ASSET_BYTES,
        _ => MAX_AUDIO_ASSET_BYTES,
    };
    if fs::metadata(&dest).is_ok_and(|m| m.len() <= max) && sidecar.is_file() {
        if let Ok(credit) = serde_json::from_slice::<AssetCreditRecord>(&fs::read(&sidecar)?) {
            let bytes = fs::read(&dest)?;
            if credit.provider == provider
                && credit.asset_id == id
                && credit.license == item.license
                && credit.sha256 == compute_sha256_hex(&bytes)
                && validate_downloaded_bytes(&ext, &bytes).is_ok()
            {
                return Ok(DownloadedAsset {
                    local_path: dest,
                    sidecar_path: sidecar,
                    credit,
                    companions: vec![],
                    cache_hit: true,
                });
            }
        }
    }
    let bytes = request(url, None, max)?;
    let credit = AssetCreditRecord {
        provider: provider.into(),
        asset_id: id.into(),
        file_path: String::new(),
        title: item.title,
        license: item.license,
        commercial_ok: item.commercial_ok,
        attribution_required: item.attribution_required,
        author: item.author,
        author_url: item.author_url,
        source_url: item.source_url,
        api_credit: Some(
            match provider {
                "pexels" => "Powered by Pexels",
                "pixabay" => "Pixabay",
                _ => "Freesound (preview)",
            }
            .into(),
        ),
        tags: item.tags,
        downloaded_at_epoch_s: 0,
        sha256: String::new(),
        description: None,
    };
    let sidecar = write_asset_and_sidecar(&dest, &bytes, &ext, credit)?;
    let credit = serde_json::from_slice(&fs::read(&sidecar)?)?;
    Ok(DownloadedAsset {
        local_path: dest,
        sidecar_path: sidecar,
        credit,
        companions: vec![],
        cache_hit: false,
    })
}
