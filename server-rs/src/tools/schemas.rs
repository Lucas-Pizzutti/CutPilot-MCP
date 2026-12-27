use crate::effectcraft::effectcraft_tool_schemas;
use crate::effectcraft_lifecycle::effectcraft_lifecycle_tool_schemas;
use crate::phase2::phase2_tool_schemas;
use crate::phase3_features::phase3_tool_schemas;
use serde_json::{json, Value};

pub fn list_tools() -> Value {
    let tc_schema = json!({ "oneOf": [{ "type": "number" }, { "type": "string" }] });
    let hw_enum = json!([
        "auto",
        "qsv",
        "nvenc",
        "amf",
        "vaapi",
        "videotoolbox",
        "cpu"
    ]);
    let mut tools = match json!([
        {
            "name": "kdenlive_check_environment",
            "description": "Detecta Kdenlive, melt, ffmpeg, ffprobe, GPUs e encoders de hardware (Intel QSV / NVIDIA NVENC / AMD AMF / VAAPI / VideoToolbox) no sistema (resultado em cache; passe refresh=true para revalidar).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "refresh": { "type": "boolean", "default": false }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "kdenlive_list_presets",
            "description": "Lista presets prontos de projeto (1080p, 4K, Reels 9:16, 1:1, Cinema) e de exportação.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "kdenlive_create_project",
            "description": "Cria um novo projeto .kdenlive (MLT XML) com preset ou perfil customizado, faixas V/A e composições automáticas. Regra padrão: mantenha resolução, aspect ratio e FPS originais do vídeo (obtidos via kdenlive_probe_media), salvo pedido explícito do usuário.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "preset": { "type": "string", "description": "Ex.: youtube_1080p30, youtube_4k60, reels_1080x1920_30, cinema_1080p24." },
                    "match_media": { "type": "string", "description": "Caminho de um vídeo para copiar automaticamente resolução, aspect ratio e FPS originais." },
                    "width": { "type": "integer" },
                    "height": { "type": "integer" },
                    "fps_num": { "type": "integer" },
                    "fps_den": { "type": "integer" },
                    "colorspace": { "type": "integer", "default": 709 },
                    "profile_description": { "type": "string" },
                    "video_tracks": { "type": "integer", "default": 2 },
                    "audio_tracks": { "type": "integer", "default": 2 },
                    "overwrite": { "type": "boolean", "default": false }
                },
                "required": ["project_path"]
            }
        },
        {
            "name": "kdenlive_inspect_project",
            "description": "Inspeciona um projeto .kdenlive: profile, bin, mídias faltando no disco, faixas, clipes, filtros, transições e marcadores. Use summary_only=true ou track='V1' para economizar tokens em projetos longos.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "summary_only": { "type": "boolean", "default": false, "description": "Quando true, retorna visão compacta (contagens por faixa/bin/transições sem listar cada entrada)." },
                    "track": { "type": "string", "description": "Filtra a inspeção para apenas uma faixa (ex.: 'V1', 'A1', 'track_v1')." },
                    "include_entries": { "type": "boolean", "description": "Controla se o array de clipes/entradas de cada faixa é retornado (padrão: !summary_only)." }
                },
                "required": ["project_path"]
            }
        },
        {
            "name": "kdenlive_add_track",
            "description": "Adiciona uma nova faixa de vídeo ou áudio ao projeto e conecta automaticamente ao tractor principal.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "name": { "type": "string" },
                    "is_audio": { "type": "boolean", "default": false }
                },
                "required": ["project_path", "name"]
            }
        },
        {
            "name": "kdenlive_add_marker",
            "description": "Adiciona um marcador/guia (capítulo ou anotação) na timeline do projeto .kdenlive.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "time_tc": { "oneOf": [{ "type": "number" }, { "type": "string" }], "description": "Timestamp (segundos, 'HH:MM:SS.mmm' ou '120f')." },
                    "comment": { "type": "string" },
                    "category": { "type": "integer", "default": 0 }
                },
                "required": ["project_path", "time_tc", "comment"]
            }
        },
        {
            "name": "kdenlive_probe_media",
            "description": "Lê metadados completos (duração, resolução, fps, codecs, áudio) de um arquivo via ffprobe.",
            "inputSchema": {
                "type": "object",
                "properties": { "media_path": { "type": "string" } },
                "required": ["media_path"]
            }
        },
        {
            "name": "kdenlive_probe_batch",
            "description": "Analisa vários arquivos de mídia em paralelo usando threads nativas em Rust.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media_paths": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["media_paths"]
            }
        },
        {
            "name": "kdenlive_import_media",
            "description": "Importa vídeo, áudio ou imagem para o bin do projeto .kdenlive.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "media_path": { "type": "string" },
                    "duration_seconds": { "type": "number" },
                    "producer_id": { "type": "string" }
                },
                "required": ["project_path", "media_path"]
            }
        },
        {
            "name": "kdenlive_detect_silence",
            "description": "Detecta silêncios e segmentos de fala (com padding configurável) via ffmpeg silencedetect.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media_path": { "type": "string" },
                    "noise_db": { "type": "number", "default": -35.0 },
                    "min_duration": { "type": "number", "default": 0.5 },
                    "padding_s": { "type": "number", "default": 0.08 },
                    "micro_fade_ms": { "type": "number", "default": 0.0, "minimum": 0.0, "maximum": 500.0, "description": "Opcional: duração em milissegundos (ex.: 20) de micro-fade-in/out em cada corte de áudio para eliminar cliques/estalos." }
                },
                "required": ["media_path"]
            }
        },
        {
            "name": "kdenlive_detect_scenes",
            "description": "Detecta cortes/mudanças de cena automaticamente em um vídeo via ffmpeg.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media_path": { "type": "string" },
                    "threshold": { "type": "number", "default": 0.3 }
                },
                "required": ["media_path"]
            }
        },
        {
            "name": "kdenlive_generate_proxy",
            "description": "Gera um proxy leve em resolução reduzida (com aceleração por GPU quando disponível).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media_path": { "type": "string" },
                    "output_path": { "type": "string" },
                    "width": { "type": "integer", "default": 960 },
                    "hw_accel": { "type": "string", "enum": hw_enum, "default": "auto", "description": "auto | qsv | nvenc | amf | vaapi | videotoolbox | cpu" }
                },
                "required": ["media_path", "output_path"]
            }
        },
        {
            "name": "kdenlive_add_clip",
            "description": "Insere um clipe numa faixa (V1, V2, A1, A2...), importando a mídia automaticamente se necessário.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string", "default": "V1" },
                    "producer_id": { "type": "string" },
                    "media_path": { "type": "string" },
                    "in_tc": { "oneOf": [{ "type": "number" }, { "type": "string" }], "default": 0 },
                    "out_tc": tc_schema,
                    "duration": tc_schema,
                    "position_tc": tc_schema
                },
                "required": ["project_path"]
            }
        },
        {
            "name": "kdenlive_trim_clip",
            "description": "Altera os pontos in/out de um clipe existente em uma faixa (preserva contagem exata de frames; suporta sincronia A/V via linked_tracks ou auto_link).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string" },
                    "entry_index": { "type": "integer" },
                    "in_tc": tc_schema,
                    "out_tc": tc_schema,
                    "linked_tracks": { "type": "array", "items": { "type": "string" }, "description": "Faixas vinculadas para aplicar o mesmo trim (ex.: ['A1'])." },
                    "auto_link": { "type": "boolean", "default": false, "description": "Se true, detecta automaticamente o par A/V correspondente e aplica o mesmo trim." }
                },
                "required": ["project_path", "track", "entry_index"]
            }
        },
        {
            "name": "kdenlive_split_clip",
            "description": "Divide um clipe em dois num timestamp específico preservando os filtros nos dois lados (suporta sincronia A/V via linked_tracks ou auto_link).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string" },
                    "entry_index": { "type": "integer" },
                    "split_at": { "oneOf": [{ "type": "number" }, { "type": "string" }], "description": "Timestamp de corte (relativo ao clipe por padrão)." },
                    "relative_to_clip": { "type": "boolean", "default": true },
                    "linked_tracks": { "type": "array", "items": { "type": "string" } },
                    "auto_link": { "type": "boolean", "default": false }
                },
                "required": ["project_path", "track", "entry_index", "split_at"]
            }
        },
        {
            "name": "kdenlive_move_clip",
            "description": "Move um clipe para outra posição ou outra faixa (suporta linked_tracks/auto_link ao reordenar na mesma faixa).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "from_track": { "type": "string" },
                    "to_track": { "type": "string" },
                    "entry_index": { "type": "integer" },
                    "to_index": { "type": "integer" },
                    "linked_tracks": { "type": "array", "items": { "type": "string" } },
                    "auto_link": { "type": "boolean", "default": false }
                },
                "required": ["project_path", "from_track", "entry_index"]
            }
        },
        {
            "name": "kdenlive_remove_clip",
            "description": "Remove um clipe ou blank de uma faixa (ripple=true puxa os seguintes; ripple=false deixa blank; suporta linked_tracks/auto_link).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string" },
                    "entry_index": { "type": "integer" },
                    "ripple": { "type": "boolean", "default": true },
                    "linked_tracks": { "type": "array", "items": { "type": "string" } },
                    "auto_link": { "type": "boolean", "default": false }
                },
                "required": ["project_path", "track", "entry_index"]
            }
        },
        {
            "name": "kdenlive_add_gap",
            "description": "Insere um espaço vazio (<blank>) em uma faixa.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string" },
                    "duration": tc_schema,
                    "at_index": { "type": "integer" }
                },
                "required": ["project_path", "track", "duration"]
            }
        },
        {
            "name": "kdenlive_auto_cut_silence",
            "description": "Detecta silêncios no vídeo e monta automaticamente a timeline já cortada apenas com os segmentos de fala.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "media_path": { "type": "string" },
                    "track": { "type": "string", "default": "V1" },
                    "also_audio_track": { "type": "string" },
                    "replace_track": { "type": "boolean", "default": true, "description": "Limpa clipes existentes na(s) faixa(s) antes de inserir os trechos cortados (evita duplicação após auto_project_from_media)." },
                    "noise_db": { "type": "number", "default": -35.0 },
                    "min_duration": { "type": "number", "default": 0.5 },
                    "padding_s": { "type": "number", "default": 0.08 },
                    "micro_fade_ms": { "type": "number", "default": 0.0, "minimum": 0.0, "maximum": 500.0, "description": "Opcional: duração em milissegundos (ex.: 20) de micro-fade-in/out em cada corte de áudio para eliminar cliques/estalos." }
                },
                "required": ["project_path", "media_path"]
            }
        },
        {
            "name": "kdenlive_add_title",
            "description": "Cria um clipe de texto/título (MLT qtext ou kdenlivetitle nativo editável na GUI) e insere em uma faixa (padrão V2).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "text": { "type": "string" },
                    "track": { "type": "string", "default": "V2" },
                    "position_tc": tc_schema,
                    "duration": { "oneOf": [{ "type": "number" }, { "type": "string" }], "default": 4.0 },
                    "font_size": { "type": "integer", "default": 64 },
                    "font_family": { "type": "string", "default": "Sans" },
                    "color": { "type": "string", "default": "#FFFFFFFF" },
                    "bg_color": { "type": "string", "default": "#00000000" },
                    "outline": { "type": "integer", "default": 3 },
                    "outline_color": { "type": "string", "default": "#FF000000" },
                    "halign": { "type": "string", "enum": ["left", "center", "right"], "default": "center" },
                    "valign": { "type": "string", "enum": ["top", "middle", "center", "bottom"], "default": "bottom" },
                    "title_engine": { "type": "string", "enum": ["qtext", "kdenlivetitle"], "default": "qtext", "description": "qtext (rápido/universal) ou kdenlivetitle (editável no editor de títulos do Kdenlive GUI)." }
                },
                "required": ["project_path", "text"]
            }
        },
        {
            "name": "kdenlive_import_subtitles",
            "description": "Importa um arquivo .srt (parser nativo em Rust) e cria legendas sincronizadas numa faixa de vídeo.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "srt_path": { "type": "string" },
                    "track": { "type": "string", "default": "V2" },
                    "font_size": { "type": "integer", "default": 48 },
                    "font_family": { "type": "string", "default": "Sans" },
                    "color": { "type": "string", "default": "#FFFFFFFF" },
                    "bg_color": { "type": "string", "default": "#80000000" },
                    "outline": { "type": "integer", "default": 2 },
                    "outline_color": { "type": "string", "default": "#FF000000" },
                    "title_engine": { "type": "string", "enum": ["qtext", "kdenlivetitle"], "default": "qtext", "description": "qtext ou kdenlivetitle." }
                },
                "required": ["project_path", "srt_path"]
            }
        },
        {
            "name": "kdenlive_add_filter",
            "description": "Adiciona um filtro/efeito MLT (volume, brightness, fadein, fadeout, avfilter.*) a um clipe ou faixa inteira. Regra padrão: não adicione bordas pretas/letterbox (ex.: frei0r.letterb0xed, pad/crop com barras), salvo pedido explícito do usuário.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string" },
                    "mlt_service": { "type": "string" },
                    "entry_index": { "type": "integer" },
                    "params": { "type": "object" },
                    "in_tc": tc_schema,
                    "out_tc": tc_schema,
                    "allow_letterbox": { "type": "boolean", "default": false, "description": "Defina true somente quando o usuário pedir bordas pretas explicitamente." }
                },
                "required": ["project_path", "track", "mlt_service"]
            }
        },
        {
            "name": "kdenlive_add_speed",
            "description": "Adiciona um clipe com velocidade alterada (timewarp) — ex.: 2.0x acelerado ou 0.5x câmera lenta.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "media_path": { "type": "string" },
                    "speed": { "type": "number", "default": 1.5 },
                    "track": { "type": "string", "default": "V1" },
                    "position_tc": tc_schema
                },
                "required": ["project_path", "media_path"]
            }
        },
        {
            "name": "kdenlive_add_transition",
            "description": "Adiciona uma transição MLT (luma, mix, qtblend) entre duas faixas do tractor principal (aceita índice inteiro ou nome da faixa como 'V1'/'V2', e suporta luma_name de assets/lumas/).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "mlt_service": { "type": "string", "default": "luma" },
                    "a_track": { "oneOf": [{ "type": "integer" }, { "type": "string" }], "description": "Índice da faixa no tractor ou nome/ID da faixa (ex.: 0 ou 'V1')." },
                    "b_track": { "oneOf": [{ "type": "integer" }, { "type": "string" }], "description": "Índice da faixa no tractor ou nome/ID da faixa (ex.: 1 ou 'V2')." },
                    "in_tc": tc_schema,
                    "out_tc": tc_schema,
                    "luma_name": { "type": "string", "description": "Máscara wipe de assets/lumas/ (ex.: iris_circle_soft, wipe_diagonal_soft)." },
                    "assets_dir": { "type": "string" },
                    "params": { "type": "object" }
                },
                "required": ["project_path", "a_track", "b_track", "in_tc", "out_tc"]
            }
        },
        {
            "name": "kdenlive_lossless_cut",
            "description": "Corte instantâneo sem reencodar (ffmpeg -c copy) e sem perda de qualidade.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media_path": { "type": "string" },
                    "output_path": { "type": "string" },
                    "start_tc": { "oneOf": [{ "type": "number" }, { "type": "string" }], "default": 0 },
                    "end_tc": tc_schema
                },
                "required": ["media_path", "output_path"]
            }
        },
        {
            "name": "kdenlive_extract_audio",
            "description": "Extrai áudio de um vídeo (ex.: WAV 16kHz mono para transcrição/Whisper, FLAC, MP3 ou AAC).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media_path": { "type": "string" },
                    "output_path": { "type": "string" },
                    "format": { "type": "string", "enum": ["wav", "flac", "mp3", "aac", "m4a"], "default": "wav" },
                    "sample_rate": { "type": "integer", "default": 16000 },
                    "mono": { "type": "boolean", "default": true }
                },
                "required": ["media_path", "output_path"]
            }
        },
        {
            "name": "kdenlive_render_preview",
            "description": "Renderiza um frame PNG de pré-visualização da timeline do projeto usando melt (opcionalmente retornando imagem inline em base64 com return_image=true).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "output_path": { "type": "string" },
                    "time_tc": { "oneOf": [{ "type": "number" }, { "type": "string" }], "default": 0 },
                    "compare_raw": { "type": "boolean", "default": false, "description": "Se true, renderiza comparação dividida Antes (esquerda, sem filtros) vs. Depois (direita, com filtros/grade)." },
                    "split_position": { "type": "number", "default": 0.5, "minimum": 0.1, "maximum": 0.9, "description": "Posição horizontal da linha divisória quando compare_raw=true (padrão: 0.5)." },
                    "return_image": { "type": "boolean", "default": false, "description": "Quando true, inclui também a imagem renderizada inline em base64 (type='image', até 4 MB) na resposta MCP." }
                },
                "required": ["project_path", "output_path"]
            }
        },
        {
            "name": "kdenlive_generate_filmstrip",
            "description": "Gera um mosaico (contact sheet) de frames distribuídos ao longo de um vídeo via ffmpeg (opcionalmente retornando imagem inline em base64 com return_image=true).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media_path": { "type": "string" },
                    "output_path": { "type": "string" },
                    "cols": { "type": "integer", "default": 4 },
                    "rows": { "type": "integer", "default": 3 },
                    "thumb_width": { "type": "integer", "default": 320 },
                    "return_image": { "type": "boolean", "default": false, "description": "Quando true, inclui também a imagem renderizada inline em base64 (type='image', até 4 MB) na resposta MCP." }
                },
                "required": ["media_path", "output_path"]
            }
        },
        {
            "name": "kdenlive_export_video",
            "description": "Exporta o projeto .kdenlive via melt com preset e aceleração automática de GPU (Intel QSV / NVENC / AMF / Linux VAAPI / macOS VideoToolbox) + fallback CPU, progresso em tempo real e suporte a intervalo parcial (in_tc/out_tc).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "output_path": { "type": "string" },
                    "soft_sub_track":{"type":"string","description":"Caminho de arquivo SRT ou ASS separado para muxing."},
                    "preset": { "type": "string", "description": "youtube_1080p, youtube_4k, reels_vertical, fast_preview, high_quality, hevc_compact, webm_vp9." },
                    "hw_accel": { "type": "string", "enum": hw_enum, "default": "auto", "description": "auto | qsv | nvenc | amf | vaapi | videotoolbox | cpu" },
                    "vcodec": { "type": "string" },
                    "acodec": { "type": "string" },
                    "crf": { "type": "integer" },
                    "encoder_preset": { "type": "string" },
                    "audio_bitrate": { "type": "string" },
                    "pix_fmt": { "type": "string", "description": "Pixel format opcional (padrão yuv420p; ex.: yuv420p10le para 10-bit)." },
                    "in_tc": { "oneOf": [{ "type": "number" }, { "type": "string" }], "description": "Opcional: início do trecho a exportar (exportação parcial sem alterar o projeto)." },
                    "out_tc": { "oneOf": [{ "type": "number" }, { "type": "string" }], "description": "Opcional: fim do trecho a exportar." }
                },
                "required": ["project_path", "output_path"]
            }
        },
        {
            "name": "kdenlive_open_in_app",
            "description": "Abre o projeto .kdenlive diretamente no app gráfico do Kdenlive.",
            "inputSchema": {
                "type": "object",
                "properties": { "project_path": { "type": "string" } },
                "required": ["project_path"]
            }
        },
        {
            "name": "kdenlive_auto_project_from_media",
            "description": "Cria um projeto .kdenlive já espelhando exatamente resolução, aspect ratio e FPS do vídeo original e insere o clipe em V1 (e A1 se tiver áudio).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "media_path": { "type": "string" },
                    "video_tracks": { "type": "integer", "default": 2 },
                    "audio_tracks": { "type": "integer", "default": 2 },
                    "overwrite": { "type": "boolean", "default": false }
                },
                "required": ["project_path", "media_path"]
            }
        },
        {
            "name": "kdenlive_list_effects",
            "description": "Lista e busca entre os 600+ filtros reais instalados no melt (em cache; passe refresh=true para recarregar) e relata suporte a lut3d/lv2/movit.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Filtro por substring (ex.: glow, blur, shift, echo, color)." },
                    "category": { "type": "string", "enum": ["all", "avfilter", "frei0r", "mlt", "sox", "ladspa", "lv2", "movit"], "default": "all", "description": "all | avfilter | frei0r | mlt | sox | ladspa | lv2 | movit" },
                    "limit": { "type": "integer", "default": 100 },
                    "refresh": { "type": "boolean", "default": false }
                }
            }
        },
        {
            "name": "kdenlive_inspect_effect",
            "description": "Inspeciona os parâmetros exatos (identifier, type, default, min, max) de qualquer filtro MLT/Frei0r/avfilter diretamente no melt.",
            "inputSchema": {
                "type": "object",
                "properties": { "mlt_service": { "type": "string" } },
                "required": ["mlt_service"]
            }
        },
        {
            "name": "kdenlive_list_assets",
            "description": "Lista a biblioteca local assets/ do MCP: presets de efeitos (presets.json), LUTs .cube/.3dl, overlays, máscaras luma (.pgm/.png) e SFX.",
            "inputSchema": {
                "type": "object",
                "properties": { "assets_dir": { "type": "string" } }
            }
        },
        {
            "name": "kdenlive_apply_effect_preset",
            "description": "Aplica um preset curado de múltiplos filtros de assets/presets.json (sem bordas pretas) a um clipe ou faixa inteira, com intensidade ajustável.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "preset_name": { "type": "string" },
                    "track": { "type": "string", "default": "V1" },
                    "entry_index": { "type": "integer" },
                    "intensity": { "type": "number", "default": 1.0 },
                    "in_tc": tc_schema,
                    "out_tc": tc_schema,
                    "assets_dir": { "type": "string" }
                },
                "required": ["project_path", "preset_name"]
            }
        },
        {
            "name": "kdenlive_apply_lut",
            "description": "Aplica um LUT 3D (.cube/.3dl) de assets/luts/ ou caminho externo via avfilter.lut3d, formatando caminhos Windows automaticamente.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "lut": { "type": "string", "description": "Nome curto (ex.: teal_and_gold) ou caminho completo .cube/.3dl." },
                    "track": { "type": "string", "default": "V1" },
                    "entry_index": { "type": "integer" },
                    "interp": { "type": "string", "enum": ["nearest", "trilinear", "tetrahedral", "pyramid", "prism"], "default": "tetrahedral" },
                    "in_tc": tc_schema,
                    "out_tc": tc_schema,
                    "assets_dir": { "type": "string" }
                },
                "required": ["project_path", "lut"]
            }
        },
        {
            "name": "kdenlive_add_overlay",
            "description": "Adiciona um overlay de assets/overlays/ ou arquivo externo em V2 (ou outra faixa) configurando automaticamente blend mode (screen, plus/add, overlay, multiply, lighten) e opacidade.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "overlay": { "type": "string" },
                    "track": { "type": "string", "default": "V2" },
                    "base_track": { "type": "string", "default": "V1" },
                    "blend_mode": { "type": "string", "enum": ["normal", "sourceover", "over", "plus", "add", "additive", "multiply", "screen", "overlay", "darken", "lighten", "softlight", "hardlight"], "default": "screen" },
                    "opacity": { "type": "number", "default": 1.0 },
                    "position_tc": tc_schema,
                    "duration": tc_schema,
                    "clamp_to_video": { "type": "boolean", "default": true, "description": "Corta automaticamente o overlay no fim da faixa base para evitar sobra/frames vazios." },
                    "assets_dir": { "type": "string" }
                },
                "required": ["project_path", "overlay"]
            }
        },
        {
            "name": "kdenlive_add_sfx",
            "description": "Insere um efeito sonoro de assets/sfx/ ou arquivo externo em A2 (ou outra faixa de áudio) com volume e fade-in/fade-out automáticos.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "sfx": { "type": "string" },
                    "track": { "type": "string", "default": "A2" },
                    "position_tc": tc_schema,
                    "duration": tc_schema,
                    "volume": { "type": "number", "default": 0.75 },
                    "fade_in_s": { "type": "number", "default": 0.0 },
                    "fade_out_s": { "type": "number", "default": 0.0 },
                    "clamp_to_video": { "type": "boolean", "default": true, "description": "Corta automaticamente o SFX no fim da faixa de vídeo para evitar frames quadriculados/vazios." },
                    "assets_dir": { "type": "string" }
                },
                "required": ["project_path", "sfx"]
            }
        },
        {
            "name": "kdenlive_add_keyframes",
            "description": "Adiciona um filtro MLT com keyframes animados exatos em frames (relativos ao início do clipe quando entry_index é passado, sem desligar o filtro após o último keyframe).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string" },
                    "mlt_service": { "type": "string" },
                    "property": { "type": "string" },
                    "entry_index": { "type": "integer" },
                    "relative_to_clip": { "type": "boolean", "default": true, "description": "Quando entry_index é informado, soma o frame inicial (in) do clipe aos timestamps." },
                    "clip_to_keyframes": { "type": "boolean", "default": false, "description": "Se true, limita o filtro in/out ao intervalo [primeiro..último] keyframe." },
                    "in_tc": tc_schema,
                    "out_tc": tc_schema,
                    "keyframes": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "time_tc": tc_schema,
                                "value": { "oneOf": [{ "type": "number" }, { "type": "string" }, { "type": "boolean" }] }
                            },
                            "required": ["time_tc", "value"]
                        }
                    },
                    "extra_params": { "type": "object" }
                },
                "required": ["project_path", "track", "mlt_service", "property", "keyframes"]
            }
        },
        {
            "name": "kdenlive_apply_ken_burns",
            "description": "Aplica movimento suave de câmera/zoom (push_in, pull_out, pan_left, pan_right, hero_focus_right, hero_focus_left ou zoom/centro custom) sem bordas pretas.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string", "default": "V1" },
                    "entry_index": { "type": "integer" },
                    "preset": { "type": "string", "enum": ["push_in", "pull_out", "pan_left", "pan_right", "hero_focus_right", "hero_focus_left"], "default": "push_in" },
                    "zoom_start": { "type": "number" },
                    "zoom_end": { "type": "number" },
                    "center_x": { "type": "number" },
                    "center_y": { "type": "number" },
                    "center_x_start": { "type": "number" },
                    "center_y_start": { "type": "number" },
                    "center_x_end": { "type": "number" },
                    "center_y_end": { "type": "number" }
                },
                "required": ["project_path", "entry_index"]
            }
        },
        {
            "name": "kdenlive_remove_filter",
            "description": "Remove filtro(s) de uma faixa ou clipe por filter_id ou mlt_service (ex.: remover frei0r.letterb0xed).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string" },
                    "entry_index": { "type": "integer" },
                    "filter_id": { "type": "string" },
                    "mlt_service": { "type": "string" }
                },
                "required": ["project_path", "track"]
            }
        },
        {
            "name": "kdenlive_analyze_audio",
            "description": "Mede volume médio/pico (volumedetect) e loudness integrado EBU R128 (LUFS/LRA/True Peak) e sugere ganho seguro sem clipping.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media_path": { "type": "string" },
                    "target_lufs": { "type": "number", "default": -16.0 }
                },
                "required": ["media_path"]
            }
        },
        {
            "name": "kdenlive_detect_beats",
            "description": "Detecta picos rítmicos / batidas do áudio em Rust nativo (RMS em janelas de 50 ms) para sincronizar cortes, flashes e SFX.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media_path": { "type": "string" },
                    "sensitivity": { "type": "number", "default": 1.45 },
                    "min_gap_s": { "type": "number", "default": 0.35 }
                },
                "required": ["media_path"]
            }
        },
        {
            "name": "kdenlive_render_contact_sheet",
            "description": "Renderiza em paralelo (até 4 workers) um mosaico da timeline editada do projeto .kdenlive via melt + ffmpeg (com progresso MCP por frame e return_image=true opcional).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "output_path": { "type": "string" },
                    "cols": { "type": "integer", "default": 3 },
                    "rows": { "type": "integer", "default": 2 },
                    "thumb_width": { "type": "integer", "default": 640 },
                    "return_image": { "type": "boolean", "default": false, "description": "Quando true, inclui também a imagem renderizada inline em base64 (type='image', até 4 MB) na resposta MCP." }
                },
                "required": ["project_path", "output_path"]
            }
        },
        {
            "name": "kdenlive_normalize_audio",
            "description": "Mede o áudio via EBU R128/volumedetect e aplica automaticamente o filtro volume seguro sem clipping nem avisos do buffer sink.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string", "default": "A1" },
                    "entry_index": { "type": "integer" },
                    "media_path": { "type": "string" },
                    "target_lufs": { "type": "number", "default": -14.0 }
                },
                "required": ["project_path"]
            }
        },
        {
            "name": "kdenlive_add_cross_transition",
            "description": "Atalho 1-chamada para transição A/B real com sobreposição (suporta V1->V2 e ping-pong V2->V1): insere o próximo clipe em to_track sobrepondo o final de from_track e adiciona transição luma (dissolve/wipe/iris) ou qtblend.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "media_path": { "type": "string" },
                    "from_track": { "type": "string", "default": "V1" },
                    "to_track": { "type": "string", "default": "V2" },
                    "in_tc": tc_schema,
                    "out_tc": tc_schema,
                    "overlap_s": { "type": "number", "default": 0.5 },
                    "mlt_service": { "type": "string", "default": "luma" },
                    "luma_name": { "type": "string", "description": "Máscara wipe opcional de assets/lumas/ (sem luma_name = dissolve suave)." },
                    "softness": { "type": "number", "default": 0.15 },
                    "reverse": { "type": "boolean", "default": false },
                    "include_audio": { "type": "boolean", "default": true, "description": "Se a mídia tiver áudio, adiciona também o áudio em audio_to_track com fade-in durante o overlap." },
                    "audio_to_track": { "type": "string", "default": "A2" },
                    "assets_dir": { "type": "string" }
                },
                "required": ["project_path", "media_path"]
            }
        }
    ]) {
        Value::Array(arr) => arr,
        _ => Vec::new(),
    };
    tools.extend(phase2_tool_schemas());
    tools.extend(phase3_tool_schemas());
    tools.extend(effectcraft_tool_schemas());
    tools.extend(effectcraft_lifecycle_tool_schemas());
    tools.extend(crate::library::library_tool_schemas());
    tools.extend(crate::nle_pro::tool_schemas());
    tools.extend(crate::craftsuite::tool_schemas());
    tools.extend(crate::effectcraft_vfx::tool_schemas());
    tools.extend(crate::wave4::tool_schemas());
    tools.extend(crate::wave5::tool_schemas());
    tools.extend(crate::wave6::schemas());
    tools.extend(crate::phase4_utils::tool_schemas());
    tools.extend(crate::mcp_app::tool_schemas());
    Value::Array(tools)
}

