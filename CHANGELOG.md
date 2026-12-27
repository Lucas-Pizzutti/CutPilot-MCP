# Histórico de versões do Kdenlive-MCP

## v0.14.0

- 130 ferramentas. `kdenlive_detect_highlights` combina transcrição, RMS e cortes. `kdenlive_suggest_broll` permite inserir footage local em V2 sem áudio.
- Reenquadramento com trajetória normalizada e amortecimento, legendas bilíngues, destaque animado por palavra e muxing opcional em exportações individuais e em lote.
- Correção da seleção de sequência ativa em projetos com trator externo. Regressões com projetos 24.x, 25.x e 26.x, render real e MCP App via stdio.
- Robustez pós-benchmark: remoção automática de UTF-8 BOM em transcrições JSON (`kdenlive_detect_highlights`, `kdenlive_suggest_broll`, `kdenlive_edit_by_transcript`), inserção em lacunas (`blank`) internas livres sem deslocar clipes posteriores (`append_clip_entry` / `kdenlive_add_title`), precedência de `output_track` em `kdenlive_add_audio_reactive_graphic` e preservação de `qtblend`/opacidade `alpha` no comparativo `compare_raw=true` de `kdenlive_render_preview`.

## Novidades na v0.13.0 (MCP App Nativo SEP-1865, Onda 5 Editorial, Provedores BYOK Onda 2, `--toolsets` & Quick Wins NLE)

- **Total de 128 ferramentas MCP, 8 Resources (+ 3 Resource Templates dinâmicos), 10 Prompts e 5 Skills Modulares.**
- **MCP App Nativo (`server-rs/src/mcp_app.rs` + `ui/` → `assets/ui/timeline.html`, padrão aberto SEP-1865 / `@modelcontextprotocol/ext-apps`):**
  - Resource `ui://kdenlive/timeline.html` (`text/html;profile=mcp-app`) embutido no binário Rust via `include_str!` (sem depender de Node no `cargo build`; build single-file via `python ui/build.py` e override dev via `KDENLIVE_APP_HTML`).
  - `kdenlive_open_timeline_ui`: abre o **Kdenlive Timeline Studio** inline em qualquer host MCP Apps (Antigravity, Claude, Cursor, VS Code, Goose) e como painel lateral (`aux_pane`) ou sidebar tela cheia (`global`) no Antigravity.
  - 3 ferramentas exclusivas do App (`_meta.ui.visibility = ["app"]`, zero tokens no prompt): `kdenlive_ui_render_frame` (scrubbing no `melt`, split Antes/Depois e Scopes RGB), `kdenlive_ui_quick_action` (reload, undo, redo, promover drafts → Master, mute/hide, remover clipe, fechar lacunas, abrir Kdenlive GUI) e `kdenlive_ui_list_projects`.
  - **3 MCP Resource Templates (`resources/templates/list`):** `kdenlive://project/{path}/summary`, `kdenlive://project/{path}/markers` e `kdenlive://effect/{service}`.
- **Onda 5 — Edição Inteligente & Brand Kits (`server-rs/src/wave5.rs` + `tests/wave5_tests.rs`, 7 ferramentas):**
  - `kdenlive_edit_by_transcript` (corte por transcrição/filler words com sync A/V e micro-fades), `kdenlive_auto_switch_multicam` (troca automática de câmeras por VAD/RMS em Rust puro + wide shot + L-cuts), `kdenlive_add_jl_cut`, `kdenlive_match_color`, `kdenlive_assemble_on_beats`, `kdenlive_add_mask` (spotlight circular/retangular e vinheta nativos MLT) e `kdenlive_manage_brand_kit` (`~/.kdenlive-mcp/brands/<id>.json`).
