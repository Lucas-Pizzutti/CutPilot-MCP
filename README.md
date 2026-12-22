# Kdenlive Plugin — Motor Nativo em Rust (`kdenlive-mcp.exe` v0.4.0)

Plugin global para o Antigravity criar, editar, analisar, pré-visualizar e exportar projetos **Kdenlive** (`.kdenlive` / MLT XML) usando um **binário nativo em Rust** (zero dependência de Python em tempo de execução).

## Requisitos

- **Binário MCP:** compilado em `bin/kdenlive-mcp.exe` (Windows x86_64 MSVC).
- **Kdenlive** (inclui `melt.exe`, `ffmpeg.exe` e `ffprobe.exe` na pasta `bin/`):
  ```powershell
  winget install KDE.Kdenlive
  ```

## Estrutura

- `bin/kdenlive-mcp.exe`: executável release em Rust (`opt-level = 3`, `lto = "thin"`, `strip = true`).
- `server-rs/`: código-fonte completo (`main.rs`, `effects.rs`, `env.rs`, `timecode.rs`, `mlt.rs`, `media.rs`, `tools.rs`, `error.rs`).
- `assets/`: biblioteca local reutilizável de efeitos (sem bordas pretas):
  - `presets.json`: 16 presets curados de cor, VFX e áudio.
  - `luts/`: 6 LUTs 3D `.cube` (33×33×33).
  - `lumas/`: 5 máscaras `.pgm` para transições wipe/iris.
  - `overlays/`: 3 overlays prontos em fundo preto para blend `Screen`/`Plus`.
  - `sfx/`: 5 efeitos sonoros 48 kHz estéreo (boom, whoosh, chime, riser, pad).
- `mcp_config.json`: aponta diretamente para `bin/kdenlive-mcp.exe`.
- `skills/kdenlive/SKILL.md`: fluxo de trabalho recomendado (inclui perguntas objetivas quando `/kdenlive` for chamado com pouco contexto).

## 46 ferramentas disponíveis

- **Ambiente e presets:** `kdenlive_check_environment`, `kdenlive_list_presets`
- **Projeto e estrutura:** `kdenlive_create_project` (suporta `match_media`), `kdenlive_auto_project_from_media`, `kdenlive_inspect_project` (inclui `filter_details`), `kdenlive_add_track`, `kdenlive_add_marker`
- **Mídia e análise:** `kdenlive_probe_media`, `kdenlive_probe_batch`, `kdenlive_import_media`, `kdenlive_detect_silence`, `kdenlive_detect_scenes`, `kdenlive_analyze_audio` (LUFS EBU R128 + ganho seguro), `kdenlive_normalize_audio` (1-chamada!), `kdenlive_detect_beats` (RMS 50 ms), `kdenlive_generate_proxy`
- **Edição de timeline:** `kdenlive_add_clip`, `kdenlive_trim_clip`, `kdenlive_split_clip`, `kdenlive_move_clip`, `kdenlive_remove_clip`, `kdenlive_add_gap`, `kdenlive_auto_cut_silence`
- **Biblioteca de efeitos e assets:** `kdenlive_list_effects`, `kdenlive_inspect_effect`, `kdenlive_list_assets`, `kdenlive_apply_effect_preset`, `kdenlive_apply_lut`, `kdenlive_add_overlay` (`clamp_to_video=true`), `kdenlive_add_sfx` (`clamp_to_video=true`)
- **Texto, movimento, efeitos e ritmo:** `kdenlive_add_title`, `kdenlive_import_subtitles`, `kdenlive_add_filter`, `kdenlive_remove_filter`, `kdenlive_add_keyframes`, `kdenlive_apply_ken_burns`, `kdenlive_add_speed`, `kdenlive_add_transition` (suporta `luma_name`), `kdenlive_add_cross_transition` (A/B dissolve/wipe/iris em 1 chamada!)
- **Operações rápidas FFmpeg e saída:** `kdenlive_lossless_cut`, `kdenlive_extract_audio`, `kdenlive_render_preview` (frame exato), `kdenlive_render_contact_sheet` (paralelo até 4 workers), `kdenlive_generate_filmstrip`, `kdenlive_export_video` (Intel QSV / NVENC / AMF com fallback CPU), `kdenlive_open_in_app`

## Novidades na v0.4.0 (baseadas no benchmark 60 fps)

- **`kdenlive_render_contact_sheet` paralelo** (até 4 workers `melt` simultâneos via `std::thread::scope`).
- **`kdenlive_normalize_audio`**: analisa via EBU R128 e aplica ganho seguro em 1 chamada (evita clipping e erros de `avfilter.loudnorm`).
- **`kdenlive_add_cross_transition`**: cria transição real A/B (`luma` dissolve/wipe/iris ou `qtblend`) com sobreposição automática entre `V1` e `V2`.
- **`clamp_to_video=true` também em `kdenlive_add_overlay`** (além de `kdenlive_add_sfx`), evitando frames vazios/quadriculados após `V1`.
- **`filter_details`** em `kdenlive_inspect_project` (expõe `id`, `service`, `in`, `out` de cada filtro).
- **Perguntas objetivas em pedidos ambíguos:** instrução explícita em `SKILL.md` e no `instructions` oficial do handshake `initialize`.
- **`real_time=-1` e `threads=0`** adicionados em `kdenlive_export_video`.