#[derive(Debug, Clone, Default)]
pub struct ToolsetFilter {
    /// None = all toolsets enabled ("full"). Some(set) = only listed categories enabled.
    pub enabled: Option<std::collections::HashSet<String>>,
}

impl ToolsetFilter {
    pub fn from_profile_and_list(profile: Option<&str>, toolsets_csv: Option<&str>) -> Self {
        if let Some(raw) = toolsets_csv.map(str::trim).filter(|s| !s.is_empty()) {
            let mut set = std::collections::HashSet::new();
            for part in raw.split(',') {
                let norm = part.trim().to_ascii_lowercase();
                if norm == "all" || norm == "full" {
                    return Self { enabled: None };
                }
                if !norm.is_empty() {
                    set.insert(norm);
                }
            }
            if !set.is_empty() {
                return Self { enabled: Some(set) };
            }
        }
        if let Some(prof) = profile.map(str::trim).filter(|s| !s.is_empty()) {
            let cats: Option<&[&str]> = match prof.to_ascii_lowercase().as_str() {
                "minimal" => Some(&["core"]),
                "creator" => Some(&["core", "audio", "color", "wave4", "wave5"]),
                "studio" => Some(&["core", "audio", "color", "motion", "vfx", "library", "wave4", "wave5", "ui"]),
                "full" | "all" => None,
                _ => None,
            };
            if let Some(list) = cats {
                return Self {
                    enabled: Some(list.iter().map(|s| s.to_string()).collect()),
                };
            }
        }
        Self { enabled: None }
    }

