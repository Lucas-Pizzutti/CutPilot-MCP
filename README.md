# Kdenlive Plugin — Motor Nativo em Rust (`kdenlive-mcp.exe` v0.3.0)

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
- `skills/kdenlive/SKILL.md`: fluxo de trabalho recomendado para o agente.

## 44 ferramentas disponíveis

- **Ambiente e presets:** `kdenlive_check_environment`, `kdenlive_list_presets`
- **Projeto e estrutura:** `kdenlive_create_project` (suporta `match_media`), `kdenlive_auto_project_from_media`, `kdenlive_inspect_project`, `kdenlive_add_track`, `kdenlive_add_marker`
- **Mídia e análise:** `kdenlive_probe_media`, `kdenlive_probe_batch`, `kdenlive_import_media`, `kdenlive_detect_silence`, `kdenlive_detect_scenes`, `kdenlive_analyze_audio` (LUFS EBU R128 + ganho seguro), `kdenlive_detect_beats` (RMS 50 ms), `kdenlive_generate_proxy`
- **Edição de timeline:** `kdenlive_add_clip`, `kdenlive_trim_clip`, `kdenlive_split_clip`, `kdenlive_move_clip`, `kdenlive_remove_clip`, `kdenlive_add_gap`, `kdenlive_auto_cut_silence`
- **Biblioteca de efeitos e assets:** `kdenlive_list_effects`, `kdenlive_inspect_effect`, `kdenlive_list_assets`, `kdenlive_apply_effect_preset`, `kdenlive_apply_lut`, `kdenlive_add_overlay`, `kdenlive_add_sfx`
- **Texto, movimento, efeitos e ritmo:** `kdenlive_add_title`, `kdenlive_import_subtitles`, `kdenlive_add_filter`, `kdenlive_remove_filter`, `kdenlive_add_keyframes`, `kdenlive_apply_ken_burns`, `kdenlive_add_speed`, `kdenlive_add_transition` (suporta `luma_name`)
- **Operações rápidas FFmpeg e saída:** `kdenlive_lossless_cut`, `kdenlive_extract_audio`, `kdenlive_render_preview` (frame exato via wrapper XML), `kdenlive_render_contact_sheet` (mosaico da timeline editada), `kdenlive_generate_filmstrip`, `kdenlive_export_video` (Intel QSV / NVENC / AMF com fallback CPU), `kdenlive_open_in_app`

## Regra padrão de enquadramento

Todos os projetos e presets preservam automaticamente **resolução, aspect ratio e FPS originais** da mídia e **não adicionam bordas pretas/letterbox** (`frei0r.letterb0xed`, `crop`/`pad` com barras), salvo pedido explícito do usuário.

## Correções incluídas na v0.3.0

- Projetos gerados usam `producer="main_tractor"` e índices inteiros de frame (corrige renderização preta e truncamento de 3 frames no `melt 7.43.0` sob locale `pt_BR` no Windows).
- `kdenlive_render_preview` agora usa wrapper XML com `in=frame out=frame`, renderizando exatamente o frame pedido.
- `LC_ALL=C` é aplicado em todas as chamadas ao `melt`/`ffmpeg`.
