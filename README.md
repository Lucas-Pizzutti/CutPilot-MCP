# Kdenlive Plugin — Motor Nativo em Rust (`kdenlive-mcp.exe` v0.10.0)

Plugin global para o Antigravity criar, editar, analisar, pré-visualizar e exportar projetos **Kdenlive** (`.kdenlive` / MLT XML) usando um **binário nativo em Rust** (zero dependência de Python em tempo de execução), com ponte integrada **EffectCraft Motion Graphics** (Dynamic Link open-source editável com canal alpha ProRes 4444 RGBA, templates `.ecproj`/`.ectemplate`, cache por hash, workflow Draft → Master, stingers, sync em lote e suporte Dual-MCP) e **Sistema Unificado de Bibliotecas Locais e Provedores Externos Opcionais v0.10.0**.

## Requisitos

- **Binário MCP:** compilado em `bin/kdenlive-mcp.exe` (Windows x86_64 nativo, zero dependência de Python/Rust em runtime).
- **Kdenlive** (inclui `melt.exe`, `ffmpeg.exe` e `ffprobe.exe` na pasta `bin/`):
  ```powershell
  winget install KDE.Kdenlive
  ```
- **EffectCraft** *(opcional, para motion graphics animados RGBA e modo Dual-MCP)*: detectado automaticamente em `EFFECTCRAFT_CLI`, `PATH`, `%LOCALAPPDATA%\Programs\ArtCraft\EffectCraft`, `%LOCALAPPDATA%\EffectCraft` ou `C:\Program Files\ArtCraft\EffectCraft`.

## Estrutura

- `bin/kdenlive-mcp.exe`: executável release em Rust (`opt-level = 3`, `lto = "thin"`, `strip = true`).
- `server-rs/`: código-fonte completo (`main.rs`, `effects.rs`, `effectcraft.rs`, `effectcraft_lifecycle.rs`, `library/`, `env.rs`, `timecode.rs`, `mlt.rs`, `phase2.rs`, `phase3_features.rs`, `media.rs`, `tools.rs`, `error.rs`) + testes E2E (`tests/e2e_mcp.rs`).
- `assets/`: biblioteca local reutilizável de efeitos (sem bordas pretas):
  - `presets.json`: 16 presets curados de cor, VFX e áudio.
  - `luts/`: 6 LUTs 3D `.cube` (33×33×33).
  - `lumas/`: 5 máscaras `.pgm` para transições wipe/iris.
  - `overlays/`: 3 overlays prontos em fundo preto para blend `Screen`/`Plus`.
  - `sfx/`: 5 efeitos sonoros 48 kHz estéreo (boom, whoosh, chime, riser, pad).
  - `motion/`: biblioteca EffectCraft com templates `.ecproj` (`lower_third_modern`, `title_kinetic_hero`, `callout_badge`), templates paramétricos reutilizáveis `*.ectemplate` e `catalog.json` (catálogo de templates, camadas e parâmetros exposto via `kdenlive://motion-catalog`).
- `mcp_config.json`: configuração **portável** do servidor `kdenlive` (`"./bin/kdenlive-mcp.exe"`, sem caminhos pessoais hardcoded).
- `scripts/build-and-sync.ps1`: compila, testa, sincroniza `bin/`, `assets/` (incluindo `assets/motion/*.ecproj`, `*.ectemplate` e `catalog.json`) e `skills/` para o plugin instalado, limpa backups `.old` desbloqueados e opcionalmente configura o servidor paralelo `effectcraft` (`-ConfigureEffectCraft`).
- `skills/kdenlive/SKILL.md`: fluxo de trabalho recomendado (inclui perguntas objetivas em pedidos ambíguos, matriz de decisão Dual-MCP `kdenlive_kdenlive` vs `kdenlive_effectcraft` e workflow Draft → Master).

## Configuração Dual-MCP (Habilitar servidor paralelo `effectcraft`)

O `mcp_config.json` do repositório permanece propositalmente portável (`"./bin/kdenlive-mcp.exe"`). Para habilitar também o servidor MCP nativo do **EffectCraft** (`effectcraft-cli mcp --headless --gpu`) no plugin instalado do Antigravity com sandbox seguro:

```powershell
# Compila, testa, sincroniza o plugin e configura Dual-MCP (kdenlive + effectcraft)
.\scripts\build-and-sync.ps1 -ConfigureEffectCraft

# Opcional: adicionar pastas extras de saída ou leitura autorizadas para o EffectCraft
.\scripts\build-and-sync.ps1 -ConfigureEffectCraft -ExtraWriteRoots "D:\Projetos\Videos" -ExtraReadRoots "D:\Assets"
```

