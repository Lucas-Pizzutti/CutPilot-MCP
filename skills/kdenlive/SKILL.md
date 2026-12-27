---
name: kdenlive
description: Cria, edita, analisa, pré-visualiza e exporta projetos de vídeo do Kdenlive (.kdenlive / MLT XML) usando o servidor MCP nativo em Rust (kdenlive-mcp.exe v0.14.0 — 130 ferramentas, 8 resources + 3 resource templates, 10 prompts + MCP App nativo SEP-1865 Kdenlive Timeline Studio + Onda 5 editorial/Brand Kits + Onda 4 STT/Multi-Cam/Sequências/Batch Export + NLE Pro MLT + Ponte EffectCraft Motion/VFX + Família ArtCraft/CraftSuite + Bibliotecas Locais e Externas Onda 1/2). Ative sempre que o usuário pedir para editar vídeos no Kdenlive, abrir o Kdenlive Timeline Studio, montar timelines, cortar clipes, remover silêncios ou filler words, alternar multicâmera automaticamente, aplicar J/L-cuts/match color/beat-sync/máscaras/Brand Kits/speed ramp/freeze/Lottie/LUTs/color grade/scopes/voz/visualizadores/smart reframe/presets/efeitos/overlays/SFX/keyframes/Ken Burns/transições, adicionar motion graphics/VFX/stingers/templates EffectCraft, orquestrar apps CraftSuite (PhotoCraft, SoundCraft, VectorCraft, AniCraft, LightCraft, DeckCraft, FilmCraft, DesignCraft), gerenciar bibliotecas locais/externas, importar legendas SRT, fazer corte lossless ou exportar em lote com aceleração de GPU.
---

# Kdenlive Workflow Skill (Rust MCP v0.14.0 — 130 ferramentas + MCP App SEP-1865 + Onda 5 + Onda 4 + NLE Pro + EffectCraft VFX + CraftSuite + Bibliotecas)

> **Skills complementares especializadas:** consulte também `skills/effectcraft-vfx/SKILL.md` (Roto SAM2, Content-Aware Fill, 2D/Face/3D tracking, Warp Stabilizer, AEP), `skills/craftsuite-studio/SKILL.md` (PhotoCraft, SoundCraft, VectorCraft, LightCraft, AniCraft, DeckCraft, OTIO/craft-ai-mcp), `skills/audio-podcast-pro/SKILL.md` (voz limpa, denoise, SoundCraft, LUFS, capítulos) e `skills/social-vertical-pack/SKILL.md` (9:16, Smart Reframe, ASS/karaoke, thumbnails).

Use as ferramentas do servidor MCP `kdenlive` (executável nativo em Rust `kdenlive-mcp.exe`) para manipular projetos `.kdenlive` (MLT XML), descobrir e aplicar efeitos/LUTs/overlays/SFX/templates EffectCraft da biblioteca `assets/`, analisar mídia em paralelo, gerenciar o ciclo de vida completo de motion graphics com canal alpha via **EffectCraft** (`effectcraft-cli`, com cache por hash, Draft → Master, stingers e sync automático) e executar operações rápidas com `ffmpeg`/`melt`.

## Antes de editar: contexto ambíguo ou `/kdenlive` vago

Se o usuário invocar `/kdenlive` com **pouco contexto ou pedido ambíguo** (ex.: só anexou o vídeo, ou disse *"edita isso"*, *"faz uma edição legal"*, *"melhora esse vídeo"*, *"coloca uns efeitos"*), **não saia assumindo estilo, zoom ou efeitos pesados**. Faça primeiro **perguntas curtas e objetivas** (use bullets ou `ask_question` se couber) cobrindo apenas o que não ficou claro:

1. **Objetivo / estilo da edição:** limpo/profissional, cinematográfico, dinâmico (Reels/Shorts), meme/cômico, ou só cortes/silêncios?
2. **Movimento de câmera (zoom / Ken Burns):** enquadramento fixo (**sem zoom**), push-in sutil, ou zooms de impacto nos cortes?
3. **Cor e efeitos visuais:** manter cor original, ajuste leve/LUT `.cube`, glow/partículas/flares, ou *glitch*/estilizado?
4. **Áudio e voz:** só normalizar volume (`kdenlive_normalize_audio`), voz limpa/podcast, adicionar SFX/impactos, ou efeitos de voz (`rbpitch`/eco/etc.)?
5. **Texto, legendas e transições:** sem texto vs título/legendas `.srt`/motion graphics; corte seco, *dissolve*/wipe (`kdenlive_add_cross_transition`), stinger (`kdenlive_add_stinger_transition`) ou corte de impacto (flash/RGB)?
6. **Formato/resolução:** informe que **por padrão mantém resolução, proporção e FPS originais sem bordas pretas** — só altere se ele pedir explicitamente.

> Se o usuário já deu instruções claras e específicas, **pule as perguntas** e execute direto!

## Matriz de Decisão Dual-MCP (`kdenlive_kdenlive` vs `kdenlive_effectcraft`)

Quando o servidor MCP nativo `effectcraft` (`kdenlive_effectcraft`) estiver habilitado em paralelo ao `kdenlive` (`kdenlive_kdenlive`), escolha o servidor certo para cada etapa:

| Cenário / Necessidade | Servidor Recomendado | Ferramentas / Fluxo |
|---|---|---|
| Aplicar templates prontos (`assets/motion/*.ecproj`, `*.ectemplate` ou `builtin:<id>`) direto na timeline | `kdenlive_kdenlive` | `kdenlive_add_motion_graphic`, `kdenlive_sync_motion_graphics`, `kdenlive_add_stinger_transition` |
| Executar scripts JSX com variáveis `KDENLIVE_WIDTH`/`KDENLIVE_HEIGHT`/`KDENLIVE_FPS`/`KDENLIVE_DURATION` | `kdenlive_kdenlive` | `kdenlive_render_effectcraft` ou `kdenlive_add_motion_graphic` (parâmetro `script`; veja `kdenlive://effectcraft-jsx-cookbook`) |
| Listar, atualizar in-place (Draft → Master / texto / cor), criar `.ectemplate` ou limpar cache por hash | `kdenlive_kdenlive` | `kdenlive_list_motion_graphics`, `kdenlive_update_motion_graphic`, `kdenlive_create_effectcraft_template`, `kdenlive_clean_motion_cache` |
| Aplicar vários cortes, efeitos e motion graphics em 1 transação atômica | `kdenlive_kdenlive` | `kdenlive_batch_edit` |
| Criar composições complexas do zero ou customização profunda (3D, 308 efeitos, expressões, máscaras, Roto Brush) | `kdenlive_effectcraft` → depois `kdenlive_kdenlive` | Construir iterativamente com `command_run`/`command_batch`, validar via `render_frame(times=[...])`, usar `undo`/`redo`, salvar `.ecproj` num root autorizado e importar na timeline via `kdenlive_add_motion_graphic` |

### Regras críticas do servidor `kdenlive_effectcraft`

- **Padronização de aliases:** no `kdenlive_effectcraft`, prefira sempre os nomes canônicos **`command_list`**, **`command_run`**, **`command_batch`**, **`render_frame`**, **`list_fonts`** e **`list_effects`** (evite aliases redundantes como `list_commands`, `execute_command` ou `batch`).
- **Sandbox e `run_script`:** quando o `effectcraft` roda com `--automation-write-root` (modo seguro padrão), **`run_script` fica desabilitado** e todos os caminhos de leitura/escrita ficam confinados aos roots autorizados. **Chame `agent_folders` primeiro** antes de criar/salvar `.ecproj` ou renderizar arquivos pelo `kdenlive_effectcraft`. Para executar scripts JSX livres (incluindo `KDENLIVE_*`), use o parâmetro `script` em `kdenlive_render_effectcraft` ou `kdenlive_add_motion_graphic` no servidor `kdenlive`.

## Fluxo recomendado

