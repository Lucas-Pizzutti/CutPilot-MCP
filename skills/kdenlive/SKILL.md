---
name: kdenlive
description: Cria, edita, analisa, pré-visualiza e exporta projetos de vídeo do Kdenlive (.kdenlive / MLT XML) usando o servidor MCP nativo em Rust (kdenlive-mcp.exe). Ative sempre que o usuário pedir para editar vídeos no Kdenlive, montar timelines, cortar clipes, remover silêncios, detectar cenas/batidas, aplicar LUTs/presets/efeitos/overlays/SFX/keyframes/Ken Burns/transições, importar legendas SRT, fazer corte lossless ou exportar com aceleração de GPU.
---

# Kdenlive Workflow Skill (Rust MCP v0.4.0 — 46 ferramentas)

Use as ferramentas do servidor MCP `kdenlive` (executável nativo em Rust `kdenlive-mcp.exe`) para manipular projetos `.kdenlive` (MLT XML), descobrir e aplicar efeitos/LUTs/overlays/SFX da biblioteca `assets/`, analisar mídia em paralelo e executar operações rápidas com `ffmpeg`/`melt`.

## Antes de editar: contexto ambíguo ou `/kdenlive` vago

Se o usuário invocar `/kdenlive` com **pouco contexto ou pedido ambíguo** (ex.: só anexou o vídeo, ou disse *"edita isso"*, *"faz uma edição legal"*, *"melhora esse vídeo"*, *"coloca uns efeitos"*), **não saia assumindo estilo, zoom ou efeitos pesados**. Faça primeiro **perguntas curtas e objetivas** (use bullets ou `ask_question` se couber) cobrindo apenas o que não ficou claro:

1. **Objetivo / estilo da edição:** limpo/profissional, cinematográfico, dinâmico (Reels/Shorts), meme/cômico, ou só cortes/silêncios?
2. **Movimento de câmera (zoom / Ken Burns):** enquadramento fixo (**sem zoom**), push-in sutil, ou zooms de impacto nos cortes?
3. **Cor e efeitos visuais:** manter cor original, ajuste leve/LUT `.cube`, glow/partículas/flares, ou *glitch*/estilizado?
4. **Áudio e voz:** só normalizar volume (`kdenlive_normalize_audio`), voz limpa/podcast, adicionar SFX/impactos, ou efeitos de voz (`rbpitch`/eco/etc.)?
5. **Texto, legendas e transições:** sem texto vs título/legendas `.srt`; corte seco, *dissolve*/wipe (`kdenlive_add_cross_transition`) ou corte de impacto (flash/RGB)?
6. **Formato/resolução:** informe que **por padrão mantém resolução, proporção e FPS originais sem bordas pretas** — só altere se ele pedir explicitamente.

> Se o usuário já deu instruções claras e específicas, **pule as perguntas** e execute direto!

## Fluxo recomendado

1. **Verificar ambiente, hardware e biblioteca**:
   - Na primeira operação da sessão, chame `kdenlive_check_environment` para verificar `kdenlive`, `melt`, `ffmpeg`, `ffprobe`, GPUs e encoders de hardware (`h264_qsv`, `h264_nvenc`, `h264_amf`).
   - Se o Kdenlive não estiver instalado, informe: `winget install KDE.Kdenlive`.
   - Use `kdenlive_list_presets` para presets de projeto/exportação, `kdenlive_list_assets` para LUTs `.cube`, presets de efeitos (`presets.json`), overlays, máscaras luma e SFX prontos, e `kdenlive_list_effects` / `kdenlive_inspect_effect` para pesquisar os 625+ filtros instalados no `melt`.

2. **Criar ou inspecionar projeto**:
   - **Regra padrão de resolução e enquadramento:** prefira `kdenlive_auto_project_from_media` (ou `kdenlive_create_project` com `match_media`) para copiar exatamente resolução, proporção (*aspect ratio*) e FPS do vídeo original, **salvo pedido explícito de outro formato/resolução**.
   - Projeto existente: sempre chame `kdenlive_inspect_project` **antes** de editar (retorna IDs, faixas, `filter_details` com `id`/`in`/`out`, `tractor_track_order`, mídias faltando e marcadores).
   - Use `kdenlive_add_track` e `kdenlive_add_marker`.

3. **Inspecionar mídia e analisar rápido**:
   - Um arquivo: `kdenlive_probe_media`. Vários em paralelo: `kdenlive_probe_batch`.
   - Áudio e ritmo: `kdenlive_analyze_audio` (LUFS EBU R128 + pico + ganho seguro) ou `kdenlive_normalize_audio` (mede e aplica automaticamente em 1 chamada!), e `kdenlive_detect_beats` (picos rítmicos em 50 ms para sincronizar cortes/SFX).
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
     - Câmera/Zoom opcional (só quando fizer sentido ou pedido): `kdenlive_apply_ken_burns`.
     - Animações exatas por frame: `kdenlive_add_keyframes`.
     - Filtros individuais e limpeza: `kdenlive_add_filter` e `kdenlive_remove_filter` (use o `id` de `filter_details`).
     - Overlays (`Screen`/`Plus`/`Overlay`, com `clamp_to_video=true`): `kdenlive_add_overlay`.
     - Efeitos sonoros (fade limpo + `clamp_to_video=true`): `kdenlive_add_sfx`.
     - Transições A/B reais (dissolve/wipe/iris): `kdenlive_add_cross_transition` (atalho 1-chamada) ou `kdenlive_add_transition`.

5. **Validar e exportar**:
   - Prévia visual rápida: `kdenlive_render_preview` (frame exato), `kdenlive_render_contact_sheet` (paralelo com até 4 workers — mosaico da timeline já editada) ou `kdenlive_generate_filmstrip` (mosaico de vídeo bruto).
   - Exportação final: `kdenlive_export_video` com `hw_accel="auto"` (Intel QSV / NVENC / AMF com fallback CPU).
   - Ajuste fino manual: `kdenlive_open_in_app`.

## Boas práticas

- **Preserve a resolução e a proporção originais (sem bordas pretas):** nunca altere resolução, *aspect ratio* ou FPS nem adicione barras pretas/letterbox/pillarbox (`frei0r.letterb0xed`, `crop`/`pad` com barras), **salvo pedido explícito**.
- **Evite `avfilter.loudnorm` no `melt 7.43`:** prefira `kdenlive_normalize_audio` (ou `volume` com o ganho de `kdenlive_analyze_audio`).
- Nunca sobrescreva os arquivos de vídeo originais do usuário.
- Ao alterar projetos já editados manualmente pelo usuário, recomende manter backup.
- Prefira `kdenlive_lossless_cut` quando o objetivo for apenas recortar trechos sem filtros ou textos.