- **Quick Wins NLE, Correções & Controle de Contexto (`server-rs/src/phase4_utils.rs` + `mlt.rs` + `tools/`):**
  - **Correção `qimage` > 5s:** `ensure_image_producer_min_out()` expande automaticamente `producer@out`, `length` e `main_bin` quando imagens/slides superam 5s em `kdenlive_add_clip` ou `kdenlive_trim_clip`.
  - **Filtro `--toolsets` / `--profile` (`KDENLIVE_MCP_PROFILE` / `KDENLIVE_MCP_TOOLSETS`):** perfis `minimal`, `creator`, `studio` e `full` (ou categorias explícitas `core,audio,color,motion,vfx,craftsuite,library,wave4,wave5,ui`).
  - **5 novas ferramentas:** `kdenlive_redo`, `kdenlive_close_gaps`, `kdenlive_copy_attributes`, `kdenlive_diff_project` e `kdenlive_clean_cache` (`dry_run=true` por padrão).
  - **Ergonomia:** `dry_run=true` e guarda anti-conflito `expected_mtime_ms` em `kdenlive_batch_edit`; `file_mtime_ms` e `kdenlive_lock_detected` em `kdenlive_inspect_project`; `compare_raw=true` (split Antes/Depois) em `kdenlive_render_preview`; `micro_fade_ms` em `kdenlive_auto_cut_silence` e `all_clips=true` em `kdenlive_add_fade`.
- **CraftSuite Expandido & Provedores Externos Onda 2 (BYOK):**
  - `kdenlive_apply_film_emulation` (**FilmCraft**) e `kdenlive_import_design_overlay` (**DesignCraft / FigCraft**) em `craftsuite.rs`.
  - Provedores opt-in com chave opcional em env: `pexels` (`PEXELS_API_KEY`), `pixabay` (`PIXABAY_API_KEY`) e `freesound` (`FREESOUND_API_KEY`), com validação HTTPS/magic-bytes e créditos automáticos (`tests/providers_wave2_tests.rs`).

## Novidades na v0.12.0 (Onda 4: IA Local STT, Multi-Cam Sync, Sequências Aninhadas, Render Queue & CraftSuite Instalado/Portátil)

- **4 novas ferramentas da Onda 4 (`server-rs/src/wave4.rs` + `tests/wave4_tests.rs`), totalizando 110 ferramentas MCP:**
  - `kdenlive_transcribe_audio`: transcrição local via `whisper.cpp` / `faster-whisper` / `whisper` / `vosk` (com `dry_run`), geração de `.srt`, `.json` palavra-por-palavra, legendas `.ass` karaoke `\kf` e detecção de *filler words*.
  - `kdenlive_sync_multicam_audio`: alinhamento automático de múltiplas câmeras/microfones externos por correlação cruzada de envelopes PCM em Rust puro, com aplicação opcional direta na timeline.
  - `kdenlive_manage_sequences` *(ProjectOp)*: criação, listagem, aninhamento (`nest`), expansão (`unnest`) e remoção de sequências aninhadas / compound clips compatíveis com `melt` e `kdenlive_validate_project`.
  - `kdenlive_batch_export`: fila multi-formato em 1 chamada (`master_video`, `vertical_reels`, `square_social`, `audio_podcast`, `thumbnail`, `chapters`, `otio`, `credits`) com progresso MCP, cancelamento e validação.
