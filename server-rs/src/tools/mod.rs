use crate::effectcraft::{inspect_effectcraft_op, render_effectcraft_op};
use crate::effectcraft_lifecycle::{
    clean_motion_cache_op, create_effectcraft_template_op, list_motion_graphics_op,
};
use crate::effects::{inspect_effect, list_assets};
use crate::env::list_presets_json;
use crate::error::{AppError, AppResult};
use crate::media::{open_in_app, probe_media};
use crate::mlt::MltProject;
use crate::phase2::{
    add_fade_op, duck_audio_op, transform_clip_op, update_title_op, validate_project_op,
};
use crate::phase3_features::{
    add_chroma_key_op, add_styled_subtitles_op, export_chapters_op, list_snapshots_op, redo_op,
    swap_proxy_op, undo_op,
};
use serde_json::Value;

mod args;
mod clips;
mod filters;
mod media;
mod motion;
mod project;
mod schemas;
#[cfg(test)]
mod tests;
mod titles;
mod tracks;
mod transitions;

pub(crate) use args::*;
pub(crate) use clips::{append_clip_entry, import_media_internal};
pub(crate) use filters::{parse_blend_mode, push_filter_to_target, push_filter_to_target_frames};
pub use project::select_video_fps;
pub use schemas::{filter_tools, list_tools, ToolsetFilter};

/// Single source of truth for operations allowed inside an atomic batch.
type ProjectOp = fn(&mut MltProject, &Value) -> AppResult<Value>;

fn project_op(name: &str) -> Option<ProjectOp> {
    if let Some(op) = crate::nle_pro::project_op(name)
        .or_else(|| crate::craftsuite::project_op(name))
        .or_else(|| crate::effectcraft_vfx::project_op(name))
        .or_else(|| crate::wave4::project_op(name))
        .or_else(|| crate::wave5::project_op(name))
        .or_else(|| crate::phase4_utils::project_op(name))
    {
        return Some(op);
    }
    Some(match name {
        "kdenlive_add_track" => tracks::add_track,
        "kdenlive_remove_track" => tracks::remove_track,
        "kdenlive_set_track_state" => tracks::set_track_state,
        "kdenlive_add_marker" => tracks::add_marker,
        "kdenlive_remove_marker" => tracks::remove_marker,
        "kdenlive_import_media" => clips::import_media,
        "kdenlive_add_clip" => clips::add_clip,
        "kdenlive_trim_clip" => clips::trim_clip,
        "kdenlive_split_clip" => clips::split_clip,
        "kdenlive_move_clip" => clips::move_clip,
        "kdenlive_remove_clip" => clips::remove_clip,
        "kdenlive_add_gap" => clips::add_gap,
        "kdenlive_auto_cut_silence" => clips::auto_cut_silence,
        "kdenlive_add_title" => titles::add_title,
        "kdenlive_update_title" => update_title_op,
        "kdenlive_import_subtitles" => titles::import_subtitles,
        "kdenlive_add_filter" => filters::add_filter,
        "kdenlive_update_filter" => filters::update_filter,
        "kdenlive_remove_filter" => filters::remove_filter,
        "kdenlive_apply_effect_preset" => filters::apply_effect_preset,
        "kdenlive_apply_lut" => filters::apply_lut,
        "kdenlive_add_overlay" => filters::add_overlay,
        "kdenlive_add_sfx" => filters::add_sfx,
        "kdenlive_add_keyframes" => filters::add_keyframes,
        "kdenlive_apply_ken_burns" => filters::apply_ken_burns,
        "kdenlive_add_fade" => add_fade_op,
        "kdenlive_transform_clip" => transform_clip_op,
        "kdenlive_duck_audio" => duck_audio_op,
        "kdenlive_add_chroma_key" => add_chroma_key_op,
        "kdenlive_add_styled_subtitles" => add_styled_subtitles_op,
        "kdenlive_swap_proxy" => swap_proxy_op,
        "kdenlive_add_speed" => filters::add_speed,
        "kdenlive_add_transition" => transitions::add_transition,
        "kdenlive_remove_transition" => transitions::remove_transition,
        "kdenlive_normalize_audio" => filters::normalize_audio,
        "kdenlive_add_cross_transition" => transitions::add_cross_transition,
        "kdenlive_add_motion_graphic" => motion::add_motion_graphic,
        "kdenlive_update_motion_graphic" => motion::update_motion_graphic,
        "kdenlive_add_stinger_transition" => motion::add_stinger_transition,
        "kdenlive_sync_motion_graphics" => motion::sync_motion_graphics,
        _ => return None,
    })
}