O que `-ConfigureEffectCraft` faz com segurança:
1. Localiza automaticamente `effectcraft-cli.exe` (`$env:EFFECTCRAFT_CLI`, `PATH`, `%LOCALAPPDATA%\Programs\ArtCraft\EffectCraft`, `%LOCALAPPDATA%\EffectCraft` ou `C:\Program Files\ArtCraft\EffectCraft`).
2. Cria backup `mcp_config.json.bak` antes de alterar o `mcp_config.json` do plugin instalado.
3. Configura roots seguros (`--automation-write-root` para `<RepoRoot>/edits`, `<UserProfile>/Videos`, `<Temp>` + `-ExtraWriteRoots` e `--automation-read-root` para `<UserProfile>`, `-ExtraReadRoots` e bibliotecas habilitadas em `~/.kdenlive-mcp/libraries.json`), **nunca** expondo a raiz do código-fonte (`C:/Kdenlive-MCP`) como `--automation-write-root`.
4. Sem `-ConfigureEffectCraft`, o script continua preservando integralmente o `mcp_config.json` local do plugin.

## 81 ferramentas disponíveis

- **Ambiente e presets (2):** `kdenlive_check_environment`, `kdenlive_list_presets`
- **Projeto, validação, histórico e batch (13):** `kdenlive_create_project` (suporta `match_media`), `kdenlive_auto_project_from_media`, `kdenlive_inspect_project` (suporta `summary_only`, `track`, `include_entries`), `kdenlive_validate_project`, `kdenlive_batch_edit` (transação atômica com rollback), `kdenlive_undo`, `kdenlive_list_snapshots`, `kdenlive_add_track`, `kdenlive_remove_track`, `kdenlive_set_track_state`, `kdenlive_add_marker`, `kdenlive_remove_marker`, `kdenlive_export_chapters`
- **Mídia, proxies e análise (11):** `kdenlive_probe_media` (inclui rotação/dimensões efetivas), `kdenlive_probe_batch`, `kdenlive_import_media`, `kdenlive_detect_silence`, `kdenlive_detect_scenes`, `kdenlive_analyze_audio`, `kdenlive_normalize_audio`, `kdenlive_detect_beats`, `kdenlive_generate_proxy`, `kdenlive_swap_proxy`, `kdenlive_stabilize_video`
- **Edição de timeline com `linked_tracks`/`auto_link` A/V (7):** `kdenlive_add_clip`, `kdenlive_trim_clip`, `kdenlive_split_clip`, `kdenlive_move_clip`, `kdenlive_remove_clip`, `kdenlive_add_gap`, `kdenlive_auto_cut_silence`
- **Biblioteca de efeitos e assets (7):** `kdenlive_list_effects`, `kdenlive_inspect_effect`, `kdenlive_list_assets`, `kdenlive_apply_effect_preset`, `kdenlive_apply_lut`, `kdenlive_add_overlay`, `kdenlive_add_sfx`
- **Texto, legendas, VFX, movimento, áudio e transições (17):** `kdenlive_add_title`, `kdenlive_update_title`, `kdenlive_import_subtitles`, `kdenlive_add_styled_subtitles` (ASS Reels/Shorts/Cinema/Karaoke), `kdenlive_add_chroma_key` (chroma key + despill), `kdenlive_add_filter`, `kdenlive_update_filter`, `kdenlive_remove_filter`, `kdenlive_add_keyframes`, `kdenlive_apply_ken_burns`, `kdenlive_add_fade`, `kdenlive_transform_clip` (PiP/split-screen), `kdenlive_duck_audio` (ducking automático), `kdenlive_add_speed`, `kdenlive_add_transition` (aceita índice ou nome de faixa), `kdenlive_remove_transition`, `kdenlive_add_cross_transition` (incl. ping-pong `V2 -> V1`)
- **Operações rápidas FFmpeg e saída (7):** `kdenlive_lossless_cut`, `kdenlive_extract_audio`, `kdenlive_render_preview`, `kdenlive_render_contact_sheet`, `kdenlive_generate_filmstrip`, `kdenlive_export_video` (GPU QSV/NVENC/AMF/VAAPI/VideoToolbox + exportação parcial `in_tc`/`out_tc`), `kdenlive_open_in_app`
- **Ponte EffectCraft Motion Graphics — Dynamic Link editável (9):**
  - `kdenlive_inspect_effectcraft`: inspeciona composições, camadas e propriedades via `effectcraft-cli`.
  - `kdenlive_render_effectcraft`: renderiza templates `assets/motion/`, `.ecproj`, `.ectemplate`, `builtin:<id>` ou scripts JSX em ProRes 4444 RGBA (`format="prores"` recomendado para alpha confiável no MLT) ou prévia PNG inline (`preview_times_s` + `return_image=true`).
  - `kdenlive_add_motion_graphic`: renderiza com cache por hash em `.<projeto>.motion_cache/`, suporta `fit_mode="auto"` e `quality="draft"`/`"best"`, e insere direto em `V2+` no FPS exato do projeto com metadados editáveis.
  - `kdenlive_list_motion_graphics`: lista todos os motion graphics inseridos no `.kdenlive`, seus parâmetros, qualidade (`draft`/`best`) e arquivos em cache.
  - `kdenlive_update_motion_graphic`: edita textos/propriedades ou promove Draft → Master (`quality="best"`, `resolution="full"`) in-place preservando a timeline.
  - `kdenlive_clean_motion_cache`: limpa arquivos órfãos ou expirados de `.<projeto>.motion_cache/` (com suporte a `dry_run`).
  - `kdenlive_add_stinger_transition`: insere transição stinger animada com transparência sincronizada ao ponto de corte entre clipes.
  - `kdenlive_sync_motion_graphics`: posiciona motion graphics em lote a partir de marcadores (`markers`), batidas (`beats`) ou legendas (`subtitles`).
  - `kdenlive_create_effectcraft_template`: empacota composições/scripts em templates `.ectemplate` reutilizáveis.
