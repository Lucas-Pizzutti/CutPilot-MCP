# Editing with Kdenlive-MCP v0.14.0

When the user requests a video edit or a Kdenlive project operation, use the `kdenlive` MCP server. Consult [client setup](docs/clients.md) if it is unavailable. Use the registered schemas and [tool reference](docs/TOOLS.md) for arguments. The [editing skill](skills/kdenlive/SKILL.md) covers specialized workflows.

## Establish the edit

- Follow a clear brief directly. For a vague request, ask only about unresolved choices such as pacing, framing, color, speech treatment, captions or delivery format.
- Preserve the source resolution, aspect ratio and frame rate by default. Avoid unrequested zooms, bars and heavy effects.
- Never overwrite original footage. Work on a copy of a manually edited project when possible. Keep source and output paths distinct.
- Call `kdenlive_check_environment` once at the start of the editing session. Check available encoders, MLT, FFmpeg and optional EffectCraft support before choosing tools.

## Build and inspect

1. Probe inputs with `kdenlive_probe_media` or `kdenlive_probe_batch`. For a simple cut without filters, consider `kdenlive_lossless_cut` and explain keyframe limitations.
2. Create a matching project with `kdenlive_auto_project_from_media`. Before changing an existing project, run `kdenlive_inspect_project`. Start with `summary_only=true` for a large timeline, then inspect the target tracks.
3. Use `kdenlive_detect_silence`, `kdenlive_detect_scenes` or `kdenlive_detect_beats` when the brief calls for analysis. Preserve A/V sync with `auto_link` or explicit `linked_tracks` on supported operations.
4. Group three or more compatible changes in `kdenlive_batch_edit` (supports `dry_run=true` and `expected_mtime_ms`). Check the resulting timeline with `kdenlive_open_timeline_ui` (MCP App) or `kdenlive_diff_project`. Use `kdenlive_list_snapshots`, `kdenlive_undo` and `kdenlive_redo` for recovery. Avoid undoing unrelated user work.
5. Discover assets with `kdenlive_list_assets` and `kdenlive_search_library`. Inspect effect parameters with `kdenlive_inspect_effect`. Use `kdenlive_normalize_audio` for loudness correction. Keep external providers opt-in and use `kdenlive_export_credits` for downloaded assets.

## Motion graphics

- Use `kdenlive://motion-catalog` or `kdenlive_inspect_effectcraft` to verify layer names before text overrides. For example, `callout_badge` uses `Label` and `Value`.
- Use `kdenlive_add_motion_graphic` for timeline placement. Start with `quality="draft"`, `resolution="half"` and `fit_mode="auto"`. Check preview frames and use ProRes 4444 for transparency. Update in place with `kdenlive_update_motion_graphic`.
- If the separate `effectcraft` server is available, use it to author complex compositions. Check `agent_folders` first. Stay within authorized roots and use `kdenlive_stage_asset` for permitted library assets. Validate with `render_frame`, save the composition and import it through `kdenlive`. Respect sandbox restrictions on scripts.
- For VFX round-trips (Roto SAM2, Content-Aware Fill, 2D/Face/3D tracking, Warp Stabilizer, audio-reactive graphics, `.aep` import, OTIO/EDL/FCPXML interchange) and ArtCraft/CraftSuite companion apps (PhotoCraft, SoundCraft, VectorCraft, AniCraft, LightCraft, DeckCraft), consult `kdenlive://craft-suite`, `kdenlive://color-and-audio-specs` and the modular skills in `skills/effectcraft-vfx/`, `skills/craftsuite-studio/`, `skills/audio-podcast-pro/` and `skills/social-vertical-pack/`.

## Review and deliver

- Check framing, cut points and titles with `kdenlive_render_preview` or `kdenlive_render_contact_sheet` and `return_image=true`.
- Before final export, check `kdenlive_list_motion_graphics` and promote approved drafts to `quality="best"` and `resolution="full"`. Restore original media if proxies were used.
- Run `kdenlive_validate_project` and resolve errors before `kdenlive_export_video`. Use `hw_accel="auto"` when appropriate. Probe the result and report the project and output paths, validation warnings and any unverified steps.