1. **Verificar ambiente, hardware, catálogo e biblioteca**:
   - Na primeira operação da sessão, chame `kdenlive_check_environment` para verificar `kdenlive`, `melt`, `ffmpeg`, `ffprobe`, `effectcraft-cli`, GPUs e encoders de hardware (`h264_qsv`, `h264_nvenc`, `h264_amf`).
   - Se o Kdenlive não estiver instalado, informe: `winget install KDE.Kdenlive`.
   - Use `kdenlive_list_presets` para presets de projeto/exportação, `kdenlive_list_assets` para LUTs `.cube`, presets de efeitos (`presets.json`), overlays, máscaras luma, SFX e templates `assets/motion/`, e `kdenlive_list_effects` / `kdenlive_inspect_effect` para pesquisar os 625+ filtros instalados no `melt`.
   - Consulte os MCP Resources **`kdenlive://motion-catalog`** (lista completa de templates `.ecproj`/`.ectemplate`/`builtin:*` com nomes exatos de camadas e parâmetros), **`kdenlive://libraries`** (bibliotecas locais configuradas, pastas nativas do Kdenlive/EffectCraft e provedores externos) e **`kdenlive://effectcraft-jsx-cookbook`** (receitas prontas de scripts JSX com `KDENLIVE_*`) antes de criar ou sobrescrever textos em motion graphics.
   - **Bibliotecas Locais e Externas Opcionais (v0.10.0):**
     - Cadastre pastas pessoais (3D `.glb`/`.gltf`, LUTs, lumas, overlays, SFX, música, motion, Lottie, AEP, fontes, títulos) via `kdenlive_add_library` (`~/.kdenlive-mcp/libraries.json` ou env `KDENLIVE_LIBRARY_PATHS`), consulte com `kdenlive_list_libraries` / `kdenlive_search_library` / `kdenlive_sync_library`, e remova do registro com `kdenlive_remove_library`.
     - Para passar um asset de biblioteca fora dos roots do EffectCraft ao servidor `kdenlive_effectcraft`, faça staging em 1 chamada via `kdenlive_stage_asset` (hardlink no mesmo volume ou cópia deduplicada preservando texturas `.gltf`) ou rode `scripts/build-and-sync.ps1 -ConfigureEffectCraft`.
     - Provedores externos oficiais (Onda 1 *zero-auth*: `kde_store`, `polyhaven`, `ambientcg`, `fontsource`, `openverse`, `noto_lottie`) ficam **desligados por padrão**; quando habilitados em `~/.kdenlive-mcp/libraries.json`, use `kdenlive_fetch_asset` (`search`/`download`) e `kdenlive_export_credits` para gerar `CREDITS.md` + `credits.json`.

2. **Criar ou inspecionar projeto**:
   - **Regra padrão de resolução e enquadramento:** prefira `kdenlive_auto_project_from_media` (ou `kdenlive_create_project` com `match_media`) para copiar exatamente resolução, proporção (*aspect ratio*) e FPS do vídeo original, **salvo pedido explícito de outro formato/resolução**.
   - Projeto existente: sempre chame `kdenlive_inspect_project` **antes** de editar (em projetos grandes, passe `summary_only=true` ou `track="V1"` para economizar tokens). Para ver todos os motion graphics Dynamic Link presentes na timeline, chame `kdenlive_list_motion_graphics`.
   - Histórico e segurança: cada save grava snapshot automático em `.<projeto>.kdenlive.history/`; use `kdenlive_list_snapshots` e `kdenlive_undo` para desfazer alterações.
   - Use `kdenlive_add_track`, `kdenlive_remove_track`, `kdenlive_set_track_state`, `kdenlive_add_marker`, `kdenlive_remove_marker` e `kdenlive_export_chapters` (`youtube`, `ffmetadata`, `json`).