- **Bibliotecas Locais, Sandbox EffectCraft & Provedores Externos Opcionais (8):**
  - `kdenlive_add_library` / `kdenlive_remove_library`: registra ou remove pastas locais de assets em `~/.kdenlive-mcp/libraries.json` (13 categorias com varredura recursiva, auto-tags e suporte a `library.json` / `KDENLIVE_LIBRARY_PATHS`; nunca apaga arquivos do disco).
  - `kdenlive_list_libraries` / `kdenlive_search_library` / `kdenlive_sync_library`: lista bibliotecas ativas (incluindo pastas nativas do Kdenlive/EffectCraft), busca ranqueada/paginada por texto, categoria, tag, extensão ou proporção e reindexa o cache incremental JSON.
  - `kdenlive_stage_asset`: faz staging seguro (`hard_link` no mesmo volume ou cópia deduplicada preservando texturas/buffers de `.gltf`) para uso no servidor MCP sandboxed do EffectCraft.
  - `kdenlive_fetch_asset`: busca/baixa assets de provedores oficiais *zero-auth* opt-in (**desligados por padrão** em `libraries.json`: `kde_store`, `polyhaven`, `ambientcg`, `fontsource`, `openverse`, `noto_lottie`), com allowlist HTTPS em todos os redirects, validação por magic bytes, filtro comercial padrão e sidecar `.meta.json`.
  - `kdenlive_export_credits`: gera `CREDITS.md` e `credits.json` automaticamente separando atribuições obrigatórias de domínio público (`CC0`/`OFL`).

## MCP Resources & Prompts

- **Resources (`resources/list`, `resources/read`):**
  - `kdenlive://presets` — presets de projeto e exportação.
  - `kdenlive://assets` — LUTs, lumas, overlays, SFX, presets de efeitos, modelos 3D, Lottie, fontes, títulos e motion templates de todas as bibliotecas ativas.
  - `kdenlive://libraries` — registro de bibliotecas locais, pastas nativas Kdenlive/EffectCraft, diagnóstico de sandbox e status dos provedores externos.
  - `kdenlive://motion-catalog` — catálogo completo de templates `assets/motion/` (`.ecproj`, `.ectemplate`, `catalog.json`) e `builtin:*` com nomes exatos de camadas (ex.: `callout_badge` usa `Label`/`Value`).
  - `kdenlive://effectcraft-jsx-cookbook` — receitas prontas de scripts JSX com `KDENLIVE_WIDTH`, `KDENLIVE_HEIGHT`, `KDENLIVE_FPS` e `KDENLIVE_DURATION`.
- **Prompts (`prompts/list`, `prompts/get`):**
  - `edit-reels`, `clean-podcast`, `cinematic-grade`, `motion-graphics`, `youtube-graphics-pack`, `reels-viral-graphics`.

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