pub fn dispatch(name: &str, args: &Value) -> AppResult<Value> {
    if let Some(res) = crate::wave5::dispatch(name, args).or_else(||crate::wave6::dispatch(name,args)) {
        return res;
    }

    if let Some(operation) = project_op(name) {
        let mut proj = MltProject::load(req_str(args, "project_path")?)?;
        let res = operation(&mut proj, args)?;
        if name != "kdenlive_add_styled_subtitles" || !opt_bool(args,"soft_sub_track",false) {
            proj.save()?;
        }
        return Ok(res);
    }

    if let Some(res) = crate::nle_pro::dispatch(name, args)
        .or_else(|| crate::craftsuite::dispatch(name, args))
        .or_else(|| crate::effectcraft_vfx::dispatch(name, args))
        .or_else(|| crate::wave4::dispatch(name, args))
        .or_else(|| crate::phase4_utils::dispatch(name, args))
        .or_else(|| crate::mcp_app::dispatch(name, args))
    {
        return res;
    }

    match name {
        "kdenlive_check_environment" => project::check_environment(args),
        "kdenlive_list_presets" => Ok(list_presets_json()),
        "kdenlive_create_project" => project::create_project(args),
        "kdenlive_auto_project_from_media" => project::auto_project_from_media(args),
        "kdenlive_inspect_project" => project::inspect_project(args),
        "kdenlive_validate_project" => validate_project_op(args),
        "kdenlive_undo" => undo_op(args),
        "kdenlive_redo" => redo_op(args),
        "kdenlive_list_snapshots" => list_snapshots_op(args),
        "kdenlive_export_chapters" => export_chapters_op(args),
        "kdenlive_batch_edit" => project::batch_edit(args),
        "kdenlive_probe_media" => probe_media(req_str(args, "media_path")?),
        "kdenlive_probe_batch" => media::probe_batch(args),
        "kdenlive_detect_silence" => media::detect_silence(args),
        "kdenlive_detect_scenes" => media::detect_scenes(args),
        "kdenlive_generate_proxy" => media::generate_proxy(args),
        "kdenlive_list_effects" => media::list_effects(args),
        "kdenlive_inspect_effect" => inspect_effect(req_str(args, "mlt_service")?),
        "kdenlive_list_assets" => list_assets(opt_str(args, "assets_dir")),
        "kdenlive_lossless_cut" => media::lossless_cut(args),
        "kdenlive_stabilize_video" => media::stabilize_video(args),
        "kdenlive_extract_audio" => media::extract_audio(args),
        "kdenlive_render_preview" => media::render_preview(args),
        "kdenlive_generate_filmstrip" => media::generate_filmstrip(args),
        "kdenlive_export_video" => media::export_video(args),
        "kdenlive_open_in_app" => open_in_app(req_str(args, "project_path")?),
        "kdenlive_analyze_audio" => media::analyze_audio(args),
        "kdenlive_detect_beats" => media::detect_beats(args),
        "kdenlive_render_contact_sheet" => media::render_contact_sheet(args),
        "kdenlive_inspect_effectcraft" => inspect_effectcraft_op(args),
        "kdenlive_render_effectcraft" => render_effectcraft_op(args),
        "kdenlive_list_motion_graphics" => list_motion_graphics_op(args),
        "kdenlive_clean_motion_cache" => clean_motion_cache_op(args),
        "kdenlive_create_effectcraft_template" => create_effectcraft_template_op(args),
        "kdenlive_add_library" => crate::library::tool_add_library(args),
        "kdenlive_remove_library" => crate::library::tool_remove_library(args),
        "kdenlive_list_libraries" => crate::library::tool_list_libraries(args),
        "kdenlive_search_library" => crate::library::tool_search_library(args),
        "kdenlive_sync_library" => crate::library::tool_sync_library(args),
        "kdenlive_stage_asset" => crate::library::tool_stage_asset(args),
        "kdenlive_fetch_asset" => crate::library::providers::tool_fetch_asset(args),
        "kdenlive_export_credits" => crate::library::providers::tool_export_credits(args),

        other => Err(AppError::invalid_arg(format!(
            "Ferramenta desconhecida: {other}"
        ))),
    }
}