- **Convivência nativa Instalado (MSI) + Portátil (ZIP) na família ArtCraft/CraftSuite:**
  - Parâmetro `install_mode: "auto" | "installed" | "portable"` (e env `KDENLIVE_CRAFTSUITE_MODE` / `KDENLIVE_CRAFTSUITE_PORTABLE_DIR`), detecção simultânea de `installed_cli_path` e `portable_cli_path`, detecção automática do `ArtCraft Launcher` e do gateway `craft-ai-mcp.exe` em `%LOCALAPPDATA%\Programs\ArtCraft\Launcher\`, além de `-PreferMode` em `scripts/build-and-sync.ps1`.

## Novidades na v0.11.0 (NLE Pro MLT, EffectCraft VFX Round-Trip, Família ArtCraft/CraftSuite & 5 Skills Modulares)

- **11 novas ferramentas NLE Pro nativas em Kdenlive/MLT (`server-rs/src/nle_pro.rs`):**
  - `kdenlive_add_speed_ramp` (`timeremap` com presets e keyframes), `kdenlive_add_freeze_frame` (insert com sync de áudio ou filtro `freeze`), `kdenlive_add_lottie_animation` (`glaxnimate` RGBA nativo sem ProRes), `kdenlive_censor_region` (`obscure`/`spot_remover`/`delogo`/`pixelize`), `kdenlive_color_grade` (8 presets + rodas `lift_gamma_gain`/`colortemperature`/`eq`/`vibrance`/`curves`/`hslprimaries`), `kdenlive_enhance_voice` (cadeia broadcast com `afftdn`/`agate`/`acompressor`/`deesser`/`alimiter`), `kdenlive_add_audio_visualizer` (`audiowaveform`/`audiospectrum`/`audiolevelgraph`), `kdenlive_smart_reframe` (`pillar_echo` blur-fill ou `qtblend` crop/pan), `kdenlive_render_scopes` (Waveform + Vectorscope + Histogram inline + métricas `signalstats`), `kdenlive_archive_project` e `kdenlive_relink_media`.
- **7 novas ferramentas de EffectCraft VFX Round-Trip & Intercâmbio (`server-rs/src/effectcraft_vfx.rs`):**
  - `kdenlive_vfx_roto_isolate` (SAM2/MobileSAM/classical em ProRes 4444 RGBA na `V3` para texto atrás do sujeito), `kdenlive_vfx_remove_object` (Content-Aware Fill), `kdenlive_vfx_track_and_pin` (2D point, Face Tracking e 3D Camera Tracker), `kdenlive_vfx_warp_stabilize`, `kdenlive_add_audio_reactive_graphic` (`keys.audioToKeyframes`), `kdenlive_import_aep_motion` (`.aep` editável) e `kdenlive_interchange_timeline` (export/import bidirecional **OTIO / EDL / FCPXML / XML**).
- **7 novas ferramentas da Família ArtCraft / CraftSuite Open-Source em Rust (`server-rs/src/craftsuite.rs`):**
  - `kdenlive_check_craft_suite` (auto-descoberta de 12 CLIs `storytold/*` + ArtCraft Launcher + gateway `craft-ai-mcp`), `kdenlive_create_thumbnail` (PhotoCraft `.psd` + fallback FFmpeg), `kdenlive_soundcraft_roundtrip` (stems/mastering DAW), `kdenlive_render_vector_asset` (VectorCraft PNG RGBA / máscara luma `.pgm` / SVG), `kdenlive_add_2d_animation` (AniCraft com alpha), `kdenlive_develop_photo_sequence` (LightCraft RAW timelapse/slideshow) e `kdenlive_import_deck_as_video` (DeckCraft slides → timeline com capítulos).
- **Total de 106 ferramentas, 7 MCP Resources, 10 Prompts e 5 Skills Modulares:**
  - Novos MCP Resources `kdenlive://craft-suite` e `kdenlive://color-and-audio-specs`, 4 novos Prompts (`youtube-full-production`, `slides-to-course-video`, `vfx-text-behind-subject`, `multicam-podcast`) e 4 novas skills modulares em `skills/` (`effectcraft-vfx`, `craftsuite-studio`, `audio-podcast-pro`, `social-vertical-pack`).
- **Infraestrutura CraftSuite:** auto-descoberta multiplataforma de pastas nativas da família ArtCraft em `library/native_dirs.rs` e novos flags `-ConfigureCraftSuite`, `-CraftApps` e `-UseCraftGateway` em `scripts/build-and-sync.ps1`.

## Novidades na v0.10.0 (Bibliotecas Locais Multi-Root, Staging 3D/EffectCraft & Provedores Externos Opcionais)

- **Sistema de Bibliotecas Locais (`server-rs/src/library/`):** suporte a múltiplas pastas locais (`~/.kdenlive-mcp/libraries.json` + `KDENLIVE_LIBRARY_PATHS`), auto-descoberta nativa de pastas do Kdenlive e EffectCraft, varredura recursiva em 13 categorias (`model`, `motion`, `lottie`, `aep`, `lut`, `luma`, `overlay`, `sfx`, `music`, `font`, `footage`, `title`, `preset`), índice JSON incremental e 8 novas ferramentas MCP (**81 ferramentas + 5 Resources**).
- **Staging seguro para EffectCraft + Sync de `--automation-read-root`:** `kdenlive_stage_asset` (com suporte a texturas/buffers de `.gltf` e proteção anti-traversal) e leitura automática de `libraries.json` em `scripts/build-and-sync.ps1 -ConfigureEffectCraft`.
- **Provedores Externos Opcionais (Onda 1 zero-auth, 100% offline por padrão):** `kde_store`, `polyhaven`, `ambientcg`, `fontsource`, `openverse` e `noto_lottie` com duplo opt-in (feature Cargo `external-providers` + `providers.enabled=false` em runtime), zero dependências C/CMake extras, allowlist HTTPS com validação de redirects, magic bytes, cache de busca 24h e `kdenlive_export_credits` (`CREDITS.md`/`credits.json`).
- **Correções técnicas:** `sort_tractor_transitions()` mantendo `b_track=1` antes de `b_track>=2` após `kdenlive_add_cross_transition`, e limpeza automática de arquivos irmãos `..kdenlive_working_*.ecproj.lock` no `TempFileGuard`.

## Novidades na v0.9.0 (Dynamic Link Editável, Ciclo de Vida EffectCraft & Dual-MCP)

- **6 novas ferramentas de ciclo de vida EffectCraft (`effectcraft_lifecycle.rs`), totalizando 73 ferramentas:**
  - `kdenlive_list_motion_graphics` e `kdenlive_update_motion_graphic` (Dynamic Link editável com metadados persistentes no `.kdenlive`, permitindo alterar textos/cores e promover `draft` → `best` in-place).
  - `kdenlive_clean_motion_cache` (gerenciamento de cache por hash em `.<projeto>.motion_cache/`).
  - `kdenlive_add_stinger_transition` (transições stinger RGBA sincronizadas no ponto de corte).
  - `kdenlive_sync_motion_graphics` (inserção automática em lote por markers, beats ou subtitles).
  - `kdenlive_create_effectcraft_template` (criação de templates `.ectemplate` reutilizáveis).
- **Biblioteca `assets/motion/` expandida + Resources/Prompts:** novos templates `.ectemplate`, `catalog.json`, MCP Resources `kdenlive://motion-catalog` e `kdenlive://effectcraft-jsx-cookbook`, e Prompts `youtube-graphics-pack` e `reels-viral-graphics`.
- **Configuração Dual-MCP automatizada:** `scripts/build-and-sync.ps1 -ConfigureEffectCraft` (com `-ExtraWriteRoots`, backup `.bak` e sandbox seguro bloqueando a raiz do repositório) + matriz de decisão Dual-MCP em `SKILL.md`.

## Novidades na v0.8.5 (Workflow Draft → Master, `fit_mode="auto"` & Prévia Multi-Frame)

- **Workflow rápido Draft → Master:** `kdenlive_render_effectcraft` e `kdenlive_add_motion_graphic` suportam `quality="draft"`, `resolution="half"` e `preview_times_s=[...]` com `return_image=true` para validar rapidamente layout/texto antes do render Master (`quality="best"`, `resolution="full"`).
- **Ajuste automático de proporção (`fit_mode="auto"`):** adapta composições de motion graphics quando a resolução do template difere do projeto `.kdenlive`, sem distorções.
- **Suporte ampliado a templates e cache por hash:** suporte unificado a `.ecproj`, `.ectemplate` e `builtin:<id>`, evitando re-renders redundantes quando os parâmetros não mudam.

## Novidades na v0.8.1 (Hardening EffectCraft & Confiabilidade de Canal Alpha)

- **Alpha confiável no MLT/Kdenlive:** padronização de `format="prores"` (ProRes 4444 RGBA) como formato recomendado para composições transparentes (contornando limitações de decodificação alpha do `vp9` nativo no MLT).
- **Catálogo de camadas verificado & melhorias de sincronização:** documentação explícita das camadas exatas dos templates (ex.: `callout_badge` usa `Label`/`Value`) e limpeza aprimorada de arquivos `.old` durante sincronização do plugin.

## Novidades na v0.8.0 (Ponte EffectCraft Motion Graphics — "Dynamic Link" Open-Source em Rust)

- **Detecção automática do EffectCraft (`kdenlive_check_environment`):** localiza `effectcraft-cli` e `effectcraft` em `EFFECTCRAFT_CLI`, `PATH`, `%LOCALAPPDATA%\EffectCraft` (incluindo subpastas portáteis), `%LOCALAPPDATA%\Programs\ArtCraft\EffectCraft`, `Program Files\ArtCraft\EffectCraft`, macOS e Linux, expondo `ready_for_effectcraft_motion`.
- **Biblioteca `assets/motion/`:** 3 templates animados prontos (`lower_third_modern.ecproj`, `title_kinetic_hero.ecproj`, `callout_badge.ecproj`), listados automaticamente em `kdenlive_list_assets` e `kdenlive_inspect_effectcraft`.
- **3 novas ferramentas de motion graphics com transparência RGBA:**
  - `kdenlive_inspect_effectcraft`: inspeciona composições, camadas e propriedades via `effectcraft-cli info` / `props`.
  - `kdenlive_render_effectcraft`: renderiza headless `.ecproj`, templates `assets/motion/`, `.ectemplate` ou scripts JS estilo After Effects (`script`) em ProRes 4444 RGBA (`yuva444p12le`), WebM ou prévia PNG inline (`return_image=true`), com `text_overrides`, `property_overrides`, progresso MCP em tempo real (`--progress`), cancelamento cooperativo e fallback automático GPU → CPU.
  - `kdenlive_add_motion_graphic`: lê resolução e FPS do `.kdenlive`, injeta `KDENLIVE_WIDTH`/`KDENLIVE_HEIGHT`/`KDENLIVE_FPS` em scripts JSX, renderiza em ProRes 4444 RGBA em `.<projeto>.motion_cache/`, importa na timeline (`V2+`) com `blend_mode="normal"` (alpha-over real) e salva snapshot de undo.
- **Prompt MCP `motion-graphics`:** novo prompt pronto para workflows combinados Kdenlive + EffectCraft.

## Novidades na v0.7.2 (Zero frames quadriculados no fim do vídeo)

- **Clamping exato de exportação no `melt` (`export_video`):** ao exportar o projeto completo, o `melt` agora recebe `in=0 out=<ultimo_frame_de_video>`, impedindo que faixas de áudio 1+ frame maiores que o vídeo gerem frames finais quadriculados (checkerboard transparente do MLT).
- **Duração real do stream de vídeo (`probe_media` + `import_media` / `auto_project_from_media`):** usa `min(duration_seconds, video_duration_seconds)` quando o container AAC é mais longo que o stream de vídeo, evitando ultrapassar o EOF real do vídeo.

## Novidades na v0.7.1 (Hotfix `timewarp`)

- **Correção real de `kdenlive_add_speed` (`timewarp` no `melt 7.43.0`):** o producer `timewarp` do MLT exige `resource="<speed>:<caminho>"` (sem repetir o prefixo `timewarp:`), corrigindo o quadro `INVALID` em clipes acelerados ou em câmera lenta. `resolve_resource_path`, `find_producer_by_resource` e `kdenlive_swap_proxy` agora reconhecem ambos os formatos (`"<speed>:<caminho>"` e legado `"timewarp:<speed>:<caminho>"`), travado por teste E2E real comparando o frame `0.5x @ t=2.0s` contra `1.0x @ t=1.0s`.

## Novidades na v0.7.0 (Undo, VFX/Legendas ASS, Estabilização, Cancelamento & MCP Completo)

- **Undo & histórico automático de snapshots:** `MltProject::save()` grava snapshots incrementais em `.<projeto>.kdenlive.history/` (rotação automática de até 20 versões); `kdenlive_undo` e `kdenlive_list_snapshots` permitem voltar 1 ou N passos (com backup `.redo/`).
- **7 novas ferramentas de produção:**
  - `kdenlive_add_styled_subtitles`: converte `.srt` em `.ass` v4+ estilizado (`reels_bold`, `cinema_clean`, `box_caption`, `karaoke_highlight` com `\kf`) e aplica `avfilter.ass`.
  - `kdenlive_add_chroma_key`: aplica `avfilter.chromakey` + `avfilter.despill` opcional (verde/azul).
  - `kdenlive_stabilize_video`: estabilização FFmpeg 2-pass (`vidstabdetect` → `vidstabtransform` + `unsharp`) com fallback GPU→CPU e progresso real.
  - `kdenlive_swap_proxy`: alterna producers entre proxy leve e original 4K em 1 clique (`to_proxy` / `to_original` individual ou `all=true`), preservando `timewarp:`.
  - `kdenlive_export_chapters`: exporta marcadores da timeline nos formatos `youtube`, `ffmetadata` ou `json`.
  - `kdenlive_undo` & `kdenlive_list_snapshots`.
- **Runtime MCP assíncrono, cancelamento real e progresso por frame:** loop stdin não-bloqueante + worker dedicado FIFO permite responder `ping`, `tools/list`, `resources/*`, `prompts/*` e `notifications/cancelled` instantaneamente, matando `melt`/`ffmpeg` imediatamente ao cancelar; progresso em tempo real no `export_video` (`percentage:`/`Current Frame:`), `generate_proxy`/`stabilize_video` (`time=`) e `render_contact_sheet`.
- **MCP Resources & Prompts nativos:** `resources/list` + `resources/read` (`kdenlive://presets`, `kdenlive://assets`) e `prompts/list` + `prompts/get` (`edit-reels`, `clean-podcast`, `cinematic-grade`).
- **Inspeção compacta & schemas JSON estritos:** `kdenlive_inspect_project` suporta `summary_only=true`, `track="V1"` e `include_entries=false`; zero propriedades vazias `{}` nos 64 schemas (`oneOf` + `enum`); `a_track`/`b_track` aceitam nomes de faixa (`"V1"`/`"V2"`); `kdenlive_add_cross_transition` suporta ping-pong `V2 -> V1`; resolução de caminhos relativos (`<mlt root>`) e detecção case-insensitive no Windows; `kdenlive_remove_track` re-ancora `auto_blend`/`auto_mix` automaticamente; CI cross-platform em `.github/workflows/ci.yml`.

## Novidades na v0.6.1 (Hardening pós-auditoria & QA)

- **Escala dB exata no filtro MLT `volume` (`level`):** corrigida a conversão linear → dB (`linear_to_db`, `-70 dB` silêncio / `0 dB` unidade) em `kdenlive_add_fade`, `kdenlive_duck_audio`, `kdenlive_normalize_audio`, `kdenlive_add_sfx`, `kdenlive_add_cross_transition` e `scale_preset_params` (validado empiricamente no `melt 7.43.0`: delta exato de `-12.0 dB` para `volume=0.25`).
- **Correção real de `avfilter.lut3d` (`av.file`) no Windows:** teste real no `melt 7.43.0` provou que o escape `C\:/...` falhava silenciosamente em `av_opt_set`/`fopen`; agora `av.file` usa caminho normalizado limpo (`C:/...`), aplicando os LUTs `.cube` de fato (com teste E2E real verificando alteração dos pixels renderizados).
- **Validação de vídeos sem faixa de áudio:** `detect_silence`, `extract_audio` e `detect_beats` detectam `has_audio=false` e retornam erro claro em vez de segmentos falsos.
- **Multi-transições & Multi-tractor GUI:** `scope_auto_blend_around` agora recorta também segmentos já divididos (`2ª+` transição) e transições GUI (`a_track="0"`); `add_track` detecta áudio mesmo quando `A1` está mutada; títulos são registrados no `main_bin`; `CDATA` escapa `]]>` com segurança.
- **GPU híbrida & VAAPI Linux:** prioridade de dGPU (NVENC/AMF) sobre Intel iGPU QSV; flags corretos de VAAPI (`-vaapi_device` + `format=nv12,hwupload`); proteção contra sobrescrita `media_path == output_path`; checagem de `status.success()` em `detect_silence`/`detect_scenes`/`analyze_audio`; cache de `detect_silence` por arquivo no `duck_audio`; cap de grid (`<= 10×10`) em filmstrip/contact sheet; `auto_link` compatível com chains da GUI por `resource`.

## Novidades na v0.6.0 (Fase 3 — Kdenlive GUI & MCP Avançado)

- **Compatibilidade multi-tractor Kdenlive GUI (23.08+ / 24.x / 26.x):** resolução de faixas, `track_tractor_index`, `inspect_json`, `set_track_state`, `remove_track`, `validate` e `auto_link` funcionam tanto em projetos planos do MCP quanto em projetos salvos pela GUI do Kdenlive (com `black_track` e sub-tractors `tractor0..N` + `playlistA`/`playlistB`).
- **Títulos nativos `kdenlivetitle`:** `kdenlive_add_title` / `kdenlive_import_subtitles` aceitam `title_engine="kdenlivetitle"` (editável no editor nativo do Kdenlive com `CDATA`), e `kdenlive_update_title` edita tanto `qtext` quanto `kdenlivetitle`.
- **Protocolo MCP moderno (`2025-06-18`):** `annotations` em todas as 57 tools (`readOnlyHint`, `destructiveHint`, `idempotentHint`, `openWorldHint`), `notifications/progress` em tempo real durante exports/proxies/contact sheets, `logging/setLevel`, e `return_image=true` retornando imagem base64 inline (`type="image"`).
- **Timeouts e portabilidade Linux/macOS:** proteção de timeout configurável (`KDENLIVE_MCP_TIMEOUT_S`) em todas as chamadas `melt`/`ffmpeg`/`ffprobe`, detecção de GPU em Linux (`lspci`) e macOS (`system_profiler`), e suporte a `h264_vaapi`/`hevc_vaapi` e `h264_videotoolbox`/`hevc_videotoolbox`.

## Novidades na v0.5.0 (Fase 2 — Produtividade & Edição Completa)

- **`kdenlive_batch_edit`**: executa múltiplas edições em memória com **1 leitura, 1 escrita atômica e rollback total** se qualquer passo falhar.
- **Sincronia A/V (`linked_tracks` / `auto_link`)**: `trim_clip`, `split_clip`, `move_clip` e `remove_clip` propagam cortes automaticamente entre vídeo e áudio pareados.
- **Simetria CRUD completa**: `kdenlive_remove_transition`, `kdenlive_update_filter`, `kdenlive_remove_marker`, `kdenlive_remove_track` (reindexa `a_track`/`b_track`), `kdenlive_set_track_state` (renomear/mutar/ocultar/bloquear) e `kdenlive_update_title`.
- **Atalhos de alto valor**: `kdenlive_add_fade` (vídeo/áudio), `kdenlive_transform_clip` (PiP, split-screen `left_half`/`right_half`, rotação e animação), `kdenlive_duck_audio` (ducking automático na música), `kdenlive_validate_project` e **exportação parcial (`in_tc`/`out_tc`)** em `kdenlive_export_video`.

## Novidades na v0.4.1 (Fase 1 — Confiabilidade & Precisão MLT)

- **Precisão exata de frames (zero off-by-one):** `add_clip`, `trim_clip`, `split_clip`, `remove_clip` (`ripple=false`) e `apply_ken_burns` usam semântica inclusiva/exclusiva exata de frames inteiros.
- **Rotação de vídeo vertical & VFR:** `probe_media` extrai `rotation` / `effective_width` / `effective_height` e `auto_project_from_media` prioriza `avg_frame_rate` válido (evitando `90000/1` em vídeos VFR).
- **`kdenlive_add_keyframes` relativo ao clipe:** soma automaticamente o frame `in` do clipe e mantém o último keyframe ativo até o fim (com `clip_to_keyframes=false` por padrão).
- **`kdenlive_add_cross_transition` corrigido:** ajusta o `auto_blend` (`qtblend`) fora da janela da transição `luma`, valida sobreposições na faixa destino e opcionalmente inclui áudio com fade-in.
- **`kdenlive_import_subtitles` sem drift** em legendas sobrepostas e **`kdenlive_auto_cut_silence`** com `replace_track=true` + fechamento de silêncio no EOF.
- **Escrita atômica do `.kdenlive` + preservação de `CDATA`** (`kdenlivetitle`), cache em memória de ambiente/filtros com timeout de proteção e `movflags=+faststart` restrito a MP4/MOV.
- **Automação de build & sync:** script `scripts/build-and-sync.ps1` para testar, compilar `bin/kdenlive-mcp.exe` e sincronizar o plugin instalado preservando `mcp_config.json`.

## Novidades na v0.4.0 (baseadas no benchmark 60 fps)

- **`kdenlive_render_contact_sheet` paralelo** (até 4 workers `melt` simultâneos via `std::thread::scope`).
- **`kdenlive_normalize_audio`**: analisa via EBU R128 e aplica ganho seguro em 1 chamada (evita clipping e erros de `avfilter.loudnorm`).
- **`kdenlive_add_cross_transition`**: cria transição real A/B (`luma` dissolve/wipe/iris ou `qtblend`) com sobreposição automática entre `V1` e `V2`.
- **`clamp_to_video=true` também em `kdenlive_add_overlay`** (além de `kdenlive_add_sfx`), evitando frames vazios/quadriculados após `V1`.
- **`filter_details`** em `kdenlive_inspect_project` (expõe `id`, `service`, `in`, `out` de cada filtro).
- **Perguntas objetivas em pedidos ambíguos:** instrução explícita em `SKILL.md` e no `instructions` oficial do handshake `initialize`.
- **`real_time=-1` e `threads=0`** adicionados em `kdenlive_export_video`.