3. **Inspecionar mídia e analisar rápido**:
   - Um arquivo: `kdenlive_probe_media`. Vários em paralelo: `kdenlive_probe_batch`.
   - Áudio e ritmo: `kdenlive_analyze_audio` (LUFS EBU R128 + pico + ganho seguro) ou `kdenlive_normalize_audio` (mede e aplica automaticamente em 1 chamada!), e `kdenlive_detect_beats` (picos rítmicos em 50 ms para sincronizar cortes/SFX/motion graphics).
   - Cortes automáticos: `kdenlive_detect_scenes` e `kdenlive_detect_silence`.
   - Corte simples sem efeitos/reencode: `kdenlive_lossless_cut` (`ffmpeg -c copy`).
   - Transcrição (Whisper): `kdenlive_extract_audio` (`format="wav"`, `sample_rate=16000`, `mono=true`).
   - Vídeos pesados (4K): gere proxy com `kdenlive_generate_proxy` e alterne entre proxy e original com `kdenlive_swap_proxy` (`to_proxy` / `to_original` / `all=true`).
   - Vídeos tremidos: estabilize antes de importar com `kdenlive_stabilize_video` (2-pass `vidstab` com GPU).

4. **Montar, estilizar e refinar a timeline**:
   - **Lotes rápidos:** quando precisar aplicar 3+ edições seguidas no mesmo projeto, agrupe em `kdenlive_batch_edit` (1 leitura/escrita atômica com rollback automático).
   - Cortes e organização (use `auto_link=true` ou `linked_tracks=["A1"]` para manter vídeo e áudio sincronizados!): `kdenlive_auto_cut_silence`, `kdenlive_import_media`, `kdenlive_add_clip`, `kdenlive_trim_clip`, `kdenlive_split_clip`, `kdenlive_move_clip`, `kdenlive_remove_clip`, `kdenlive_add_gap`.
   - Legendas/Textos: `kdenlive_add_title` (`qtext` ou `kdenlivetitle` editável na GUI), `kdenlive_update_title`, `kdenlive_import_subtitles` (`.srt` em títulos) ou `kdenlive_add_styled_subtitles` (converte `.srt` em `.ass` estilizado com presets `reels_bold`, `cinema_clean`, `box_caption` e `karaoke_highlight`!).
   - Velocidade: `kdenlive_add_speed` (`timewarp`).
   - Efeitos, LUTs, chroma key, movimento, áudio e transições:
     - Presets prontos (sem barras pretas): `kdenlive_apply_effect_preset` (com `intensity`).
     - LUTs 3D `.cube`/`.3dl`: `kdenlive_apply_lut`.
     - Chroma key (fundo verde/azul + despill): `kdenlive_add_chroma_key`.
     - Fades rápidos (vídeo/áudio): `kdenlive_add_fade`.
     - PiP / Split-screen / Posição / Escala / Rotação: `kdenlive_transform_clip`.
     - Audio ducking automático na música: `kdenlive_duck_audio`.
     - Câmera/Zoom opcional (só quando fizer sentido ou pedido): `kdenlive_apply_ken_burns`.
     - Animações exatas por frame: `kdenlive_add_keyframes`.
     - Filtros individuais e limpeza: `kdenlive_add_filter`, `kdenlive_update_filter` e `kdenlive_remove_filter` (use o `id` de `filter_details`).
     - Overlays (`Screen`/`Plus`/`Overlay`, com `clamp_to_video=true`): `kdenlive_add_overlay`.
     - **Motion Graphics animados com transparência RGBA (EffectCraft Dynamic Link v0.9.0 — 9 ferramentas):**
       - **Inspecionar e descobrir camadas:** consulte `kdenlive://motion-catalog` ou chame `kdenlive_inspect_effectcraft` antes de passar `text_overrides` (atenção: **`callout_badge` usa camadas `Label` e `Value`**, não `Title`/`Subtitle`!).
       - **Workflow rápido Draft → Master:**
         1. Teste rapidamente com `kdenlive_add_motion_graphic` (ou `kdenlive_render_effectcraft`) passando `quality="draft"`, `resolution="half"`, `preview_times_s=[...]` e `return_image=true` para validar enquadramento, texto e cores sem esperar um render pesado.
         2. Use `fit_mode="auto"` para ajustar automaticamente templates cuja resolução difira da timeline do projeto (ex.: template 16:9 em projeto 9:16 ou 4K).
         3. Quando aprovado, promova para qualidade final in-place com **`kdenlive_update_motion_graphic(quality="best", resolution="full")`** (também serve para alterar textos/propriedades mantendo posição e cache por hash!).
       - **Renderizar / Inserir / Gerenciar ciclo de vida:**
         - `kdenlive_render_effectcraft`: render standalone de templates `assets/motion/`, `.ecproj`, `.ectemplate`, `builtin:<id>` ou `script` JSX em `format="prores"` (4444 RGBA) ou prévia PNG inline (`return_image=true`).
         - `kdenlive_add_motion_graphic`: renderiza no FPS exato do projeto com cache por hash em `.<projeto>.motion_cache/` e insere em `V2+` com `blend_mode="normal"` (alpha-over real) + metadados editáveis.
         - `kdenlive_list_motion_graphics`: lista todos os motion graphics inseridos no `.kdenlive` com seus metadados, qualidade e caminhos de cache.
         - `kdenlive_update_motion_graphic`: atualiza textos, propriedades, duração ou promove Draft → Master (`quality="best"`, `resolution="full"`) re-renderizando e substituindo o producer no projeto.
         - `kdenlive_add_stinger_transition`: insere transição stinger animada com transparência alinhada exatamente ao ponto de corte (*cut point*) entre dois clipes (e áudio SFX opcional).
         - `kdenlive_sync_motion_graphics`: gera e posiciona motion graphics em lote sincronizados automaticamente com **markers**, **beats** (`kdenlive_detect_beats`) ou **subtitles** (`.srt`).
         - `kdenlive_create_effectcraft_template`: empacota um `.ecproj` ou script em template reutilizável `.ectemplate` com parâmetros expostos.
         - `kdenlive_clean_motion_cache`: remove arquivos órfãos ou limpa o cache `.<projeto>.motion_cache/` (suporta `dry_run`).
     - Efeitos sonoros (fade limpo + `clamp_to_video=true`): `kdenlive_add_sfx`.
     - Transições A/B reais (dissolve/wipe/iris): `kdenlive_add_cross_transition`, `kdenlive_add_transition` e `kdenlive_remove_transition`.

