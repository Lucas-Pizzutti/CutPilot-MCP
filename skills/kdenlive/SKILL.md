---
name: kdenlive
description: Cria, edita, analisa, pré-visualiza e exporta projetos de vídeo do Kdenlive (.kdenlive / MLT XML) usando o servidor MCP nativo em Rust (kdenlive-mcp.exe). Ative sempre que o usuário pedir para editar vídeos no Kdenlive, montar timelines, cortar clipes, remover silêncios, detectar cenas/batidas, aplicar LUTs/presets/efeitos/overlays/SFX/keyframes/Ken Burns, importar legendas SRT, fazer corte lossless ou exportar com aceleração de GPU.
---

# Kdenlive Workflow Skill (Rust MCP v0.3.0 — 44 ferramentas)

Use as ferramentas do servidor MCP `kdenlive` (executável nativo em Rust `kdenlive-mcp.exe`) para manipular projetos `.kdenlive` (MLT XML), descobrir e aplicar efeitos/LUTs/overlays/SFX da biblioteca `assets/`, analisar mídia em paralelo e executar operações rápidas com `ffmpeg`/`melt`.

## Fluxo recomendado

1. **Verificar ambiente, hardware e biblioteca**:
   - Na primeira operação da sessão, chame `kdenlive_check_environment` para verificar `kdenlive`, `melt`, `ffmpeg`, `ffprobe`, GPUs detectadas e encoders de hardware (`h264_qsv`, `h264_nvenc`, `h264_amf`).
   - Se o Kdenlive não estiver instalado, informe: `winget install KDE.Kdenlive`.
   - Use `kdenlive_list_presets` para presets de projeto/exportação, `kdenlive_list_assets` para LUTs `.cube`, presets de efeitos (`presets.json`), overlays, máscaras luma e SFX prontos, e `kdenlive_list_effects` / `kdenlive_inspect_effect` para pesquisar os 625+ filtros instalados no `melt`.

2. **Criar ou inspecionar projeto**:
   - **Regra padrão de resolução e enquadramento:** prefira `kdenlive_auto_project_from_media` (ou `kdenlive_create_project` com `match_media`) para copiar exatamente resolução, proporção (*aspect ratio*) e FPS do vídeo original, **a menos que o usuário peça explicitamente outro formato/resolução** (ex.: Reels `9:16`, 4K).
   - Projeto existente: sempre chame `kdenlive_inspect_project` **antes** de editar para conhecer os IDs reais, faixas, `tractor_track_order`, mídias faltando e marcadores.
   - Use `kdenlive_add_track` para adicionar novas faixas e `kdenlive_add_marker` para capítulos/guias.

3. **Inspecionar mídia e analisar rápido**:
   - Um arquivo: `kdenlive_probe_media`. Vários arquivos em paralelo: `kdenlive_probe_batch`.
   - Áudio e ritmo: `kdenlive_analyze_audio` (LUFS EBU R128 + pico + ganho seguro recomendado sem clipping) e `kdenlive_detect_beats` (picos rítmicos em 50 ms para sincronizar cortes, flashes e SFX).
   - Cortes automáticos: `kdenlive_detect_scenes` e `kdenlive_detect_silence`.
   - Corte simples sem efeitos/reencode: `kdenlive_lossless_cut` (`ffmpeg -c copy`).
   - Transcrição (Whisper): `kdenlive_extract_audio` (`format="wav"`, `sample_rate=16000`, `mono=true`).
   - Vídeos pesados (4K): `kdenlive_generate_proxy` antes da edição.

4. **Montar, estilizar e refinar a timeline**:
   - Cortes e organização: `kdenlive_auto_cut_silence`, `kdenlive_import_media`, `kdenlive_add_clip`, `kdenlive_trim_clip`, `kdenlive_split_clip`, `kdenlive_move_clip`, `kdenlive_remove_clip`, `kdenlive_add_gap`.
   - Legendas/Textos: `kdenlive_add_title` ou `kdenlive_import_subtitles` (`.srt` nativo em Rust).
   - Velocidade: `kdenlive_add_speed` (`timewarp`).
   - Efeitos, LUTs, movimento e transições:
     - Presets prontos (sem barras pretas): `kdenlive_apply_effect_preset` (com `intensity`).
     - LUTs 3D `.cube`/`.3dl`: `kdenlive_apply_lut`.
     - Câmera/Zoom sem bordas pretas: `kdenlive_apply_ken_burns` (`push_in`, `pull_out`, `pan_left`, `pan_right`, `hero_focus_right`, `hero_focus_left` ou custom).
     - Animações exatas por frame: `kdenlive_add_keyframes`.
     - Filtros individuais e limpeza: `kdenlive_add_filter` e `kdenlive_remove_filter`.
     - Overlays (Screen/Plus/Overlay): `kdenlive_add_overlay`.
     - Efeitos sonoros com fade: `kdenlive_add_sfx`.
     - Transições (incluindo máscaras luma de `assets/lumas/`): `kdenlive_add_transition` (`luma_name`).

5. **Validar e exportar**:
   - Prévia visual rápida: `kdenlive_render_preview` (frame exato da timeline via `melt`), `kdenlive_render_contact_sheet` (mosaico da timeline já editada com efeitos/zooms/overlays) ou `kdenlive_generate_filmstrip` (mosaico de vídeo bruto).
   - Exportação final: `kdenlive_export_video` com `hw_accel="auto"` (aproveita Intel QSV / NVENC / AMF com fallback automático para CPU).
   - Ajuste fino manual: `kdenlive_open_in_app`.

## Boas práticas

- **Preserve a resolução e a proporção originais (sem bordas pretas):** nunca altere resolução, proporção (*aspect ratio*) ou FPS do vídeo original, e **nunca adicione barras pretas / letterbox / pillarbox** (como `frei0r.letterb0xed`, `crop`/`pad` com barras), **a menos que o usuário solicite explicitamente**.
- **Prefira `volume` calculado via `kdenlive_analyze_audio`** em vez de `avfilter.loudnorm` (que pode gerar erro de *buffer sink* no `melt 7.43`).
- Nunca sobrescreva os arquivos de vídeo originais do usuário.
- Ao alterar projetos já editados manualmente pelo usuário, recomende manter backup.
- Prefira `kdenlive_lossless_cut` quando o objetivo for apenas recortar trechos sem filtros ou textos.