    pub fn allows(&self, tool_name: &str) -> bool {
        let Some(ref set) = self.enabled else {
            return true;
        };
        set.contains(tool_category(tool_name))
    }
}

pub fn tool_category(name: &str) -> &'static str {
    if matches!(
        name,
        "kdenlive_inspect_effectcraft"
            | "kdenlive_render_effectcraft"
            | "kdenlive_add_motion_graphic"
            | "kdenlive_list_motion_graphics"
            | "kdenlive_update_motion_graphic"
            | "kdenlive_clean_motion_cache"
            | "kdenlive_add_stinger_transition"
            | "kdenlive_sync_motion_graphics"
            | "kdenlive_create_effectcraft_template"
    ) {
        return "motion";
    }
    if name.starts_with("kdenlive_vfx_")
        || matches!(
            name,
            "kdenlive_add_audio_reactive_graphic"
                | "kdenlive_import_aep_motion"
                | "kdenlive_interchange_timeline"
        )
    {
        return "vfx";
    }
    if matches!(
        name,
        "kdenlive_check_craft_suite"
            | "kdenlive_create_thumbnail"
            | "kdenlive_soundcraft_roundtrip"
            | "kdenlive_render_vector_asset"
            | "kdenlive_add_2d_animation"
            | "kdenlive_develop_photo_sequence"
            | "kdenlive_import_deck_as_video"
            | "kdenlive_apply_film_emulation"
            | "kdenlive_import_design_overlay"
    ) {
        return "craftsuite";
    }
    if matches!(
        name,
        "kdenlive_list_libraries"
            | "kdenlive_add_library"
            | "kdenlive_remove_library"
            | "kdenlive_sync_library"
            | "kdenlive_search_library"
            | "kdenlive_stage_asset"
            | "kdenlive_fetch_asset"
            | "kdenlive_export_credits"
    ) {
        return "library";
    }
    if matches!(
        name,
        "kdenlive_transcribe_audio"
            | "kdenlive_sync_multicam_audio"
            | "kdenlive_manage_sequences"
            | "kdenlive_batch_export"
    ) {
        return "wave4";
    }
    if matches!(
        name,
        "kdenlive_detect_highlights" | "kdenlive_suggest_broll" | "kdenlive_edit_by_transcript"
            | "kdenlive_auto_switch_multicam"
            | "kdenlive_add_jl_cut"
            | "kdenlive_match_color"
            | "kdenlive_assemble_on_beats"
            | "kdenlive_add_mask"
            | "kdenlive_manage_brand_kit"
    ) {
        return "wave5";
    }
    if matches!(
        name,
        "kdenlive_detect_silence"
            | "kdenlive_auto_cut_silence"
            | "kdenlive_extract_audio"
            | "kdenlive_analyze_audio"
            | "kdenlive_normalize_audio"
            | "kdenlive_detect_beats"
            | "kdenlive_duck_audio"
            | "kdenlive_add_sfx"
            | "kdenlive_enhance_voice"
            | "kdenlive_add_audio_visualizer"
    ) {
        return "audio";
    }
    if matches!(
        name,
        "kdenlive_apply_lut"
            | "kdenlive_color_grade"
            | "kdenlive_render_scopes"
            | "kdenlive_add_chroma_key"
            | "kdenlive_censor_region"
            | "kdenlive_stabilize_video"
            | "kdenlive_add_overlay"
            | "kdenlive_add_lottie_animation"
            | "kdenlive_smart_reframe"
    ) {
        return "color";
    }
    if name.starts_with("kdenlive_ui_") || name == "kdenlive_open_timeline_ui" {
        return "ui";
    }
    "core"
}

pub fn filter_tools(tools: Value, filter: &ToolsetFilter) -> Value {
    if filter.enabled.is_none() {
        return tools;
    }
    match tools {
        Value::Array(arr) => Value::Array(
            arr.into_iter()
                .filter(|item| {
                    item.get("name")
                        .and_then(Value::as_str)
                        .map(|n| filter.allows(n))
                        .unwrap_or(true)
                })
                .collect(),
        ),
        other => other,
    }
}