5. **Validar e exportar**:
   - Antes do export final, verifique com `kdenlive_list_motion_graphics` se algum motion graphic ainda está em `quality="draft"` / `resolution="half"` e promova-o para Master com `kdenlive_update_motion_graphic(quality="best", resolution="full")`.
   - Checagem rápida de integridade antes do render: `kdenlive_validate_project`.
   - Prévia visual rápida: `kdenlive_render_preview` (frame exato), `kdenlive_render_contact_sheet` (paralelo com até 4 workers) ou `kdenlive_generate_filmstrip` — passe `return_image=true` para receber a imagem PNG inline diretamente na resposta MCP!
   - Exportação final ou parcial (`in_tc`/`out_tc`): `kdenlive_export_video` com `hw_accel="auto"` (Intel QSV / NVENC / AMF / Linux VAAPI / macOS VideoToolbox com fallback CPU).
   - Ajuste fino manual: `kdenlive_open_in_app`.

## Boas práticas

- **Canal alpha no MLT/Kdenlive — use sempre `format="prores"`:** ProRes 4444 (`yuva444p12le`) é o formato confiável para composições com transparência no MLT/Kdenlive; WebM alpha nem sempre é decodificado com canal alpha pelo decodificador `vp9` nativo no MLT.
- **Verifique nomes de camadas antes de `text_overrides`:** consulte `kdenlive://motion-catalog` ou `kdenlive_inspect_effectcraft` (por exemplo, `callout_badge` usa camadas `Label` e `Value`).
- **Preserve a resolução e a proporção originais (sem bordas pretas):** nunca altere resolução, *aspect ratio* ou FPS nem adicione barras pretas/letterbox/pillarbox (`frei0r.letterb0xed`, `crop`/`pad` com barras), **salvo pedido explícito**.
- **Evite `avfilter.loudnorm` no `melt 7.43`:** prefira `kdenlive_normalize_audio` (ou `volume` com o ganho de `kdenlive_analyze_audio`).
- Nunca sobrescreva os arquivos de vídeo originais do usuário.
- Ao alterar projetos já editados manualmente pelo usuário, recomende manter backup.
- Prefira `kdenlive_lossless_cut` quando o objetivo for apenas recortar trechos sem filtros ou textos.
