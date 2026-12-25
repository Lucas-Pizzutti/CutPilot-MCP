use crate::library::config::{index_cache_dir, sanitize_library_id};
use crate::library::local::{AssetCategory, AssetEntry};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedLibraryIndex {
    pub version: u32,
    pub library_id: String,
    pub root_path: String,
    pub scanned_at_ms: u64,
    pub entries: Vec<AssetEntry>,
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn cache_file_for(library_id: &str) -> PathBuf {
    index_cache_dir().join(format!("{}.index.v1.json", sanitize_library_id(library_id)))
}

pub fn load_cached_index(library_id: &str, expected_root: &str) -> HashMap<String, AssetEntry> {
    let path = cache_file_for(library_id);
    if !path.is_file() {
        return HashMap::new();
    }
    let Ok(raw) = fs::read_to_string(&path) else {
        return HashMap::new();
    };
    let Ok(parsed) = serde_json::from_str::<CachedLibraryIndex>(&raw) else {
        return HashMap::new();
    };
    if parsed.version != 1 || parsed.root_path != expected_root {
        return HashMap::new();
    }
    parsed
        .entries
        .into_iter()
        .map(|e| (e.path.clone(), e))
        .collect()
}

pub fn save_cached_index(library_id: &str, root_path: &str, entries: &[AssetEntry]) {
    let path = cache_file_for(library_id);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let doc = CachedLibraryIndex {
        version: 1,
        library_id: library_id.to_string(),
        root_path: root_path.to_string(),
        scanned_at_ms: now_ms(),
        entries: entries.to_vec(),
    };
    if let Ok(json_text) = serde_json::to_string(&doc) {
        let _ = fs::write(&path, json_text);
    }
}

pub fn delete_cached_index(library_id: &str) {
    let _ = fs::remove_file(cache_file_for(library_id));
}

#[derive(Debug, Clone, Default)]
pub struct SearchQuery {
    pub query: Option<String>,
    pub category: Option<AssetCategory>,
    pub library: Option<String>,
    pub tags: Vec<String>,
    pub ext: Option<String>,
    pub aspect_ratio: Option<String>,
    pub limit: usize,
    pub offset: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchResult {
    pub total_matches: usize,
    pub returned: usize,
    pub offset: usize,
    pub limit: usize,
    pub items: Vec<AssetEntry>,
}

pub fn search_entries(
    entries: &[AssetEntry],
    priorities: &HashMap<String, i32>,
    q: &SearchQuery,
) -> SearchResult {
    let query_lower = q
        .query
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let query_tokens: Vec<&str> = query_lower
        .as_deref()
        .map(|s| s.split_whitespace().collect())
        .unwrap_or_default();
    let req_tags: Vec<String> = q
        .tags
        .iter()
        .map(|t| t.trim().to_ascii_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    let req_ext = q
        .ext
        .as_deref()
        .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let req_ar = q
        .aspect_ratio
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let req_lib = q
        .library
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    let mut scored: Vec<(i64, &AssetEntry)> = Vec::new();
    for entry in entries {
        if let Some(cat) = q.category {
            if entry.category != cat {
                continue;
            }
        }
        if let Some(ref lib) = req_lib {
            if entry.library_id.to_ascii_lowercase() != *lib {
                continue;
            }
        }
        if let Some(ref ext) = req_ext {
            if entry.ext != *ext {
                continue;
            }
        }
        if let Some(ref ar) = req_ar {
            let ok = entry
                .aspect_ratios
                .iter()
                .any(|a| a.to_ascii_lowercase() == *ar);
            if !ok {
                continue;
            }
        }
        if !req_tags.is_empty() {
            let all_match = req_tags
                .iter()
                .all(|rt| entry.tags.iter().any(|et| et.contains(rt.as_str())));
            if !all_match {
                continue;
            }
        }

        let mut score: i64 = *priorities.get(&entry.library_id).unwrap_or(&0) as i64;
        if let Some(ref ql) = query_lower {
            let name_l = entry.name.to_ascii_lowercase();
            let file_l = entry.file.to_ascii_lowercase();
            let rel_l = entry.rel_path.to_ascii_lowercase();
            let ref_l = entry.asset_ref.to_ascii_lowercase();
            let desc_l = entry
                .description
                .as_deref()
                .unwrap_or("")
                .to_ascii_lowercase();

            let mut matched = false;
            if ref_l == *ql || name_l == *ql || file_l == *ql {
                score += 1000;
                matched = true;
            } else if name_l.starts_with(ql.as_str()) {
                score += 600;
                matched = true;
            } else if entry.tags.iter().any(|t| t == ql) {
                score += 450;
                matched = true;
            } else if name_l.contains(ql.as_str()) || rel_l.contains(ql.as_str()) {
                score += 300;
                matched = true;
            } else if desc_l.contains(ql.as_str()) {
                score += 180;
                matched = true;
            } else if !query_tokens.is_empty() {
                let all_tok = query_tokens.iter().all(|tok| {
                    name_l.contains(tok)
                        || rel_l.contains(tok)
                        || desc_l.contains(tok)
                        || entry.tags.iter().any(|t| t.contains(tok))
                });
                if all_tok {
                    score += 220;
                    matched = true;
                }
            }
            if !matched {
                continue;
            }
        }

        scored.push((score, entry));
    }

    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.name.cmp(&b.1.name))
            .then_with(|| a.1.asset_ref.cmp(&b.1.asset_ref))
    });

    let total_matches = scored.len();
    let limit = if q.limit == 0 { 50 } else { q.limit.min(500) };
    let items: Vec<AssetEntry> = scored
        .into_iter()
        .skip(q.offset)
        .take(limit)
        .map(|(_, e)| e.clone())
        .collect();
    let returned = items.len();

    SearchResult {
        total_matches,
        returned,
        offset: q.offset,
        limit,
        items,
    }
}
