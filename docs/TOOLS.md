# Kdenlive-MCP v0.14.0 reference

Regenerate from the repository root with `cargo run --quiet --manifest-path server-rs/Cargo.toml -- --dump-catalog > docs/TOOLS.md`.

Descriptions and schemas come directly from the MCP server.

## Tools (130)

### `kdenlive_check_environment`

Detecta Kdenlive, melt, ffmpeg, ffprobe, GPUs e encoders de hardware (Intel QSV / NVIDIA NVENC / AMD AMF / VAAPI / VideoToolbox) no sistema (resultado em cache; passe refresh=true para revalidar).

Parameters (required in **bold**) — `refresh`

<details><summary>Input schema</summary>

```json
{
  "additionalProperties": false,
  "properties": {
    "refresh": {
      "default": false,
      "type": "boolean"
    }
  },
  "type": "object"
}
```

</details>

### `kdenlive_list_presets`

Lista presets prontos de projeto (1080p, 4K, Reels 9:16, 1:1, Cinema) e de exportação.

<details><summary>Input schema</summary>

```json
{
  "additionalProperties": false,
  "properties": {},
  "type": "object"
}
```

</details>

### `kdenlive_create_project`

Cria um novo projeto .kdenlive (MLT XML) com preset ou perfil customizado, faixas V/A e composições automáticas. Regra padrão: mantenha resolução, aspect ratio e FPS originais do vídeo (obtidos via kdenlive_probe_media), salvo pedido explícito do usuário.

Parameters (required in **bold**) — `audio_tracks`, `colorspace`, `fps_den`, `fps_num`, `height`, `match_media`, `overwrite`, `preset`, `profile_description`, **`project_path`**, `video_tracks`, `width`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "audio_tracks": {
      "default": 2,
      "type": "integer"
    },
    "colorspace": {
      "default": 709,
      "type": "integer"
    },
    "fps_den": {
      "type": "integer"
    },
    "fps_num": {
      "type": "integer"
    },
    "height": {
      "type": "integer"
    },
    "match_media": {
      "description": "Caminho de um vídeo para copiar automaticamente resolução, aspect ratio e FPS originais.",
      "type": "string"
    },
    "overwrite": {
      "default": false,
      "type": "boolean"
    },
    "preset": {
      "description": "Ex.: youtube_1080p30, youtube_4k60, reels_1080x1920_30, cinema_1080p24.",
      "type": "string"
    },
    "profile_description": {
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "video_tracks": {
      "default": 2,
      "type": "integer"
    },
    "width": {
      "type": "integer"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_inspect_project`

Inspeciona um projeto .kdenlive: profile, bin, mídias faltando no disco, faixas, clipes, filtros, transições e marcadores. Use summary_only=true ou track='V1' para economizar tokens em projetos longos.

Parameters (required in **bold**) — `include_entries`, **`project_path`**, `summary_only`, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "include_entries": {
      "description": "Controla se o array de clipes/entradas de cada faixa é retornado (padrão: !summary_only).",
      "type": "boolean"
    },
    "project_path": {
      "type": "string"
    },
    "summary_only": {
      "default": false,
      "description": "Quando true, retorna visão compacta (contagens por faixa/bin/transições sem listar cada entrada).",
      "type": "boolean"
    },
    "track": {
      "description": "Filtra a inspeção para apenas uma faixa (ex.: 'V1', 'A1', 'track_v1').",
      "type": "string"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_add_track`

Adiciona uma nova faixa de vídeo ou áudio ao projeto e conecta automaticamente ao tractor principal.

Parameters (required in **bold**) — `is_audio`, **`name`**, **`project_path`**

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "is_audio": {
      "default": false,
      "type": "boolean"
    },
    "name": {
      "type": "string"
    },
    "project_path": {
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "name"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_add_marker`

Adiciona um marcador/guia (capítulo ou anotação) na timeline do projeto .kdenlive.

Parameters (required in **bold**) — `category`, **`comment`**, **`project_path`**, **`time_tc`**

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "category": {
      "default": 0,
      "type": "integer"
    },
    "comment": {
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "time_tc": {
      "description": "Timestamp (segundos, 'HH:MM:SS.mmm' ou '120f').",
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    }
  },
  "required": [
    "project_path",
    "time_tc",
    "comment"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_probe_media`

Lê metadados completos (duração, resolução, fps, codecs, áudio) de um arquivo via ffprobe.

Parameters (required in **bold**) — **`media_path`**

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "media_path": {
      "type": "string"
    }
  },
  "required": [
    "media_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_probe_batch`

Analisa vários arquivos de mídia em paralelo usando threads nativas em Rust.

Parameters (required in **bold**) — **`media_paths`**

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "media_paths": {
      "items": {
        "type": "string"
      },
      "type": "array"
    }
  },
  "required": [
    "media_paths"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_import_media`

Importa vídeo, áudio ou imagem para o bin do projeto .kdenlive.

Parameters (required in **bold**) — `duration_seconds`, **`media_path`**, `producer_id`, **`project_path`**

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "duration_seconds": {
      "type": "number"
    },
    "media_path": {
      "type": "string"
    },
    "producer_id": {
      "type": "string"
    },
    "project_path": {
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "media_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_detect_silence`

Detecta silêncios e segmentos de fala (com padding configurável) via ffmpeg silencedetect.

Parameters (required in **bold**) — **`media_path`**, `micro_fade_ms`, `min_duration`, `noise_db`, `padding_s`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "media_path": {
      "type": "string"
    },
    "micro_fade_ms": {
      "default": 0.0,
      "description": "Opcional: duração em milissegundos (ex.: 20) de micro-fade-in/out em cada corte de áudio para eliminar cliques/estalos.",
      "maximum": 500.0,
      "minimum": 0.0,
      "type": "number"
    },
    "min_duration": {
      "default": 0.5,
      "type": "number"
    },
    "noise_db": {
      "default": -35.0,
      "type": "number"
    },
    "padding_s": {
      "default": 0.08,
      "type": "number"
    }
  },
  "required": [
    "media_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_detect_scenes`

Detecta cortes/mudanças de cena automaticamente em um vídeo via ffmpeg.

Parameters (required in **bold**) — **`media_path`**, `threshold`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "media_path": {
      "type": "string"
    },
    "threshold": {
      "default": 0.3,
      "type": "number"
    }
  },
  "required": [
    "media_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_generate_proxy`

Gera um proxy leve em resolução reduzida (com aceleração por GPU quando disponível).

Parameters (required in **bold**) — `hw_accel`, **`media_path`**, **`output_path`**, `width`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "hw_accel": {
      "default": "auto",
      "description": "auto | qsv | nvenc | amf | vaapi | videotoolbox | cpu",
      "enum": [
        "auto",
        "qsv",
        "nvenc",
        "amf",
        "vaapi",
        "videotoolbox",
        "cpu"
      ],
      "type": "string"
    },
    "media_path": {
      "type": "string"
    },
    "output_path": {
      "type": "string"
    },
    "width": {
      "default": 960,
      "type": "integer"
    }
  },
  "required": [
    "media_path",
    "output_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_add_clip`

Insere um clipe numa faixa (V1, V2, A1, A2...), importando a mídia automaticamente se necessário.

Parameters (required in **bold**) — `duration`, `in_tc`, `media_path`, `out_tc`, `position_tc`, `producer_id`, **`project_path`**, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "duration": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "in_tc": {
      "default": 0,
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "media_path": {
      "type": "string"
    },
    "out_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "position_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "producer_id": {
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "track": {
      "default": "V1",
      "type": "string"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_trim_clip`

Altera os pontos in/out de um clipe existente em uma faixa (preserva contagem exata de frames; suporta sincronia A/V via linked_tracks ou auto_link).

Parameters (required in **bold**) — `auto_link`, **`entry_index`**, `in_tc`, `linked_tracks`, `out_tc`, **`project_path`**, **`track`**

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "auto_link": {
      "default": false,
      "description": "Se true, detecta automaticamente o par A/V correspondente e aplica o mesmo trim.",
      "type": "boolean"
    },
    "entry_index": {
      "type": "integer"
    },
    "in_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "linked_tracks": {
      "description": "Faixas vinculadas para aplicar o mesmo trim (ex.: ['A1']).",
      "items": {
        "type": "string"
      },
      "type": "array"
    },
    "out_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "project_path": {
      "type": "string"
    },
    "track": {
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "track",
    "entry_index"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_split_clip`

Divide um clipe em dois num timestamp específico preservando os filtros nos dois lados (suporta sincronia A/V via linked_tracks ou auto_link).

Parameters (required in **bold**) — `auto_link`, **`entry_index`**, `linked_tracks`, **`project_path`**, `relative_to_clip`, **`split_at`**, **`track`**

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "auto_link": {
      "default": false,
      "type": "boolean"
    },
    "entry_index": {
      "type": "integer"
    },
    "linked_tracks": {
      "items": {
        "type": "string"
      },
      "type": "array"
    },
    "project_path": {
      "type": "string"
    },
    "relative_to_clip": {
      "default": true,
      "type": "boolean"
    },
    "split_at": {
      "description": "Timestamp de corte (relativo ao clipe por padrão).",
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "track": {
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "track",
    "entry_index",
    "split_at"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_move_clip`

Move um clipe para outra posição ou outra faixa (suporta linked_tracks/auto_link ao reordenar na mesma faixa).

Parameters (required in **bold**) — `auto_link`, **`entry_index`**, **`from_track`**, `linked_tracks`, **`project_path`**, `to_index`, `to_track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "auto_link": {
      "default": false,
      "type": "boolean"
    },
    "entry_index": {
      "type": "integer"
    },
    "from_track": {
      "type": "string"
    },
    "linked_tracks": {
      "items": {
        "type": "string"
      },
      "type": "array"
    },
    "project_path": {
      "type": "string"
    },
    "to_index": {
      "type": "integer"
    },
    "to_track": {
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "from_track",
    "entry_index"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_remove_clip`

Remove um clipe ou blank de uma faixa (ripple=true puxa os seguintes; ripple=false deixa blank; suporta linked_tracks/auto_link).

Parameters (required in **bold**) — `auto_link`, **`entry_index`**, `linked_tracks`, **`project_path`**, `ripple`, **`track`**

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "auto_link": {
      "default": false,
      "type": "boolean"
    },
    "entry_index": {
      "type": "integer"
    },
    "linked_tracks": {
      "items": {
        "type": "string"
      },
      "type": "array"
    },
    "project_path": {
      "type": "string"
    },
    "ripple": {
      "default": true,
      "type": "boolean"
    },
    "track": {
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "track",
    "entry_index"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_add_gap`

Insere um espaço vazio (<blank>) em uma faixa.

Parameters (required in **bold**) — `at_index`, **`duration`**, **`project_path`**, **`track`**

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "at_index": {
      "type": "integer"
    },
    "duration": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "project_path": {
      "type": "string"
    },
    "track": {
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "track",
    "duration"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_auto_cut_silence`

Detecta silêncios no vídeo e monta automaticamente a timeline já cortada apenas com os segmentos de fala.

Parameters (required in **bold**) — `also_audio_track`, **`media_path`**, `micro_fade_ms`, `min_duration`, `noise_db`, `padding_s`, **`project_path`**, `replace_track`, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "also_audio_track": {
      "type": "string"
    },
    "media_path": {
      "type": "string"
    },
    "micro_fade_ms": {
      "default": 0.0,
      "description": "Opcional: duração em milissegundos (ex.: 20) de micro-fade-in/out em cada corte de áudio para eliminar cliques/estalos.",
      "maximum": 500.0,
      "minimum": 0.0,
      "type": "number"
    },
    "min_duration": {
      "default": 0.5,
      "type": "number"
    },
    "noise_db": {
      "default": -35.0,
      "type": "number"
    },
    "padding_s": {
      "default": 0.08,
      "type": "number"
    },
    "project_path": {
      "type": "string"
    },
    "replace_track": {
      "default": true,
      "description": "Limpa clipes existentes na(s) faixa(s) antes de inserir os trechos cortados (evita duplicação após auto_project_from_media).",
      "type": "boolean"
    },
    "track": {
      "default": "V1",
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "media_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_add_title`

Cria um clipe de texto/título (MLT qtext ou kdenlivetitle nativo editável na GUI) e insere em uma faixa (padrão V2).

Parameters (required in **bold**) — `bg_color`, `color`, `duration`, `font_family`, `font_size`, `halign`, `outline`, `outline_color`, `position_tc`, **`project_path`**, **`text`**, `title_engine`, `track`, `valign`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "bg_color": {
      "default": "#00000000",
      "type": "string"
    },
    "color": {
      "default": "#FFFFFFFF",
      "type": "string"
    },
    "duration": {
      "default": 4.0,
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "font_family": {
      "default": "Sans",
      "type": "string"
    },
    "font_size": {
      "default": 64,
      "type": "integer"
    },
    "halign": {
      "default": "center",
      "enum": [
        "left",
        "center",
        "right"
      ],
      "type": "string"
    },
    "outline": {
      "default": 3,
      "type": "integer"
    },
    "outline_color": {
      "default": "#FF000000",
      "type": "string"
    },
    "position_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "project_path": {
      "type": "string"
    },
    "text": {
      "type": "string"
    },
    "title_engine": {
      "default": "qtext",
      "description": "qtext (rápido/universal) ou kdenlivetitle (editável no editor de títulos do Kdenlive GUI).",
      "enum": [
        "qtext",
        "kdenlivetitle"
      ],
      "type": "string"
    },
    "track": {
      "default": "V2",
      "type": "string"
    },
    "valign": {
      "default": "bottom",
      "enum": [
        "top",
        "middle",
        "center",
        "bottom"
      ],
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "text"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_import_subtitles`

Importa um arquivo .srt (parser nativo em Rust) e cria legendas sincronizadas numa faixa de vídeo.

Parameters (required in **bold**) — `bg_color`, `color`, `font_family`, `font_size`, `outline`, `outline_color`, **`project_path`**, **`srt_path`**, `title_engine`, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "bg_color": {
      "default": "#80000000",
      "type": "string"
    },
    "color": {
      "default": "#FFFFFFFF",
      "type": "string"
    },
    "font_family": {
      "default": "Sans",
      "type": "string"
    },
    "font_size": {
      "default": 48,
      "type": "integer"
    },
    "outline": {
      "default": 2,
      "type": "integer"
    },
    "outline_color": {
      "default": "#FF000000",
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "srt_path": {
      "type": "string"
    },
    "title_engine": {
      "default": "qtext",
      "description": "qtext ou kdenlivetitle.",
      "enum": [
        "qtext",
        "kdenlivetitle"
      ],
      "type": "string"
    },
    "track": {
      "default": "V2",
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "srt_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_add_filter`

Adiciona um filtro/efeito MLT (volume, brightness, fadein, fadeout, avfilter.*) a um clipe ou faixa inteira. Regra padrão: não adicione bordas pretas/letterbox (ex.: frei0r.letterb0xed, pad/crop com barras), salvo pedido explícito do usuário.

Parameters (required in **bold**) — `allow_letterbox`, `entry_index`, `in_tc`, **`mlt_service`**, `out_tc`, `params`, **`project_path`**, **`track`**

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "allow_letterbox": {
      "default": false,
      "description": "Defina true somente quando o usuário pedir bordas pretas explicitamente.",
      "type": "boolean"
    },
    "entry_index": {
      "type": "integer"
    },
    "in_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "mlt_service": {
      "type": "string"
    },
    "out_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "params": {
      "type": "object"
    },
    "project_path": {
      "type": "string"
    },
    "track": {
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "track",
    "mlt_service"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_add_speed`

Adiciona um clipe com velocidade alterada (timewarp) — ex.: 2.0x acelerado ou 0.5x câmera lenta.

Parameters (required in **bold**) — **`media_path`**, `position_tc`, **`project_path`**, `speed`, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "media_path": {
      "type": "string"
    },
    "position_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "project_path": {
      "type": "string"
    },
    "speed": {
      "default": 1.5,
      "type": "number"
    },
    "track": {
      "default": "V1",
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "media_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_add_transition`

Adiciona uma transição MLT (luma, mix, qtblend) entre duas faixas do tractor principal (aceita índice inteiro ou nome da faixa como 'V1'/'V2', e suporta luma_name de assets/lumas/).

Parameters (required in **bold**) — **`a_track`**, `assets_dir`, **`b_track`**, **`in_tc`**, `luma_name`, `mlt_service`, **`out_tc`**, `params`, **`project_path`**

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "a_track": {
      "description": "Índice da faixa no tractor ou nome/ID da faixa (ex.: 0 ou 'V1').",
      "oneOf": [
        {
          "type": "integer"
        },
        {
          "type": "string"
        }
      ]
    },
    "assets_dir": {
      "type": "string"
    },
    "b_track": {
      "description": "Índice da faixa no tractor ou nome/ID da faixa (ex.: 1 ou 'V2').",
      "oneOf": [
        {
          "type": "integer"
        },
        {
          "type": "string"
        }
      ]
    },
    "in_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "luma_name": {
      "description": "Máscara wipe de assets/lumas/ (ex.: iris_circle_soft, wipe_diagonal_soft).",
      "type": "string"
    },
    "mlt_service": {
      "default": "luma",
      "type": "string"
    },
    "out_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "params": {
      "type": "object"
    },
    "project_path": {
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "a_track",
    "b_track",
    "in_tc",
    "out_tc"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_lossless_cut`

Corte instantâneo sem reencodar (ffmpeg -c copy) e sem perda de qualidade.

Parameters (required in **bold**) — `end_tc`, **`media_path`**, **`output_path`**, `start_tc`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "end_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "media_path": {
      "type": "string"
    },
    "output_path": {
      "type": "string"
    },
    "start_tc": {
      "default": 0,
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    }
  },
  "required": [
    "media_path",
    "output_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_extract_audio`

Extrai áudio de um vídeo (ex.: WAV 16kHz mono para transcrição/Whisper, FLAC, MP3 ou AAC).

Parameters (required in **bold**) — `format`, **`media_path`**, `mono`, **`output_path`**, `sample_rate`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "format": {
      "default": "wav",
      "enum": [
        "wav",
        "flac",
        "mp3",
        "aac",
        "m4a"
      ],
      "type": "string"
    },
    "media_path": {
      "type": "string"
    },
    "mono": {
      "default": true,
      "type": "boolean"
    },
    "output_path": {
      "type": "string"
    },
    "sample_rate": {
      "default": 16000,
      "type": "integer"
    }
  },
  "required": [
    "media_path",
    "output_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_render_preview`

Renderiza um frame PNG de pré-visualização da timeline do projeto usando melt (opcionalmente retornando imagem inline em base64 com return_image=true).

Parameters (required in **bold**) — `compare_raw`, **`output_path`**, **`project_path`**, `return_image`, `split_position`, `time_tc`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "compare_raw": {
      "default": false,
      "description": "Se true, renderiza comparação dividida Antes (esquerda, sem filtros) vs. Depois (direita, com filtros/grade).",
      "type": "boolean"
    },
    "output_path": {
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "return_image": {
      "default": false,
      "description": "Quando true, inclui também a imagem renderizada inline em base64 (type='image', até 4 MB) na resposta MCP.",
      "type": "boolean"
    },
    "split_position": {
      "default": 0.5,
      "description": "Posição horizontal da linha divisória quando compare_raw=true (padrão: 0.5).",
      "maximum": 0.9,
      "minimum": 0.1,
      "type": "number"
    },
    "time_tc": {
      "default": 0,
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    }
  },
  "required": [
    "project_path",
    "output_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_generate_filmstrip`

Gera um mosaico (contact sheet) de frames distribuídos ao longo de um vídeo via ffmpeg (opcionalmente retornando imagem inline em base64 com return_image=true).

Parameters (required in **bold**) — `cols`, **`media_path`**, **`output_path`**, `return_image`, `rows`, `thumb_width`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "cols": {
      "default": 4,
      "type": "integer"
    },
    "media_path": {
      "type": "string"
    },
    "output_path": {
      "type": "string"
    },
    "return_image": {
      "default": false,
      "description": "Quando true, inclui também a imagem renderizada inline em base64 (type='image', até 4 MB) na resposta MCP.",
      "type": "boolean"
    },
    "rows": {
      "default": 3,
      "type": "integer"
    },
    "thumb_width": {
      "default": 320,
      "type": "integer"
    }
  },
  "required": [
    "media_path",
    "output_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_export_video`

Exporta o projeto .kdenlive via melt com preset e aceleração automática de GPU (Intel QSV / NVENC / AMF / Linux VAAPI / macOS VideoToolbox) + fallback CPU, progresso em tempo real e suporte a intervalo parcial (in_tc/out_tc).

Parameters (required in **bold**) — `acodec`, `audio_bitrate`, `crf`, `encoder_preset`, `hw_accel`, `in_tc`, `out_tc`, **`output_path`**, `pix_fmt`, `preset`, **`project_path`**, `soft_sub_track`, `vcodec`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "acodec": {
      "type": "string"
    },
    "audio_bitrate": {
      "type": "string"
    },
    "crf": {
      "type": "integer"
    },
    "encoder_preset": {
      "type": "string"
    },
    "hw_accel": {
      "default": "auto",
      "description": "auto | qsv | nvenc | amf | vaapi | videotoolbox | cpu",
      "enum": [
        "auto",
        "qsv",
        "nvenc",
        "amf",
        "vaapi",
        "videotoolbox",
        "cpu"
      ],
      "type": "string"
    },
    "in_tc": {
      "description": "Opcional: início do trecho a exportar (exportação parcial sem alterar o projeto).",
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "out_tc": {
      "description": "Opcional: fim do trecho a exportar.",
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "output_path": {
      "type": "string"
    },
    "pix_fmt": {
      "description": "Pixel format opcional (padrão yuv420p; ex.: yuv420p10le para 10-bit).",
      "type": "string"
    },
    "preset": {
      "description": "youtube_1080p, youtube_4k, reels_vertical, fast_preview, high_quality, hevc_compact, webm_vp9.",
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "soft_sub_track": {
      "description": "Caminho de arquivo SRT ou ASS separado para muxing.",
      "type": "string"
    },
    "vcodec": {
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "output_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_open_in_app`

Abre o projeto .kdenlive diretamente no app gráfico do Kdenlive.

Parameters (required in **bold**) — **`project_path`**

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "project_path": {
      "type": "string"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_auto_project_from_media`

Cria um projeto .kdenlive já espelhando exatamente resolução, aspect ratio e FPS do vídeo original e insere o clipe em V1 (e A1 se tiver áudio).

Parameters (required in **bold**) — `audio_tracks`, **`media_path`**, `overwrite`, **`project_path`**, `video_tracks`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "audio_tracks": {
      "default": 2,
      "type": "integer"
    },
    "media_path": {
      "type": "string"
    },
    "overwrite": {
      "default": false,
      "type": "boolean"
    },
    "project_path": {
      "type": "string"
    },
    "video_tracks": {
      "default": 2,
      "type": "integer"
    }
  },
  "required": [
    "project_path",
    "media_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_list_effects`

Lista e busca entre os 600+ filtros reais instalados no melt (em cache; passe refresh=true para recarregar) e relata suporte a lut3d/lv2/movit.

Parameters (required in **bold**) — `category`, `limit`, `query`, `refresh`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "category": {
      "default": "all",
      "description": "all | avfilter | frei0r | mlt | sox | ladspa | lv2 | movit",
      "enum": [
        "all",
        "avfilter",
        "frei0r",
        "mlt",
        "sox",
        "ladspa",
        "lv2",
        "movit"
      ],
      "type": "string"
    },
    "limit": {
      "default": 100,
      "type": "integer"
    },
    "query": {
      "description": "Filtro por substring (ex.: glow, blur, shift, echo, color).",
      "type": "string"
    },
    "refresh": {
      "default": false,
      "type": "boolean"
    }
  },
  "type": "object"
}
```

</details>

### `kdenlive_inspect_effect`

Inspeciona os parâmetros exatos (identifier, type, default, min, max) de qualquer filtro MLT/Frei0r/avfilter diretamente no melt.

Parameters (required in **bold**) — **`mlt_service`**

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "mlt_service": {
      "type": "string"
    }
  },
  "required": [
    "mlt_service"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_list_assets`

Lista a biblioteca local assets/ do MCP: presets de efeitos (presets.json), LUTs .cube/.3dl, overlays, máscaras luma (.pgm/.png) e SFX.

Parameters (required in **bold**) — `assets_dir`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "assets_dir": {
      "type": "string"
    }
  },
  "type": "object"
}
```

</details>

### `kdenlive_apply_effect_preset`

Aplica um preset curado de múltiplos filtros de assets/presets.json (sem bordas pretas) a um clipe ou faixa inteira, com intensidade ajustável.

Parameters (required in **bold**) — `assets_dir`, `entry_index`, `in_tc`, `intensity`, `out_tc`, **`preset_name`**, **`project_path`**, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "assets_dir": {
      "type": "string"
    },
    "entry_index": {
      "type": "integer"
    },
    "in_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "intensity": {
      "default": 1.0,
      "type": "number"
    },
    "out_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "preset_name": {
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "track": {
      "default": "V1",
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "preset_name"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_apply_lut`

Aplica um LUT 3D (.cube/.3dl) de assets/luts/ ou caminho externo via avfilter.lut3d, formatando caminhos Windows automaticamente.

Parameters (required in **bold**) — `assets_dir`, `entry_index`, `in_tc`, `interp`, **`lut`**, `out_tc`, **`project_path`**, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "assets_dir": {
      "type": "string"
    },
    "entry_index": {
      "type": "integer"
    },
    "in_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "interp": {
      "default": "tetrahedral",
      "enum": [
        "nearest",
        "trilinear",
        "tetrahedral",
        "pyramid",
        "prism"
      ],
      "type": "string"
    },
    "lut": {
      "description": "Nome curto (ex.: teal_and_gold) ou caminho completo .cube/.3dl.",
      "type": "string"
    },
    "out_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "project_path": {
      "type": "string"
    },
    "track": {
      "default": "V1",
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "lut"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_add_overlay`

Adiciona um overlay de assets/overlays/ ou arquivo externo em V2 (ou outra faixa) configurando automaticamente blend mode (screen, plus/add, overlay, multiply, lighten) e opacidade.

Parameters (required in **bold**) — `assets_dir`, `base_track`, `blend_mode`, `clamp_to_video`, `duration`, `opacity`, **`overlay`**, `position_tc`, **`project_path`**, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "assets_dir": {
      "type": "string"
    },
    "base_track": {
      "default": "V1",
      "type": "string"
    },
    "blend_mode": {
      "default": "screen",
      "enum": [
        "normal",
        "sourceover",
        "over",
        "plus",
        "add",
        "additive",
        "multiply",
        "screen",
        "overlay",
        "darken",
        "lighten",
        "softlight",
        "hardlight"
      ],
      "type": "string"
    },
    "clamp_to_video": {
      "default": true,
      "description": "Corta automaticamente o overlay no fim da faixa base para evitar sobra/frames vazios.",
      "type": "boolean"
    },
    "duration": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "opacity": {
      "default": 1.0,
      "type": "number"
    },
    "overlay": {
      "type": "string"
    },
    "position_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "project_path": {
      "type": "string"
    },
    "track": {
      "default": "V2",
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "overlay"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_add_sfx`

Insere um efeito sonoro de assets/sfx/ ou arquivo externo em A2 (ou outra faixa de áudio) com volume e fade-in/fade-out automáticos.

Parameters (required in **bold**) — `assets_dir`, `clamp_to_video`, `duration`, `fade_in_s`, `fade_out_s`, `position_tc`, **`project_path`**, **`sfx`**, `track`, `volume`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "assets_dir": {
      "type": "string"
    },
    "clamp_to_video": {
      "default": true,
      "description": "Corta automaticamente o SFX no fim da faixa de vídeo para evitar frames quadriculados/vazios.",
      "type": "boolean"
    },
    "duration": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "fade_in_s": {
      "default": 0.0,
      "type": "number"
    },
    "fade_out_s": {
      "default": 0.0,
      "type": "number"
    },
    "position_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "project_path": {
      "type": "string"
    },
    "sfx": {
      "type": "string"
    },
    "track": {
      "default": "A2",
      "type": "string"
    },
    "volume": {
      "default": 0.75,
      "type": "number"
    }
  },
  "required": [
    "project_path",
    "sfx"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_add_keyframes`

Adiciona um filtro MLT com keyframes animados exatos em frames (relativos ao início do clipe quando entry_index é passado, sem desligar o filtro após o último keyframe).

Parameters (required in **bold**) — `clip_to_keyframes`, `entry_index`, `extra_params`, `in_tc`, **`keyframes`**, **`mlt_service`**, `out_tc`, **`project_path`**, **`property`**, `relative_to_clip`, **`track`**

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "clip_to_keyframes": {
      "default": false,
      "description": "Se true, limita o filtro in/out ao intervalo [primeiro..último] keyframe.",
      "type": "boolean"
    },
    "entry_index": {
      "type": "integer"
    },
    "extra_params": {
      "type": "object"
    },
    "in_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "keyframes": {
      "items": {
        "properties": {
          "time_tc": {
            "oneOf": [
              {
                "type": "number"
              },
              {
                "type": "string"
              }
            ]
          },
          "value": {
            "oneOf": [
              {
                "type": "number"
              },
              {
                "type": "string"
              },
              {
                "type": "boolean"
              }
            ]
          }
        },
        "required": [
          "time_tc",
          "value"
        ],
        "type": "object"
      },
      "type": "array"
    },
    "mlt_service": {
      "type": "string"
    },
    "out_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "project_path": {
      "type": "string"
    },
    "property": {
      "type": "string"
    },
    "relative_to_clip": {
      "default": true,
      "description": "Quando entry_index é informado, soma o frame inicial (in) do clipe aos timestamps.",
      "type": "boolean"
    },
    "track": {
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "track",
    "mlt_service",
    "property",
    "keyframes"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_apply_ken_burns`

Aplica movimento suave de câmera/zoom (push_in, pull_out, pan_left, pan_right, hero_focus_right, hero_focus_left ou zoom/centro custom) sem bordas pretas.

Parameters (required in **bold**) — `center_x`, `center_x_end`, `center_x_start`, `center_y`, `center_y_end`, `center_y_start`, **`entry_index`**, `preset`, **`project_path`**, `track`, `zoom_end`, `zoom_start`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "center_x": {
      "type": "number"
    },
    "center_x_end": {
      "type": "number"
    },
    "center_x_start": {
      "type": "number"
    },
    "center_y": {
      "type": "number"
    },
    "center_y_end": {
      "type": "number"
    },
    "center_y_start": {
      "type": "number"
    },
    "entry_index": {
      "type": "integer"
    },
    "preset": {
      "default": "push_in",
      "enum": [
        "push_in",
        "pull_out",
        "pan_left",
        "pan_right",
        "hero_focus_right",
        "hero_focus_left"
      ],
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "track": {
      "default": "V1",
      "type": "string"
    },
    "zoom_end": {
      "type": "number"
    },
    "zoom_start": {
      "type": "number"
    }
  },
  "required": [
    "project_path",
    "entry_index"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_remove_filter`

Remove filtro(s) de uma faixa ou clipe por filter_id ou mlt_service (ex.: remover frei0r.letterb0xed).

Parameters (required in **bold**) — `entry_index`, `filter_id`, `mlt_service`, **`project_path`**, **`track`**

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "entry_index": {
      "type": "integer"
    },
    "filter_id": {
      "type": "string"
    },
    "mlt_service": {
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "track": {
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "track"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_analyze_audio`

Mede volume médio/pico (volumedetect) e loudness integrado EBU R128 (LUFS/LRA/True Peak) e sugere ganho seguro sem clipping.

Parameters (required in **bold**) — **`media_path`**, `target_lufs`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "media_path": {
      "type": "string"
    },
    "target_lufs": {
      "default": -16.0,
      "type": "number"
    }
  },
  "required": [
    "media_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_detect_beats`

Detecta picos rítmicos / batidas do áudio em Rust nativo (RMS em janelas de 50 ms) para sincronizar cortes, flashes e SFX.

Parameters (required in **bold**) — **`media_path`**, `min_gap_s`, `sensitivity`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "media_path": {
      "type": "string"
    },
    "min_gap_s": {
      "default": 0.35,
      "type": "number"
    },
    "sensitivity": {
      "default": 1.45,
      "type": "number"
    }
  },
  "required": [
    "media_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_render_contact_sheet`

Renderiza em paralelo (até 4 workers) um mosaico da timeline editada do projeto .kdenlive via melt + ffmpeg (com progresso MCP por frame e return_image=true opcional).

Parameters (required in **bold**) — `cols`, **`output_path`**, **`project_path`**, `return_image`, `rows`, `thumb_width`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "cols": {
      "default": 3,
      "type": "integer"
    },
    "output_path": {
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "return_image": {
      "default": false,
      "description": "Quando true, inclui também a imagem renderizada inline em base64 (type='image', até 4 MB) na resposta MCP.",
      "type": "boolean"
    },
    "rows": {
      "default": 2,
      "type": "integer"
    },
    "thumb_width": {
      "default": 640,
      "type": "integer"
    }
  },
  "required": [
    "project_path",
    "output_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_normalize_audio`

Mede o áudio via EBU R128/volumedetect e aplica automaticamente o filtro volume seguro sem clipping nem avisos do buffer sink.

Parameters (required in **bold**) — `entry_index`, `media_path`, **`project_path`**, `target_lufs`, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "entry_index": {
      "type": "integer"
    },
    "media_path": {
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "target_lufs": {
      "default": -14.0,
      "type": "number"
    },
    "track": {
      "default": "A1",
      "type": "string"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_add_cross_transition`

Atalho 1-chamada para transição A/B real com sobreposição (suporta V1->V2 e ping-pong V2->V1): insere o próximo clipe em to_track sobrepondo o final de from_track e adiciona transição luma (dissolve/wipe/iris) ou qtblend.

Parameters (required in **bold**) — `assets_dir`, `audio_to_track`, `from_track`, `in_tc`, `include_audio`, `luma_name`, **`media_path`**, `mlt_service`, `out_tc`, `overlap_s`, **`project_path`**, `reverse`, `softness`, `to_track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "assets_dir": {
      "type": "string"
    },
    "audio_to_track": {
      "default": "A2",
      "type": "string"
    },
    "from_track": {
      "default": "V1",
      "type": "string"
    },
    "in_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "include_audio": {
      "default": true,
      "description": "Se a mídia tiver áudio, adiciona também o áudio em audio_to_track com fade-in durante o overlap.",
      "type": "boolean"
    },
    "luma_name": {
      "description": "Máscara wipe opcional de assets/lumas/ (sem luma_name = dissolve suave).",
      "type": "string"
    },
    "media_path": {
      "type": "string"
    },
    "mlt_service": {
      "default": "luma",
      "type": "string"
    },
    "out_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "overlap_s": {
      "default": 0.5,
      "type": "number"
    },
    "project_path": {
      "type": "string"
    },
    "reverse": {
      "default": false,
      "type": "boolean"
    },
    "softness": {
      "default": 0.15,
      "type": "number"
    },
    "to_track": {
      "default": "V2",
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "media_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_batch_edit`

Executa múltiplas operações de edição no mesmo projeto .kdenlive em uma única transação atômica em memória (1 leitura, 1 save; rollback total em caso de erro; suporta dry_run=true e expected_mtime_ms anti-conflito).

Parameters (required in **bold**) — `dry_run`, `expected_mtime_ms`, **`operations`**, **`project_path`**, `stop_on_error`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "dry_run": {
      "default": false,
      "description": "Se true, simula todas as operações em memória e retorna o delta de duração sem salvar no disco.",
      "type": "boolean"
    },
    "expected_mtime_ms": {
      "description": "Opcional: mtime_ms obtido em kdenlive_inspect_project para abortar se o arquivo foi alterado externamente (ex.: GUI do Kdenlive).",
      "type": "integer"
    },
    "operations": {
      "items": {
        "properties": {
          "arguments": {
            "type": "object"
          },
          "tool": {
            "description": "Nome da ferramenta de edição (ex.: kdenlive_add_clip, kdenlive_split_clip, kdenlive_add_fade).",
            "type": "string"
          }
        },
        "required": [
          "tool"
        ],
        "type": "object"
      },
      "type": "array"
    },
    "project_path": {
      "type": "string"
    },
    "stop_on_error": {
      "default": true,
      "description": "Se true (padrão), qualquer erro aborta e não salva nada no disco (rollback).",
      "type": "boolean"
    }
  },
  "required": [
    "project_path",
    "operations"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_remove_transition`

Remove uma ou mais transições do tractor principal por transition_id, mlt_service ou a_track/b_track.

Parameters (required in **bold**) — `a_track`, `b_track`, `include_internal`, `mlt_service`, **`project_path`**, `transition_id`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "a_track": {
      "description": "Índice da faixa no tractor ou nome/ID da faixa (ex.: 0 ou 'V1').",
      "oneOf": [
        {
          "type": "integer"
        },
        {
          "type": "string"
        }
      ]
    },
    "b_track": {
      "description": "Índice da faixa no tractor ou nome/ID da faixa (ex.: 1 ou 'V2').",
      "oneOf": [
        {
          "type": "integer"
        },
        {
          "type": "string"
        }
      ]
    },
    "include_internal": {
      "default": false,
      "description": "Permite remover transições internas (internal_added=237) quando filtrando por service/tracks.",
      "type": "boolean"
    },
    "mlt_service": {
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "transition_id": {
      "type": "string"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_update_filter`

Atualiza parâmetros (params) e/ou in_tc/out_tc de um filtro existente preservando sua posição exata na pilha de filtros.

Parameters (required in **bold**) — `entry_index`, `filter_id`, `in_tc`, `mlt_service`, `out_tc`, `params`, **`project_path`**, **`track`**

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "entry_index": {
      "type": "integer"
    },
    "filter_id": {
      "type": "string"
    },
    "in_tc": {
      "description": "Novo início do filtro (passe '' para remover o recorte).",
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "mlt_service": {
      "type": "string"
    },
    "out_tc": {
      "description": "Novo fim do filtro (passe '' para remover o recorte).",
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "params": {
      "type": "object"
    },
    "project_path": {
      "type": "string"
    },
    "track": {
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "track"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_remove_marker`

Remove marcadores/guias da timeline por índice, texto do comentário, timestamp ou limpa todos (clear_all=true).

Parameters (required in **bold**) — `clear_all`, `comment`, `index`, **`project_path`**, `time_tc`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "clear_all": {
      "default": false,
      "type": "boolean"
    },
    "comment": {
      "type": "string"
    },
    "index": {
      "type": "integer"
    },
    "project_path": {
      "type": "string"
    },
    "time_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_remove_track`

Remove uma faixa do projeto e suas transições vinculadas, reindexando automaticamente a_track/b_track no tractor principal.

Parameters (required in **bold**) — **`project_path`**, **`track`**

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "project_path": {
      "type": "string"
    },
    "track": {
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "track"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_set_track_state`

Renomeia, muta (muted), oculta vídeo (hidden) ou bloqueia (locked) uma faixa do projeto.

Parameters (required in **bold**) — `hidden`, `locked`, `muted`, `name`, **`project_path`**, **`track`**

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "hidden": {
      "type": "boolean"
    },
    "locked": {
      "type": "boolean"
    },
    "muted": {
      "type": "boolean"
    },
    "name": {
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "track": {
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "track"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_update_title`

Edita texto, fonte, tamanho, cor, fundo, contorno ou alinhamento de um clipe de título (qtext ou kdenlivetitle) existente, preservando CDATA.

Parameters (required in **bold**) — `bg_color`, `color`, `font_family`, `font_size`, `halign`, `outline`, `outline_color`, **`producer_id`**, **`project_path`**, `text`, `valign`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "bg_color": {
      "type": "string"
    },
    "color": {
      "type": "string"
    },
    "font_family": {
      "type": "string"
    },
    "font_size": {
      "type": "integer"
    },
    "halign": {
      "enum": [
        "left",
        "center",
        "right"
      ],
      "type": "string"
    },
    "outline": {
      "type": "integer"
    },
    "outline_color": {
      "type": "string"
    },
    "producer_id": {
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "text": {
      "type": "string"
    },
    "valign": {
      "enum": [
        "top",
        "middle",
        "center",
        "bottom"
      ],
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "producer_id"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_add_fade`

Aplica fade-in e/ou fade-out de vídeo (brightness) ou áudio (volume) em 1 chamada, com frames exatos relativos ao clipe, faixa ou a todos os clipes da faixa (all_clips=true para micro-fades anti-clique).

Parameters (required in **bold**) — `all_clips`, `entry_index`, `fade_in_s`, `fade_out_s`, `kind`, `peak_level`, **`project_path`**, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "all_clips": {
      "default": false,
      "description": "Se true (sem entry_index), aplica o fade individualmente em cada clipe ('entry') da faixa.",
      "type": "boolean"
    },
    "entry_index": {
      "type": "integer"
    },
    "fade_in_s": {
      "default": 0.0,
      "type": "number"
    },
    "fade_out_s": {
      "default": 0.0,
      "type": "number"
    },
    "kind": {
      "description": "'video' ou 'audio' (auto-detectado pelo tipo da faixa se omitido).",
      "enum": [
        "video",
        "audio"
      ],
      "type": "string"
    },
    "peak_level": {
      "default": 1.0,
      "type": "number"
    },
    "project_path": {
      "type": "string"
    },
    "track": {
      "default": "V1",
      "type": "string"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_transform_clip`

Posiciona, redimensiona, rotaciona e ajusta opacidade de um clipe via qtblend (ideal para Picture-in-Picture, split-screen left_half/right_half e animações).

Parameters (required in **bold**) — `anchor`, `distort`, `end_opacity`, `end_scale`, `end_x`, `end_y`, `entry_index`, `height`, `margin`, `opacity`, **`project_path`**, `rotation`, `scale`, `track`, `width`, `x`, `y`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "anchor": {
      "default": "center",
      "description": "center | top_left | top_right | bottom_left | bottom_right | top_center | bottom_center | left_half | right_half",
      "enum": [
        "center",
        "top_left",
        "top_right",
        "bottom_left",
        "bottom_right",
        "top_center",
        "bottom_center",
        "left_half",
        "right_half"
      ],
      "type": "string"
    },
    "distort": {
      "default": false,
      "type": "boolean"
    },
    "end_opacity": {
      "type": "number"
    },
    "end_scale": {
      "type": "number"
    },
    "end_x": {
      "type": "number"
    },
    "end_y": {
      "type": "number"
    },
    "entry_index": {
      "type": "integer"
    },
    "height": {
      "type": "number"
    },
    "margin": {
      "default": 40.0,
      "type": "number"
    },
    "opacity": {
      "default": 1.0,
      "type": "number"
    },
    "project_path": {
      "type": "string"
    },
    "rotation": {
      "default": 0.0,
      "type": "number"
    },
    "scale": {
      "default": 1.0,
      "type": "number"
    },
    "track": {
      "default": "V1",
      "type": "string"
    },
    "width": {
      "type": "number"
    },
    "x": {
      "type": "number"
    },
    "y": {
      "type": "number"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_duck_audio`

Aplica audio ducking automático na faixa de música (A2) abaixando o volume suavemente durante os trechos de fala de voice_track, voice_media_path ou speech_segments.

Parameters (required in **bold**) — `attack_s`, `duck_volume`, `entry_index`, `min_silence_s`, `music_track`, `noise_db`, `normal_volume`, `padding_s`, **`project_path`**, `release_s`, `speech_segments`, `voice_media_path`, `voice_track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "attack_s": {
      "default": 0.15,
      "type": "number"
    },
    "duck_volume": {
      "default": 0.25,
      "type": "number"
    },
    "entry_index": {
      "type": "integer"
    },
    "min_silence_s": {
      "default": 0.4,
      "type": "number"
    },
    "music_track": {
      "default": "A2",
      "type": "string"
    },
    "noise_db": {
      "default": -35.0,
      "type": "number"
    },
    "normal_volume": {
      "default": 1.0,
      "type": "number"
    },
    "padding_s": {
      "default": 0.1,
      "type": "number"
    },
    "project_path": {
      "type": "string"
    },
    "release_s": {
      "default": 0.35,
      "type": "number"
    },
    "speech_segments": {
      "items": {
        "properties": {
          "end_s": {
            "type": "number"
          },
          "start_s": {
            "type": "number"
          }
        },
        "type": "object"
      },
      "type": "array"
    },
    "voice_media_path": {
      "type": "string"
    },
    "voice_track": {
      "default": "A1",
      "type": "string"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_validate_project`

Valida a integridade do projeto .kdenlive antes de exportar: mídias faltando, referências quebradas, ranges inválidos (out < in), índices de tractor e filtros problemáticos.

Parameters (required in **bold**) — `check_melt_filters`, **`project_path`**

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "check_melt_filters": {
      "default": false,
      "description": "Se true, valida também se cada mlt_service usado existe no melt instalado.",
      "type": "boolean"
    },
    "project_path": {
      "type": "string"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_undo`

Desfaz uma ou mais edições restaurando um snapshot automático salvo em .<projeto>.kdenlive.history/ (consumindo o snapshot restaurado para que chamadas consecutivas voltem múltiplos passos).

Parameters (required in **bold**) — **`project_path`**, `snapshot_id`, `steps`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "project_path": {
      "type": "string"
    },
    "snapshot_id": {
      "description": "ID específico de um snapshot retornado por kdenlive_list_snapshots (opcional; se omitido, usa steps).",
      "type": "string"
    },
    "steps": {
      "default": 1,
      "description": "Quantas edições voltar atrás (padrão: 1).",
      "minimum": 1,
      "type": "integer"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_redo`

Refaz uma ou mais edições desfeitas por kdenlive_undo restaurando o backup salvo em .<projeto>.kdenlive.history/.redo/ (empilhando o estado atual de volta em .history/ para permitir desfazer novamente).

Parameters (required in **bold**) — **`project_path`**, `snapshot_id`, `steps`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "project_path": {
      "type": "string"
    },
    "snapshot_id": {
      "description": "ID específico de redo_snapshots retornado por kdenlive_list_snapshots (opcional; se omitido, usa steps).",
      "type": "string"
    },
    "steps": {
      "default": 1,
      "description": "Quantas edições refazer (padrão: 1).",
      "minimum": 1,
      "type": "integer"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_list_snapshots`

Lista os snapshots automáticos de histórico (.kdenlive.history/) disponíveis para um projeto, ordenados do mais recente para o mais antigo.

Parameters (required in **bold**) — **`project_path`**

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "project_path": {
      "type": "string"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_export_chapters`

Exporta os marcadores/guias do projeto como capítulos formatados para YouTube (MM:SS / HH:MM:SS), FFmpeg ffmetadata (;FFMETADATA1) ou JSON estruturado.

Parameters (required in **bold**) — `format`, `output_path`, **`project_path`**

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "format": {
      "default": "youtube",
      "description": "Formato de saída: 'youtube', 'ffmetadata' ou 'json'.",
      "enum": [
        "youtube",
        "ffmetadata",
        "json"
      ],
      "type": "string"
    },
    "output_path": {
      "description": "Caminho opcional de arquivo para salvar o texto gerado.",
      "type": "string"
    },
    "project_path": {
      "type": "string"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_add_chroma_key`

Aplica recorte de fundo chroma key (avfilter.chromakey) com remoção de vazamento de cor (avfilter.despill) em uma faixa ou clipe.

Parameters (required in **bold**) — `blend`, `despill`, `despill_mix`, `despill_type`, `entry_index`, `in_tc`, `key_color`, `out_tc`, **`project_path`**, `similarity`, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "blend": {
      "default": 0.08,
      "description": "Suavização da borda (0.0 a 1.0).",
      "maximum": 1.0,
      "minimum": 0.0,
      "type": "number"
    },
    "despill": {
      "default": true,
      "description": "Se true (padrão), adiciona avfilter.despill para remover reflexo verde/azul nas bordas.",
      "type": "boolean"
    },
    "despill_mix": {
      "default": 0.5,
      "maximum": 1.0,
      "minimum": 0.0,
      "type": "number"
    },
    "despill_type": {
      "description": "Canal de despill ('green' ou 'blue'; auto-inferido de key_color se omitido).",
      "enum": [
        "green",
        "blue"
      ],
      "type": "string"
    },
    "entry_index": {
      "type": "integer"
    },
    "in_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "key_color": {
      "default": "0x00FF00",
      "description": "Cor chave em hex (ex.: '0x00FF00', '#00FF00', '0x0000FF').",
      "type": "string"
    },
    "out_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "project_path": {
      "type": "string"
    },
    "similarity": {
      "default": 0.15,
      "description": "Tolerância de cor (0.01 a 1.0).",
      "maximum": 1.0,
      "minimum": 0.01,
      "type": "number"
    },
    "track": {
      "default": "V2",
      "type": "string"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_add_styled_subtitles`

Converte um arquivo .srt em legendas .ass estilizadas (estilo Reels/Shorts/Cinema/Karaoke) com PlayResX/PlayResY do projeto e aplica avfilter.ass ou gera faixa separada com soft_sub_track=true.

Parameters (required in **bold**) — `alignment`, `ass_output_path`, `back_color`, `bold`, `border_style`, `entry_index`, `font_name`, `font_size`, `margin_l`, `margin_r`, `margin_v`, `max_chars_per_line`, `max_words_per_line`, `outline`, `outline_color`, `primary_color`, **`project_path`**, `secondary_color`, `secondary_position`, `secondary_srt_path`, `shadow`, `soft_sub_track`, `srt_output_path`, **`srt_path`**, `style_preset`, `track`, `uppercase`, `word_pop_scale`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "alignment": {
      "description": "Alinhamento numpad ASS (2 = inferior centro, 5 = centro, 8 = topo centro).",
      "maximum": 9,
      "minimum": 1,
      "type": "integer"
    },
    "ass_output_path": {
      "description": "Caminho opcional para salvar o .ass gerado (padrão: ao lado do projeto).",
      "type": "string"
    },
    "back_color": {
      "type": "string"
    },
    "bold": {
      "type": "boolean"
    },
    "border_style": {
      "description": "1 = contorno + sombra, 3 = caixa opaca/translúcida.",
      "enum": [
        1,
        3
      ],
      "type": "integer"
    },
    "entry_index": {
      "type": "integer"
    },
    "font_name": {
      "type": "string"
    },
    "font_size": {
      "type": "integer"
    },
    "margin_l": {
      "type": "integer"
    },
    "margin_r": {
      "type": "integer"
    },
    "margin_v": {
      "type": "integer"
    },
    "max_chars_per_line": {
      "minimum": 1,
      "type": "integer"
    },
    "max_words_per_line": {
      "minimum": 1,
      "type": "integer"
    },
    "outline": {
      "type": "number"
    },
    "outline_color": {
      "type": "string"
    },
    "primary_color": {
      "description": "Cor principal (#RRGGBB, #AARRGGBB ou ASS &HAABBGGRR).",
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "secondary_color": {
      "description": "Cor secundária (usada no preset karaoke_highlight).",
      "type": "string"
    },
    "secondary_position": {
      "default": "above",
      "enum": [
        "above",
        "below"
      ],
      "type": "string"
    },
    "secondary_srt_path": {
      "type": "string"
    },
    "shadow": {
      "type": "number"
    },
    "soft_sub_track": {
      "description": "Gera ASS separado sem aplicar filtro. Passe o caminho retornado ao exportador.",
      "type": "boolean"
    },
    "srt_output_path": {
      "description": "Exporta o texto primário com as quebras solicitadas em outro SRT.",
      "type": "string"
    },
    "srt_path": {
      "description": "Caminho do arquivo de legendas .srt.",
      "type": "string"
    },
    "style_preset": {
      "default": "reels_bold",
      "enum": [
        "reels_bold",
        "cinema_clean",
        "box_caption",
        "karaoke_highlight"
      ],
      "type": "string"
    },
    "track": {
      "default": "V1",
      "type": "string"
    },
    "uppercase": {
      "default": false,
      "type": "boolean"
    },
    "word_pop_scale": {
      "default": 1,
      "maximum": 3,
      "minimum": 1,
      "type": "number"
    }
  },
  "required": [
    "project_path",
    "srt_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_swap_proxy`

Alterna a mídia de um producer entre o arquivo proxy leve (mode='to_proxy', salvando o caminho original em kdenlive:original_resource) e o arquivo original de alta resolução (mode='to_original', individual ou all=true).

Parameters (required in **bold**) — `all`, **`mode`**, `producer_id`, **`project_path`**, `proxy_path`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "all": {
      "default": false,
      "description": "Em mode='to_original', restaura todos os producers com proxy ativo.",
      "type": "boolean"
    },
    "mode": {
      "description": "'to_proxy' troca o producer para o proxy; 'to_original' restaura o original.",
      "enum": [
        "to_proxy",
        "to_original"
      ],
      "type": "string"
    },
    "producer_id": {
      "description": "ID do producer alvo (obrigatório em 'to_proxy' e em 'to_original' quando all=false).",
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "proxy_path": {
      "description": "Caminho do arquivo proxy (obrigatório em mode='to_proxy').",
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "mode"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_stabilize_video`

Estabiliza um vídeo tremido em 2 passos usando FFmpeg vidstabdetect + vidstabtransform com codificação acelerada opcional e progresso em tempo real.

Parameters (required in **bold**) — `accuracy`, `hw_accel`, **`media_path`**, **`output_path`**, `shakiness`, `smoothing`, `zoom`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "accuracy": {
      "default": 15,
      "description": "Precisão da análise de movimento (1..15).",
      "maximum": 15,
      "minimum": 1,
      "type": "integer"
    },
    "hw_accel": {
      "default": "auto",
      "enum": [
        "auto",
        "cpu",
        "qsv",
        "nvenc",
        "amf",
        "vaapi",
        "videotoolbox"
      ],
      "type": "string"
    },
    "media_path": {
      "description": "Caminho do vídeo original a estabilizar.",
      "type": "string"
    },
    "output_path": {
      "description": "Caminho do vídeo estabilizado de saída.",
      "type": "string"
    },
    "shakiness": {
      "default": 5,
      "description": "Intensidade esperada de tremor (1..10).",
      "maximum": 10,
      "minimum": 1,
      "type": "integer"
    },
    "smoothing": {
      "default": 10,
      "description": "Número de frames de suavização da trajetória.",
      "maximum": 100,
      "minimum": 0,
      "type": "integer"
    },
    "zoom": {
      "default": 0.0,
      "description": "Zoom percentual extra para ocultar bordas (-100..100).",
      "type": "number"
    }
  },
  "required": [
    "media_path",
    "output_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_inspect_effectcraft`

Inspeciona um projeto EffectCraft (.ecproj/.ecprojx), template (.ectemplate com controles Essential Graphics), template local de assets/motion/ ou template built-in ('builtin:<id>'), listando composições, camadas, propriedades editáveis, saúde do projeto (expr.errors + library.missing) e todos os templates disponíveis.

Parameters (required in **bold**) — `assets_dir`, `check_health`, `comp`, `ecproj_path`, `layer`, `template`, `use_demo`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "assets_dir": {
      "type": "string"
    },
    "check_health": {
      "default": false,
      "description": "Quando true, executa expr.errors, library.missing e footage.missing no projeto inspecionado.",
      "type": "boolean"
    },
    "comp": {
      "description": "Nome ou ID da composição (opcional; padrão: composição ativa).",
      "type": "string"
    },
    "ecproj_path": {
      "description": "Caminho do arquivo .ecproj/.ectemplate ou nome do template em assets/motion/.",
      "type": "string"
    },
    "layer": {
      "description": "Nome, índice ('#1') ou ID da camada para inspecionar sua árvore de propriedades.",
      "type": "string"
    },
    "template": {
      "description": "Nome do template em assets/motion/ (ex.: 'lower_third_modern', 'title_kinetic_hero', 'callout_badge' com camadas Label/Value) ou template built-in do EffectCraft ('builtin:lower-third', 'builtin:title-card', 'builtin:vertical-story', etc.).",
      "type": "string"
    },
    "use_demo": {
      "default": false,
      "description": "Inspeciona o projeto demo embutido no EffectCraft.",
      "type": "boolean"
    }
  },
  "type": "object"
}
```

</details>

### `kdenlive_render_effectcraft`

Renderiza headless uma composição EffectCraft (.ecproj, template de assets/motion/, 'builtin:<id>', .ectemplate ou script JSX estilo After Effects) para vídeo com canal alpha (ProRes 4444 RGBA/WebM), sequência PNG, frame PNG de prévia ou contact-sheet multi-instantes (preview_times_s com return_image=true).

Parameters (required in **bold**) — `allow_missing_effects`, `assets_dir`, `audio`, `comp`, `ecproj_path`, `end_s`, `fit_mode`, `force_rerender`, `format`, `fps`, `gpu`, `height`, `output_path`, `preview_time_s`, `preview_times_s`, `property_overrides`, `prores_profile`, `quality`, `resolution`, `return_image`, `script`, `start_s`, `template`, `template_values`, `text_overrides`, `thumb_width`, `transparent`, `use_demo`, `webm_codec`, `width`, `work_area`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "allow_missing_effects": {
      "default": false,
      "description": "Permite renderizar mesmo com efeitos ausentes (--allow-missing-effects).",
      "type": "boolean"
    },
    "assets_dir": {
      "type": "string"
    },
    "audio": {
      "default": "auto",
      "description": "Política de faixa de áudio no render (--audio).",
      "enum": [
        "auto",
        "on",
        "off"
      ],
      "type": "string"
    },
    "comp": {
      "description": "Nome ou ID da composição a renderizar.",
      "type": "string"
    },
    "ecproj_path": {
      "description": "Caminho de um projeto .ecproj/.ectemplate/.jsx.",
      "type": "string"
    },
    "end_s": {
      "type": "number"
    },
    "fit_mode": {
      "default": "auto",
      "description": "Ajuste automático da composição quando width/height diferem da comp original.",
      "enum": [
        "auto",
        "scale",
        "reframe",
        "none"
      ],
      "type": "string"
    },
    "force_rerender": {
      "default": false,
      "description": "Ignora cache prévio e força re-render.",
      "type": "boolean"
    },
    "format": {
      "description": "Formato de saída (padrão: 'prores' com alpha ou 'h264' opaco; 'png' gera sequência <stem>_00000.png).",
      "enum": [
        "prores",
        "webm",
        "h264",
        "hevc",
        "av1",
        "png",
        "gif"
      ],
      "type": "string"
    },
    "fps": {
      "description": "FPS de saída (injetado em globalThis.KDENLIVE_FPS para scripts JSX).",
      "type": "number"
    },
    "gpu": {
      "default": true,
      "description": "Tenta compositor GPU (Vulkan/DX12/Metal) com fallback automático para CPU em falhas de GPU.",
      "type": "boolean"
    },
    "height": {
      "description": "Altura de referência injetada em globalThis.KDENLIVE_HEIGHT (e usada por fit_mode).",
      "type": "integer"
    },
    "output_path": {
      "description": "Caminho do vídeo/PNG de saída (opcional; gera em temp se omitido).",
      "type": "string"
    },
    "preview_time_s": {
      "description": "Se informado, renderiza apenas um frame PNG nesse instante em segundos.",
      "type": "number"
    },
    "preview_times_s": {
      "description": "Lista de até 16 instantes em segundos para renderizar um contact-sheet PNG (compatível com return_image=true).",
      "items": {
        "type": "number"
      },
      "maxItems": 16,
      "type": "array"
    },
    "property_overrides": {
      "description": "Lista de overrides de propriedade/keyframe/expressão (executados em lote num único processo). Cada item exige 'layer', 'path' e ao menos 'value' ou 'expression'.",
      "items": {
        "properties": {
          "expression": {
            "type": "string"
          },
          "layer": {
            "type": "string"
          },
          "path": {
            "type": "string"
          },
          "time": {
            "type": "number"
          },
          "value": {
            "oneOf": [
              {
                "type": "string"
              },
              {
                "type": "number"
              },
              {
                "type": "boolean"
              },
              {
                "items": {
                  "type": "number"
                },
                "type": "array"
              }
            ]
          }
        },
        "required": [
          "layer",
          "path"
        ],
        "type": "object"
      },
      "type": "array"
    },
    "prores_profile": {
      "default": "4444",
      "description": "Perfil ProRes (promovido para '4444' automaticamente quando transparent=true).",
      "enum": [
        "proxy",
        "lt",
        "standard",
        "hq",
        "4444",
        "4444xq"
      ],
      "type": "string"
    },
    "quality": {
      "default": "best",
      "description": "Qualidade de renderização ('draft' para iteração rápida).",
      "enum": [
        "best",
        "draft"
      ],
      "type": "string"
    },
    "resolution": {
      "default": "full",
      "description": "Escala de resolução do render (ex.: 'half'/'quarter' para rascunhos rápidos).",
      "enum": [
        "full",
        "half",
        "third",
        "quarter"
      ],
      "type": "string"
    },
    "return_image": {
      "default": false,
      "description": "Quando preview_time_s ou preview_times_s é usado, retorna o PNG inline na resposta MCP.",
      "type": "boolean"
    },
    "script": {
      "description": "Código JavaScript estilo After Effects (ExtendScript) para gerar a composição dinamicamente.",
      "type": "string"
    },
    "start_s": {
      "type": "number"
    },
    "template": {
      "description": "Template de assets/motion/ ('lower_third_modern', 'title_kinetic_hero', 'callout_badge' [Label/Value]) ou built-in ('builtin:lower-third', 'builtin:title-card', etc.).",
      "type": "string"
    },
    "template_values": {
      "additionalProperties": {
        "oneOf": [
          {
            "type": "string"
          },
          {
            "type": "number"
          },
          {
            "type": "boolean"
          },
          {
            "items": {
              "type": "number"
            },
            "type": "array"
          }
        ]
      },
      "description": "Valores JSON para controles Essential Graphics de templates .ectemplate.",
      "type": "object"
    },
    "text_overrides": {
      "additionalProperties": {
        "oneOf": [
          {
            "type": "string"
          },
          {
            "properties": {
              "applyFill": {
                "type": "boolean"
              },
              "applyStroke": {
                "type": "boolean"
              },
              "fill": {
                "oneOf": [
                  {
                    "type": "string"
                  },
                  {
                    "items": {
                      "type": "number"
                    },
                    "type": "array"
                  }
                ]
              },
              "font": {
                "type": "string"
              },
              "justify": {
                "type": "string"
              },
              "size": {
                "type": "number"
              },
              "stroke": {
                "oneOf": [
                  {
                    "type": "string"
                  },
                  {
                    "items": {
                      "type": "number"
                    },
                    "type": "array"
                  }
                ]
              },
              "strokeWidth": {
                "type": "number"
              },
              "style": {
                "type": "string"
              },
              "text": {
                "type": "string"
              },
              "tracking": {
                "type": "number"
              }
            },
            "type": "object"
          }
        ]
      },
      "description": "Mapa { \"Camada\": \"Novo Texto\" } ou { \"Camada\": { \"text\": \"...\", \"font\": \"...\", \"size\": 64, \"fill\": \"#FFFFFF\", \"stroke\": \"#000000\", \"strokeWidth\": 2 } }. Ex.: lower_third_modern/title_kinetic_hero usam Title/Subtitle; callout_badge usa Label/Value.",
      "type": "object"
    },
    "thumb_width": {
      "default": 640,
      "description": "Largura de cada miniatura ao usar preview_times_s.",
      "type": "integer"
    },
    "transparent": {
      "default": true,
      "description": "Mantém canal alpha (RGBA). Para h264/hevc/av1 assume false automaticamente se omitido.",
      "type": "boolean"
    },
    "use_demo": {
      "default": false,
      "type": "boolean"
    },
    "webm_codec": {
      "description": "Codec WebM quando format='webm'.",
      "enum": [
        "vp9",
        "av1"
      ],
      "type": "string"
    },
    "width": {
      "description": "Largura de referência injetada em globalThis.KDENLIVE_WIDTH (e usada por fit_mode).",
      "type": "integer"
    },
    "work_area": {
      "default": false,
      "description": "Renderiza apenas a work area da composição (--work-area).",
      "type": "boolean"
    }
  },
  "type": "object"
}
```

</details>

### `kdenlive_add_motion_graphic`

Ponte estilo 'Dynamic Link' entre EffectCraft e Kdenlive: renderiza (com cache determinístico em .motion_cache/) um template de assets/motion/, 'builtin:<id>', projeto .ecproj ou script JSX no FPS/resolução do projeto Kdenlive, insere na timeline (V2+) com alpha-over e grava metadados lossless kdenlive:ec_* no producer.

Parameters (required in **bold**) — `allow_missing_effects`, `assets_dir`, `audio`, `base_track`, `blend_mode`, `clamp_to_video`, `comp`, `duration`, `ecproj_path`, `end_s`, `fit_mode`, `force_rerender`, `format`, `gpu`, `opacity`, `output_path`, `position_tc`, **`project_path`**, `property_overrides`, `prores_profile`, `quality`, `resolution`, `script`, `start_s`, `template`, `template_values`, `text_overrides`, `track`, `transparent`, `use_demo`, `webm_codec`, `work_area`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "allow_missing_effects": {
      "default": false,
      "type": "boolean"
    },
    "assets_dir": {
      "type": "string"
    },
    "audio": {
      "default": "auto",
      "enum": [
        "auto",
        "on",
        "off"
      ],
      "type": "string"
    },
    "base_track": {
      "default": "V1",
      "description": "Faixa base abaixo do motion graphic.",
      "type": "string"
    },
    "blend_mode": {
      "default": "normal",
      "description": "Modo de composição (padrão 'normal' para alpha-over RGBA nativo).",
      "enum": [
        "normal",
        "screen",
        "plus",
        "overlay",
        "multiply",
        "lighten",
        "darken"
      ],
      "type": "string"
    },
    "clamp_to_video": {
      "default": true,
      "type": "boolean"
    },
    "comp": {
      "type": "string"
    },
    "duration": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "ecproj_path": {
      "description": "Caminho de um arquivo .ecproj/.ectemplate/.jsx customizado.",
      "type": "string"
    },
    "end_s": {
      "type": "number"
    },
    "fit_mode": {
      "default": "auto",
      "description": "Adapta composição à resolução do projeto ('auto' usa comp.scale na mesma proporção ou comp.settings anchor=4 em proporção diferente).",
      "enum": [
        "auto",
        "scale",
        "reframe",
        "none"
      ],
      "type": "string"
    },
    "force_rerender": {
      "default": false,
      "description": "Ignora .motion_cache/ e força re-renderização.",
      "type": "boolean"
    },
    "format": {
      "default": "prores",
      "enum": [
        "prores",
        "webm",
        "h264",
        "hevc",
        "av1"
      ],
      "type": "string"
    },
    "gpu": {
      "default": true,
      "type": "boolean"
    },
    "opacity": {
      "default": 1.0,
      "maximum": 1.0,
      "minimum": 0.0,
      "type": "number"
    },
    "output_path": {
      "description": "Caminho opcional do vídeo renderizado (padrão: .<projeto>.motion_cache/<nome>_<hash12>.<ext>).",
      "type": "string"
    },
    "position_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "project_path": {
      "description": "Caminho do projeto .kdenlive alvo.",
      "type": "string"
    },
    "property_overrides": {
      "description": "Lista de overrides de propriedade/keyframe/expressão (executados em lote num único processo). Cada item exige 'layer', 'path' e ao menos 'value' ou 'expression'.",
      "items": {
        "properties": {
          "expression": {
            "type": "string"
          },
          "layer": {
            "type": "string"
          },
          "path": {
            "type": "string"
          },
          "time": {
            "type": "number"
          },
          "value": {
            "oneOf": [
              {
                "type": "string"
              },
              {
                "type": "number"
              },
              {
                "type": "boolean"
              },
              {
                "items": {
                  "type": "number"
                },
                "type": "array"
              }
            ]
          }
        },
        "required": [
          "layer",
          "path"
        ],
        "type": "object"
      },
      "type": "array"
    },
    "prores_profile": {
      "default": "4444",
      "enum": [
        "proxy",
        "lt",
        "standard",
        "hq",
        "4444",
        "4444xq"
      ],
      "type": "string"
    },
    "quality": {
      "default": "best",
      "enum": [
        "best",
        "draft"
      ],
      "type": "string"
    },
    "resolution": {
      "default": "full",
      "enum": [
        "full",
        "half",
        "third",
        "quarter"
      ],
      "type": "string"
    },
    "script": {
      "description": "Script JS estilo After Effects (recebe globalThis.KDENLIVE_WIDTH, KDENLIVE_HEIGHT e KDENLIVE_FPS automaticamente).",
      "type": "string"
    },
    "start_s": {
      "type": "number"
    },
    "template": {
      "description": "Template em assets/motion/ ('lower_third_modern', 'title_kinetic_hero', 'callout_badge' [Label/Value]) ou built-in ('builtin:lower-third', 'builtin:title-card', 'builtin:vertical-story', etc.).",
      "type": "string"
    },
    "template_values": {
      "additionalProperties": {
        "oneOf": [
          {
            "type": "string"
          },
          {
            "type": "number"
          },
          {
            "type": "boolean"
          },
          {
            "items": {
              "type": "number"
            },
            "type": "array"
          }
        ]
      },
      "description": "Valores JSON para controles Essential Graphics de templates .ectemplate.",
      "type": "object"
    },
    "text_overrides": {
      "additionalProperties": {
        "oneOf": [
          {
            "type": "string"
          },
          {
            "properties": {
              "applyFill": {
                "type": "boolean"
              },
              "applyStroke": {
                "type": "boolean"
              },
              "fill": {
                "oneOf": [
                  {
                    "type": "string"
                  },
                  {
                    "items": {
                      "type": "number"
                    },
                    "type": "array"
                  }
                ]
              },
              "font": {
                "type": "string"
              },
              "justify": {
                "type": "string"
              },
              "size": {
                "type": "number"
              },
              "stroke": {
                "oneOf": [
                  {
                    "type": "string"
                  },
                  {
                    "items": {
                      "type": "number"
                    },
                    "type": "array"
                  }
                ]
              },
              "strokeWidth": {
                "type": "number"
              },
              "style": {
                "type": "string"
              },
              "text": {
                "type": "string"
              },
              "tracking": {
                "type": "number"
              }
            },
            "type": "object"
          }
        ]
      },
      "description": "Mapa { \"Camada\": \"Novo Texto\" } ou { \"Camada\": { \"text\": \"...\", \"font\": \"...\", \"size\": 64, \"fill\": \"#FFFFFF\", \"stroke\": \"#000000\", \"strokeWidth\": 2 } }. Ex.: lower_third_modern/title_kinetic_hero usam Title/Subtitle; callout_badge usa Label/Value.",
      "type": "object"
    },
    "track": {
      "default": "V2",
      "description": "Faixa de vídeo superior onde inserir o motion graphic.",
      "type": "string"
    },
    "transparent": {
      "default": true,
      "type": "boolean"
    },
    "use_demo": {
      "default": false,
      "type": "boolean"
    },
    "webm_codec": {
      "enum": [
        "vp9",
        "av1"
      ],
      "type": "string"
    },
    "work_area": {
      "default": false,
      "type": "boolean"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_list_motion_graphics`

Lista todos os motion graphics EffectCraft (Dynamic Link) presentes no projeto .kdenlive, cruzando metadados lossless kdenlive:ec_* com posições na timeline e verificando arquivos obsoletos (stale) ou em tier 'draft' que precisam de conform.

Parameters (required in **bold**) — `assets_dir`, `check_stale`, **`project_path`**

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "assets_dir": {
      "description": "Pasta opcional sobrescrevendo assets/.",
      "type": "string"
    },
    "check_stale": {
      "default": true,
      "description": "Se true (padrão), verifica se a fonte mudou desde o último render ou se o vídeo renderizado está ausente.",
      "type": "boolean"
    },
    "project_path": {
      "description": "Caminho do projeto .kdenlive.",
      "type": "string"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_update_motion_graphic`

Atualiza um motion graphic EffectCraft existente in-place (mesclando text_overrides, property_overrides, template_values ou opções de render/qualidade), re-renderizando com cache content-addressed em .<projeto>.motion_cache/ e preservando posição, filtros MLT, blend e transições na timeline.

Parameters (required in **bold**) — `assets_dir`, `comp`, `duration`, `end_s`, `entry_index`, `fit_mode`, `force_rerender`, `format`, `fps`, `gpu`, `motion_id`, `producer_id`, **`project_path`**, `property_overrides`, `prores_profile`, `quality`, `replace_property_overrides`, `resolution`, `start_s`, `template_values`, `text_overrides`, `track`, `transparent`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "assets_dir": {
      "type": "string"
    },
    "comp": {
      "description": "Sobrescreve o nome/ID da composição EffectCraft.",
      "type": "string"
    },
    "duration": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "end_s": {
      "minimum": 0.04,
      "type": "number"
    },
    "entry_index": {
      "description": "Índice do clipe na faixa (usado junto com track).",
      "minimum": 0,
      "type": "integer"
    },
    "fit_mode": {
      "description": "Modo de adaptação de resolução ao projeto.",
      "enum": [
        "auto",
        "contain",
        "cover",
        "stretch",
        "none"
      ],
      "type": "string"
    },
    "force_rerender": {
      "default": false,
      "description": "Ignora cache content-addressed e força nova renderização.",
      "type": "boolean"
    },
    "format": {
      "enum": [
        "prores",
        "webm",
        "h264",
        "hevc",
        "av1"
      ],
      "type": "string"
    },
    "fps": {
      "minimum": 1.0,
      "type": "number"
    },
    "gpu": {
      "default": true,
      "type": "boolean"
    },
    "motion_id": {
      "description": "UUID lossless (kdenlive:ec_id) retornado por kdenlive_list_motion_graphics.",
      "type": "string"
    },
    "producer_id": {
      "description": "ID do <producer> no MLT (alternativa a motion_id).",
      "type": "string"
    },
    "project_path": {
      "description": "Caminho do projeto .kdenlive.",
      "type": "string"
    },
    "property_overrides": {
      "description": "Overrides de propriedades/keyframes/expressões a mesclar por (layer, path, time).",
      "items": {
        "properties": {
          "expression": {
            "description": "Expressão JS opcional para a propriedade.",
            "type": "string"
          },
          "layer": {
            "description": "Nome, índice ('#1') ou ID da camada.",
            "type": "string"
          },
          "path": {
            "description": "Caminho da propriedade (ex.: 'transform/position', 'text/sourceText').",
            "type": "string"
          },
          "time": {
            "description": "Instante em segundos para keyframe opcional.",
            "type": "number"
          },
          "value": {
            "oneOf": [
              {
                "type": "string"
              },
              {
                "type": "number"
              },
              {
                "type": "boolean"
              },
              {
                "items": {
                  "type": "number"
                },
                "type": "array"
              }
            ]
          }
        },
        "required": [
          "layer",
          "path"
        ],
        "type": "object"
      },
      "type": "array"
    },
    "prores_profile": {
      "enum": [
        "proxy",
        "lt",
        "standard",
        "hq",
        "4444",
        "4444xq"
      ],
      "type": "string"
    },
    "quality": {
      "description": "Qualidade de render ('draft' marca tier='draft', 'best' promove a 'master').",
      "enum": [
        "best",
        "draft"
      ],
      "type": "string"
    },
    "replace_property_overrides": {
      "default": false,
      "description": "Se true, substitui completamente a lista anterior de property_overrides em vez de mesclar.",
      "type": "boolean"
    },
    "resolution": {
      "description": "Resolução de render.",
      "enum": [
        "full",
        "half",
        "third",
        "quarter"
      ],
      "type": "string"
    },
    "start_s": {
      "minimum": 0.0,
      "type": "number"
    },
    "template_values": {
      "additionalProperties": {
        "oneOf": [
          {
            "type": "string"
          },
          {
            "type": "number"
          },
          {
            "type": "boolean"
          },
          {
            "type": "null"
          },
          {
            "items": {
              "type": "number"
            },
            "type": "array"
          }
        ]
      },
      "description": "Merge parcial de valores para templates .ectemplate.",
      "type": "object"
    },
    "text_overrides": {
      "additionalProperties": {
        "oneOf": [
          {
            "type": "string"
          },
          {
            "type": "null"
          }
        ]
      },
      "description": "Merge parcial de textos { \"Camada\": \"Novo texto\" } (passe null para remover um override).",
      "type": "object"
    },
    "track": {
      "description": "Faixa do clipe (usado junto com entry_index como alternativa a motion_id).",
      "type": "string"
    },
    "transparent": {
      "type": "boolean"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_clean_motion_cache`

Audita e limpa arquivos órfãos e sobras temporárias (.effectcraft-cleanup-*) em .<projeto>.motion_cache/, preservando tudo que está referenciado no .kdenlive atual e (opcionalmente) nos snapshots de histórico.

Parameters (required in **bold**) — `dry_run`, `keep_referenced_by_snapshots`, **`project_path`**

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "dry_run": {
      "default": true,
      "description": "Se true (padrão), apenas calcula bytes liberáveis e lista órfãos sem remover nada.",
      "type": "boolean"
    },
    "keep_referenced_by_snapshots": {
      "default": true,
      "description": "Se true (padrão), preserva arquivos referenciados pelos snapshots em .<projeto>.kdenlive.history/.",
      "type": "boolean"
    },
    "project_path": {
      "description": "Caminho do projeto .kdenlive.",
      "type": "string"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_add_stinger_transition`

Insere uma transição stinger animada com transparência RGBA (EffectCraft) alinhada exatamente ao instante do corte (cut_tc - duration * cover_frame_ratio) em V2+, com SFX sincronizado opcional em A2+.

Parameters (required in **bold**) — `assets_dir`, `base_track`, `clamp_to_video`, `comp`, `cover_frame_ratio`, **`cut_tc`**, `duration`, `ecproj_path`, `format`, `gpu`, **`project_path`**, `property_overrides`, `prores_profile`, `quality`, `resolution`, `script`, `sfx`, `sfx_track`, `sfx_volume_db`, `template`, `template_values`, `text_overrides`, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "assets_dir": {
      "type": "string"
    },
    "base_track": {
      "default": "V1",
      "type": "string"
    },
    "clamp_to_video": {
      "default": true,
      "type": "boolean"
    },
    "comp": {
      "type": "string"
    },
    "cover_frame_ratio": {
      "default": 0.5,
      "description": "Fração (0.05 a 0.95) onde o stinger cobre 100% da tela (padrão 0.5 = metade).",
      "maximum": 0.95,
      "minimum": 0.05,
      "type": "number"
    },
    "cut_tc": {
      "description": "Instante exato do corte na timeline (segundos ou timecode HH:MM:SS.mmm).",
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "duration": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "ecproj_path": {
      "description": "Caminho alternativo de um projeto .ecproj/.ectemplate/.jsx customizado.",
      "type": "string"
    },
    "format": {
      "enum": [
        "prores",
        "webm",
        "h264",
        "hevc",
        "av1"
      ],
      "type": "string"
    },
    "gpu": {
      "default": true,
      "type": "boolean"
    },
    "project_path": {
      "description": "Caminho do projeto .kdenlive.",
      "type": "string"
    },
    "property_overrides": {
      "items": {
        "properties": {
          "expression": {
            "description": "Expressão JS opcional para a propriedade.",
            "type": "string"
          },
          "layer": {
            "description": "Nome, índice ('#1') ou ID da camada.",
            "type": "string"
          },
          "path": {
            "description": "Caminho da propriedade (ex.: 'transform/position', 'text/sourceText').",
            "type": "string"
          },
          "time": {
            "description": "Instante em segundos para keyframe opcional.",
            "type": "number"
          },
          "value": {
            "oneOf": [
              {
                "type": "string"
              },
              {
                "type": "number"
              },
              {
                "type": "boolean"
              },
              {
                "items": {
                  "type": "number"
                },
                "type": "array"
              }
            ]
          }
        },
        "required": [
          "layer",
          "path"
        ],
        "type": "object"
      },
      "type": "array"
    },
    "prores_profile": {
      "enum": [
        "proxy",
        "lt",
        "standard",
        "hq",
        "4444",
        "4444xq"
      ],
      "type": "string"
    },
    "quality": {
      "enum": [
        "best",
        "draft"
      ],
      "type": "string"
    },
    "resolution": {
      "enum": [
        "full",
        "half",
        "third",
        "quarter"
      ],
      "type": "string"
    },
    "script": {
      "description": "Script JSX alternativo para gerar o stinger dinamicamente.",
      "type": "string"
    },
    "sfx": {
      "description": "Nome do SFX em assets/sfx/ ou caminho de áudio (ex.: 'cinematic_whoosh').",
      "type": "string"
    },
    "sfx_track": {
      "default": "A2",
      "type": "string"
    },
    "sfx_volume_db": {
      "default": -6.0,
      "description": "Volume do SFX em dB (padrão -6.0 dB).",
      "maximum": 24.0,
      "minimum": -70.0,
      "type": "number"
    },
    "template": {
      "default": "stinger_wipe_modern",
      "description": "Nome do template stinger em assets/motion/.",
      "type": "string"
    },
    "template_values": {
      "additionalProperties": {
        "oneOf": [
          {
            "type": "string"
          },
          {
            "type": "number"
          },
          {
            "type": "boolean"
          },
          {
            "items": {
              "type": "number"
            },
            "type": "array"
          }
        ]
      },
      "type": "object"
    },
    "text_overrides": {
      "additionalProperties": {
        "type": "string"
      },
      "type": "object"
    },
    "track": {
      "default": "V2",
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "cut_tc"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_sync_motion_graphics`

Gera e posiciona motion graphics EffectCraft sincronizados automaticamente com marcadores/capítulos do projeto ('markers'), batidas detectadas no áudio ('beats') ou legendas cinéticas a partir de um arquivo .srt ('subtitles').

Parameters (required in **bold**) — `assets_dir`, `base_track`, `beats_source_media`, `duration`, `format`, `gpu`, `max_items`, `min_beat_strength`, **`mode`**, **`project_path`**, `prores_profile`, `quality`, `resolution`, `sensitivity`, `srt_path`, `style_overrides`, `template`, `text_preset`, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "assets_dir": {
      "type": "string"
    },
    "base_track": {
      "default": "V1",
      "type": "string"
    },
    "beats_source_media": {
      "description": "Arquivo de áudio/vídeo para detectar batidas (quando mode='beats'; tenta primeira mídia do projeto se omitido).",
      "type": "string"
    },
    "duration": {
      "default": 3.0,
      "description": "Duração alvo em segundos de cada gráfico (markers/beats).",
      "maximum": 60.0,
      "minimum": 0.1,
      "type": "number"
    },
    "format": {
      "enum": [
        "prores",
        "webm",
        "h264",
        "hevc",
        "av1"
      ],
      "type": "string"
    },
    "gpu": {
      "default": true,
      "type": "boolean"
    },
    "max_items": {
      "default": 20,
      "description": "Limite máximo de itens inseridos (1 a 50).",
      "maximum": 50,
      "minimum": 1,
      "type": "integer"
    },
    "min_beat_strength": {
      "default": 0.65,
      "description": "Força mínima (0.0 a 1.0) das batidas usadas no modo 'beats'.",
      "maximum": 1.0,
      "minimum": 0.0,
      "type": "number"
    },
    "mode": {
      "description": "Modo de sincronização: 'markers', 'beats' ou 'subtitles'.",
      "enum": [
        "markers",
        "beats",
        "subtitles"
      ],
      "type": "string"
    },
    "project_path": {
      "description": "Caminho do projeto .kdenlive.",
      "type": "string"
    },
    "prores_profile": {
      "enum": [
        "proxy",
        "lt",
        "standard",
        "hq",
        "4444",
        "4444xq"
      ],
      "type": "string"
    },
    "quality": {
      "enum": [
        "best",
        "draft"
      ],
      "type": "string"
    },
    "resolution": {
      "enum": [
        "full",
        "half",
        "third",
        "quarter"
      ],
      "type": "string"
    },
    "sensitivity": {
      "default": 1.35,
      "description": "Sensibilidade do detector de batidas.",
      "maximum": 4.0,
      "minimum": 1.05,
      "type": "number"
    },
    "srt_path": {
      "description": "Caminho do arquivo .srt (obrigatório quando mode='subtitles').",
      "type": "string"
    },
    "style_overrides": {
      "description": "Ajustes opcionais de tipografia, camadas ou rótulos.",
      "properties": {
        "color": {
          "type": "string"
        },
        "font_size": {
          "type": "number"
        },
        "labels": {
          "items": {
            "type": "string"
          },
          "type": "array"
        },
        "stroke_color": {
          "type": "string"
        },
        "stroke_width": {
          "type": "number"
        },
        "subtitle_layer": {
          "type": "string"
        },
        "title_layer": {
          "type": "string"
        },
        "uppercase": {
          "type": "boolean"
        },
        "y_ratio": {
          "type": "number"
        }
      },
      "type": "object"
    },
    "template": {
      "description": "Template de assets/motion/ (padrão: 'chapter_title_card' para markers, 'callout_badge' para beats).",
      "type": "string"
    },
    "text_preset": {
      "default": "bounceInWords",
      "description": "Preset de animação de texto para legendas cinéticas (mode='subtitles').",
      "enum": [
        "typewriter",
        "fadeUpCharacters",
        "bounceInWords",
        "trackingIn",
        "scramble",
        "blurIn",
        "jitter",
        "dropInLines"
      ],
      "type": "string"
    },
    "track": {
      "default": "V2",
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "mode"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_create_effectcraft_template`

Empacota um projeto .ecproj ou script JSX em um Essential Graphics Template reutilizável (.ectemplate) com controles expostos (essential.addProperty), substituições de mídia (essential.addMedia) e regiões de tempo responsivo (comp.responsiveTime intro/outro).

Parameters (required in **bold**) — `assets_dir`, `comp`, `exposed_controls`, `media_replacements`, `output_path`, `responsive_time`, `script`, `source_ecproj`, **`template_name`**

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "assets_dir": {
      "type": "string"
    },
    "comp": {
      "default": "-",
      "description": "Nome ou ID da composição primária (padrão '-' = composição ativa).",
      "type": "string"
    },
    "exposed_controls": {
      "description": "Propriedades expostas no painel Essential Graphics via essential.addProperty.",
      "items": {
        "properties": {
          "as": {
            "description": "Modo opcional de exposição ('font' ou 'scale').",
            "enum": [
              "font",
              "scale"
            ],
            "type": "string"
          },
          "group": {
            "description": "ID opcional do grupo de controles.",
            "type": "string"
          },
          "layer": {
            "description": "Nome, '#n' ou ID da camada.",
            "type": "string"
          },
          "name": {
            "description": "Rótulo amigável do controle.",
            "type": "string"
          },
          "path": {
            "description": "Caminho da propriedade (ex.: 'text/sourceText', 'transform/opacity').",
            "type": "string"
          }
        },
        "required": [
          "layer",
          "path"
        ],
        "type": "object"
      },
      "type": "array"
    },
    "media_replacements": {
      "description": "Camadas expostas como Media Replacement via essential.addMedia.",
      "items": {
        "properties": {
          "group": {
            "type": "string"
          },
          "layer": {
            "description": "Nome, '#n' ou ID da camada de mídia/precomp.",
            "type": "string"
          },
          "name": {
            "description": "Rótulo amigável do slot de mídia.",
            "type": "string"
          }
        },
        "required": [
          "layer"
        ],
        "type": "object"
      },
      "type": "array"
    },
    "output_path": {
      "description": "Caminho de saída do .ectemplate (se omitido ou sem separador, salva em assets/motion/<template_name>.ectemplate).",
      "type": "string"
    },
    "responsive_time": {
      "description": "Regiões protegidas de Responsive Design — Time (intro/outro em segundos).",
      "properties": {
        "intro_s": {
          "description": "Duração da região protegida de entrada (0 até intro_s).",
          "minimum": 0.01,
          "type": "number"
        },
        "outro_s": {
          "description": "Duração da região protegida de saída (final - outro_s até o final).",
          "minimum": 0.01,
          "type": "number"
        }
      },
      "type": "object"
    },
    "script": {
      "description": "Script JSX alternativo para gerar a composição antes de exportar o template.",
      "type": "string"
    },
    "source_ecproj": {
      "description": "Caminho de um .ecproj existente ou nome de template em assets/motion/.",
      "type": "string"
    },
    "template_name": {
      "description": "Nome do template a criar (ex.: 'brand_lower_third').",
      "type": "string"
    }
  },
  "required": [
    "template_name"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_add_library`

Registra uma pasta local de assets (LUTs, lumas, overlays, SFX, música, templates EffectCraft, Lottie, AEP, modelos 3D, fontes, footage, títulos) em ~/.kdenlive-mcp/libraries.json, indexa imediatamente e verifica acessibilidade no sandbox do EffectCraft.

Parameters (required in **bold**) — `default_category`, `id`, `name`, **`path`**, `priority`, `read_only`, `tags`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "default_category": {
      "description": "Categoria padrão para arquivos colocados diretamente na raiz da pasta.",
      "enum": [
        "lut",
        "luma",
        "overlay",
        "sfx",
        "music",
        "motion",
        "lottie",
        "aep",
        "model",
        "font",
        "footage",
        "title",
        "preset"
      ],
      "type": "string"
    },
    "id": {
      "description": "Identificador curto opcional (ex.: 'studio-main', 'models-3d'). Derivado do nome da pasta se omitido.",
      "type": "string"
    },
    "name": {
      "description": "Nome amigável da biblioteca.",
      "type": "string"
    },
    "path": {
      "description": "Caminho absoluto do diretório local da biblioteca.",
      "type": "string"
    },
    "priority": {
      "default": 100,
      "description": "Prioridade na resolução de nomes ambíguos (maior vence; bundled = 60).",
      "type": "integer"
    },
    "read_only": {
      "default": true,
      "description": "Se true (padrão), impede escritas/downloads dentro desta pasta.",
      "type": "boolean"
    },
    "tags": {
      "items": {
        "type": "string"
      },
      "type": "array"
    }
  },
  "required": [
    "path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_remove_library`

Remove uma biblioteca local registrada em ~/.kdenlive-mcp/libraries.json (nunca apaga os arquivos do usuário no disco).

Parameters (required in **bold**) — `delete_cache`, **`id`**

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "delete_cache": {
      "default": true,
      "type": "boolean"
    },
    "id": {
      "description": "ID da biblioteca registrada.",
      "type": "string"
    }
  },
  "required": [
    "id"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_list_libraries`

Lista todas as bibliotecas ativas (usuário, KDENLIVE_LIBRARY_PATHS, downloads externos, bundled e pastas nativas do Kdenlive/EffectCraft) com contagem por categoria, diagnóstico do sandbox EffectCraft e status dos provedores externos.

Parameters (required in **bold**) — `refresh`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "refresh": {
      "default": false,
      "type": "boolean"
    }
  },
  "type": "object"
}
```

</details>

### `kdenlive_search_library`

Busca rápida e paginada em todas as bibliotecas locais ativas por texto, categoria (model, motion, lottie, aep, lut, luma, overlay, sfx, music, font, footage, title, preset), biblioteca, tags, extensão ou proporção.

Parameters (required in **bold**) — `aspect_ratio`, `category`, `ext`, `library`, `limit`, `offset`, `query`, `refresh`, `tags`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "aspect_ratio": {
      "description": "Filtra por proporção (ex.: '16:9', '9:16').",
      "type": "string"
    },
    "category": {
      "default": "all",
      "enum": [
        "all",
        "lut",
        "luma",
        "overlay",
        "sfx",
        "music",
        "motion",
        "lottie",
        "aep",
        "model",
        "font",
        "footage",
        "title",
        "preset"
      ],
      "type": "string"
    },
    "ext": {
      "description": "Filtra por extensão (ex.: 'glb', 'cube', 'wav', 'ectemplate').",
      "type": "string"
    },
    "library": {
      "description": "Filtra por ID específico de biblioteca (ex.: 'bundled', 'studio-main').",
      "type": "string"
    },
    "limit": {
      "default": 50,
      "maximum": 500,
      "minimum": 1,
      "type": "integer"
    },
    "offset": {
      "default": 0,
      "minimum": 0,
      "type": "integer"
    },
    "query": {
      "type": "string"
    },
    "refresh": {
      "default": false,
      "type": "boolean"
    },
    "tags": {
      "items": {
        "type": "string"
      },
      "type": "array"
    }
  },
  "type": "object"
}
```

</details>

### `kdenlive_sync_library`

Reindexa uma ou todas as bibliotecas locais atualizando o cache incremental em ~/.kdenlive-mcp/cache/.

Parameters (required in **bold**) — `deep_probe`, `library`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "deep_probe": {
      "default": false,
      "type": "boolean"
    },
    "library": {
      "description": "ID opcional de uma biblioteca específica; omite para reindexar todas.",
      "type": "string"
    }
  },
  "type": "object"
}
```

</details>

### `kdenlive_stage_asset`

Faz staging seguro (hardlink no mesmo volume ou cópia deduplicada por hash, preservando texturas/buffers de .gltf) de um asset externo para dentro do diretório do projeto, permitindo acesso pelo servidor MCP sandboxed do EffectCraft.

Parameters (required in **bold**) — **`asset`**, `category`, `persistent`, `project_path`, `target_dir`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "asset": {
      "description": "Caminho absoluto, nome ou referência qualificada '<lib_id>:<caminho>'.",
      "type": "string"
    },
    "category": {
      "description": "Categoria opcional para desambiguar a busca por nome.",
      "type": "string"
    },
    "persistent": {
      "default": false,
      "description": "Se true, salva em <projeto>/imports/ em vez do cache temporário.",
      "type": "boolean"
    },
    "project_path": {
      "description": "Caminho do .kdenlive alvo (staging em .<projeto>.motion_cache/staged/ ou imports/).",
      "type": "string"
    },
    "target_dir": {
      "description": "Diretório alternativo de destino caso não passe project_path.",
      "type": "string"
    }
  },
  "required": [
    "asset"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_fetch_asset`

Busca ou baixa assets de provedores externos OFICIAIS e OPCIONAIS (desligados por padrão; requer opt-in em ~/.kdenlive-mcp/libraries.json). Onda 1 zero-auth: kde_store, polyhaven, ambientcg, fontsource, openverse, noto_lottie. BYOK: pexels (photo/video), pixabay (video ou sfx com PIXABAY_AUDIO_CATALOG), freesound (prévias SFX). Repita category no download. Salva cache local + sidecar .meta.json de licença/créditos.

Parameters (required in **bold**) — `action`, `allow_non_commercial`, `asset_id`, `category`, `limit`, **`provider`**, `query`, `stage_to_project`, `target_library`, `variant`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "action": {
      "default": "search",
      "enum": [
        "search",
        "download"
      ],
      "type": "string"
    },
    "allow_non_commercial": {
      "default": false,
      "description": "Por padrão filtra apenas licenças comerciais (CC0, CC-BY, OFL, Apache).",
      "type": "boolean"
    },
    "asset_id": {
      "description": "ID do asset retornado pela busca (obrigatório em action='download').",
      "type": "string"
    },
    "category": {
      "description": "Subcategoria opcional (ex.: 'model', 'hdri', 'lut', 'luma', 'sfx', 'music', 'image').",
      "type": "string"
    },
    "limit": {
      "default": 15,
      "maximum": 50,
      "minimum": 1,
      "type": "integer"
    },
    "provider": {
      "enum": [
        "kde_store",
        "polyhaven",
        "ambientcg",
        "fontsource",
        "openverse",
        "noto_lottie",
        "pexels",
        "pixabay",
        "freesound"
      ],
      "type": "string"
    },
    "query": {
      "description": "Termo de busca (quando action='search').",
      "type": "string"
    },
    "stage_to_project": {
      "description": "Caminho opcional de .kdenlive/diretório para já fazer staging após o download.",
      "type": "string"
    },
    "target_library": {
      "description": "ID opcional de uma biblioteca local gravável (read_only=false) onde salvar o download.",
      "type": "string"
    },
    "variant": {
      "description": "Resolução/variante opcional (ex.: '1k'/'2k' no Poly Haven/ambientCG, peso '400'/'700' no Fontsource).",
      "type": "string"
    }
  },
  "required": [
    "provider"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_export_credits`

Gera CREDITS.md e credits.json automaticamente a partir dos sidecars .meta.json dos assets externos baixados, separando atribuições obrigatórias (CC-BY / API credits) de domínio público (CC0 / OFL).

Parameters (required in **bold**) — `include_downloads`, `output_dir`, `project_path`, `source_dir`, `write_files`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "include_downloads": {
      "default": true,
      "type": "boolean"
    },
    "output_dir": {
      "description": "Diretório de saída alternativo para CREDITS.md e credits.json.",
      "type": "string"
    },
    "project_path": {
      "description": "Projeto .kdenlive opcional (varre sua pasta e grava CREDITS.md/credits.json ao lado).",
      "type": "string"
    },
    "source_dir": {
      "description": "Diretório adicional para coletar sidecars .meta.json.",
      "type": "string"
    },
    "write_files": {
      "default": true,
      "type": "boolean"
    }
  },
  "type": "object"
}
```

</details>

### `kdenlive_add_speed_ramp`

Aplica speed ramp (curva de velocidade variável) ou reprodução reversa usando MLT <chain> com link nativo 'timeremap', por keyframes explícitos ou presets (ramp_in, ramp_out, pulse_fast, slow_mo_dip, reverse).

Parameters (required in **bold**) — `entry_index`, `image_mode`, `keyframes`, `media_path`, `output_duration_s`, `pitch`, `position_tc`, `preset`, `producer_id`, **`project_path`**, `source_in_s`, `source_out_s`, `speed_after`, `speed_before`, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "entry_index": {
      "description": "Quando informado sem media_path/producer_id, substitui o clipe existente na faixa pelo <chain> com speed ramp.",
      "type": "integer"
    },
    "image_mode": {
      "default": "blend",
      "enum": [
        "nearest",
        "blend"
      ],
      "type": "string"
    },
    "keyframes": {
      "description": "Lista explícita de pontos { timeline_s, source_s } para o time_map.",
      "items": {
        "properties": {
          "source_s": {
            "description": "Tempo correspondente no vídeo fonte (segundos).",
            "type": "number"
          },
          "timeline_s": {
            "description": "Tempo na timeline de saída (segundos).",
            "type": "number"
          }
        },
        "required": [
          "timeline_s",
          "source_s"
        ],
        "type": "object"
      },
      "type": "array"
    },
    "media_path": {
      "description": "Caminho do vídeo para criar o clipe com speed ramp.",
      "type": "string"
    },
    "output_duration_s": {
      "description": "Duração final desejada na timeline (segundos).",
      "type": "number"
    },
    "pitch": {
      "default": true,
      "description": "Compensação de pitch no áudio.",
      "type": "boolean"
    },
    "position_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "preset": {
      "default": "ramp_in",
      "description": "Curva pré-configurada (usada quando keyframes não é informado).",
      "enum": [
        "ramp_in",
        "ramp_out",
        "pulse_fast",
        "slow_mo_dip",
        "reverse"
      ],
      "type": "string"
    },
    "producer_id": {
      "description": "Alternativa a media_path: ID de producer já importado no projeto.",
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "source_in_s": {
      "default": 0.0,
      "type": "number"
    },
    "source_out_s": {
      "type": "number"
    },
    "speed_after": {
      "type": "number"
    },
    "speed_before": {
      "type": "number"
    },
    "track": {
      "default": "V1",
      "type": "string"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_add_freeze_frame`

Congela um frame no instante at_tc por duration_s segundos (modo 'insert' divide o clipe e insere o segmento congelado sincronizando áudio via auto_link/linked_tracks; modo 'filter' aplica o filtro MLT 'freeze' no local).

Parameters (required in **bold**) — **`at_tc`**, `auto_link`, `duration_s`, `entry_index`, `freeze_after`, `freeze_before`, `linked_tracks`, `mode`, **`project_path`**, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "at_tc": {
      "description": "Instante da timeline a congelar (segundos, 'HH:MM:SS.mmm' ou '120f').",
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "auto_link": {
      "default": false,
      "description": "No modo 'insert', sincroniza automaticamente faixas de áudio vinculadas inserindo silêncio equivalente.",
      "type": "boolean"
    },
    "duration_s": {
      "default": 2.0,
      "description": "Duração do congelamento em segundos.",
      "type": "number"
    },
    "entry_index": {
      "description": "Opcional: índice do clipe alvo (se omitido, detecta automaticamente pelo at_tc).",
      "type": "integer"
    },
    "freeze_after": {
      "default": true,
      "description": "Apenas no modo 'filter': congela frames após at_tc.",
      "type": "boolean"
    },
    "freeze_before": {
      "default": false,
      "description": "Apenas no modo 'filter': congela frames antes de at_tc.",
      "type": "boolean"
    },
    "linked_tracks": {
      "description": "Lista explícita de faixas de áudio a manter em sincronia.",
      "items": {
        "type": "string"
      },
      "type": "array"
    },
    "mode": {
      "default": "insert",
      "enum": [
        "insert",
        "filter"
      ],
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "track": {
      "default": "V1",
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "at_tc"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_add_lottie_animation`

Insere animação vetorial Lottie/Glaxnimate (.json, .lottie, .rawr) diretamente via producer nativo RGBA 'glaxnimate' com alpha-over (qtblend), sem precisar renderizar ProRes intermediário.

Parameters (required in **bold**) — `assets_dir`, `background`, `base_track`, `blend_mode`, `duration_s`, `height`, `loop`, **`lottie_path`**, `normalized`, `opacity`, `position_tc`, **`project_path`**, `scale`, `track`, `width`, `x`, `y`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "assets_dir": {
      "type": "string"
    },
    "background": {
      "default": "#00000000",
      "description": "Cor de fundo RGBA (padrão transparente).",
      "type": "string"
    },
    "base_track": {
      "default": "V1",
      "type": "string"
    },
    "blend_mode": {
      "default": "normal",
      "type": "string"
    },
    "duration_s": {
      "default": 5.0,
      "type": "number"
    },
    "height": {
      "type": "number"
    },
    "loop": {
      "default": false,
      "type": "boolean"
    },
    "lottie_path": {
      "description": "Caminho do arquivo .json/.lottie/.rawr ou nome/ref em biblioteca (categoria 'lottie').",
      "type": "string"
    },
    "normalized": {
      "description": "Define se x/y/width/height estão em coordenadas normalizadas 0..1 (true) ou pixels (false).",
      "type": "boolean"
    },
    "opacity": {
      "default": 1.0,
      "type": "number"
    },
    "position_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "project_path": {
      "type": "string"
    },
    "scale": {
      "default": 1.0,
      "type": "number"
    },
    "track": {
      "default": "V2",
      "type": "string"
    },
    "width": {
      "type": "number"
    },
    "x": {
      "type": "number"
    },
    "y": {
      "type": "number"
    }
  },
  "required": [
    "project_path",
    "lottie_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_censor_region`

Aplica censura/privacidade ou remoção de marca/logo em uma região retangular (suporta coordenadas normalizadas 0..1 ou pixels, e keyframes para alvos em movimento).

Parameters (required in **bold**) — `entry_index`, `height`, `in_tc`, `keyframes`, `mode`, `normalized`, `out_tc`, **`project_path`**, `strength`, `track`, `width`, `x`, `y`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "entry_index": {
      "type": "integer"
    },
    "height": {
      "description": "Altura (0..1 normalizado ou pixels).",
      "type": "number"
    },
    "in_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "keyframes": {
      "items": {
        "properties": {
          "height": {
            "type": "number"
          },
          "time_tc": {
            "oneOf": [
              {
                "type": "number"
              },
              {
                "type": "string"
              }
            ]
          },
          "width": {
            "type": "number"
          },
          "x": {
            "type": "number"
          },
          "y": {
            "type": "number"
          }
        },
        "required": [
          "time_tc",
          "x",
          "y",
          "width",
          "height"
        ],
        "type": "object"
      },
      "type": "array"
    },
    "mode": {
      "default": "obscure",
      "enum": [
        "obscure",
        "pixelize",
        "spot_remover",
        "delogo"
      ],
      "type": "string"
    },
    "normalized": {
      "description": "Força interpretação normalizada (true) ou pixels (false); detectado automaticamente se omitido.",
      "type": "boolean"
    },
    "out_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "project_path": {
      "type": "string"
    },
    "strength": {
      "default": 0.5,
      "description": "Intensidade do borramento/mosaico (0.05..1.0).",
      "type": "number"
    },
    "track": {
      "default": "V1",
      "type": "string"
    },
    "width": {
      "description": "Largura (0..1 normalizado ou pixels).",
      "type": "number"
    },
    "x": {
      "description": "Posição X (0..1 normalizado ou pixels).",
      "type": "number"
    },
    "y": {
      "description": "Posição Y (0..1 normalizado ou pixels).",
      "type": "number"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_color_grade`

Aplica color grading semântico com filtros MLT calibrados (lift_gamma_gain, avfilter.colortemperature, avfilter.eq, avfilter.vibrance, hslprimaries e avfilter.curves) por preset e/ou ajustes finos.

Parameters (required in **bold**) — `contrast`, `entry_index`, `exposure`, `gain`, `gamma`, `highlights`, `hsl_primaries`, `in_tc`, `lift`, `out_tc`, `preset`, **`project_path`**, `saturation`, `shadows`, `temperature_k`, `track`, `vibrance`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "contrast": {
      "description": "Contraste (0.0..3.0; neutro 1.0).",
      "type": "number"
    },
    "entry_index": {
      "type": "integer"
    },
    "exposure": {
      "description": "Ajuste de brilho/exposição (-1.0..1.0).",
      "type": "number"
    },
    "gain": {
      "description": "Vetor [R, G, B] para a roda de cor.",
      "items": {
        "type": "number"
      },
      "maxItems": 3,
      "minItems": 3,
      "type": "array"
    },
    "gamma": {
      "description": "Vetor [R, G, B] para a roda de cor.",
      "items": {
        "type": "number"
      },
      "maxItems": 3,
      "minItems": 3,
      "type": "array"
    },
    "highlights": {
      "description": "Ajuste de altas luzes na curva (-0.5..0.5).",
      "type": "number"
    },
    "hsl_primaries": {
      "additionalProperties": false,
      "properties": {
        "blue": {
          "additionalProperties": false,
          "properties": {
            "hue": {
              "description": "Deslocamento de matiz em graus (0..360).",
              "type": "number"
            },
            "lightness": {
              "description": "Escala de luminosidade em % (0..500, padrão 100).",
              "type": "number"
            },
            "saturation": {
              "description": "Escala de saturação em % (0..500, padrão 100).",
              "type": "number"
            }
          },
          "type": "object"
        },
        "cyan": {
          "additionalProperties": false,
          "properties": {
            "hue": {
              "description": "Deslocamento de matiz em graus (0..360).",
              "type": "number"
            },
            "lightness": {
              "description": "Escala de luminosidade em % (0..500, padrão 100).",
              "type": "number"
            },
            "saturation": {
              "description": "Escala de saturação em % (0..500, padrão 100).",
              "type": "number"
            }
          },
          "type": "object"
        },
        "green": {
          "additionalProperties": false,
          "properties": {
            "hue": {
              "description": "Deslocamento de matiz em graus (0..360).",
              "type": "number"
            },
            "lightness": {
              "description": "Escala de luminosidade em % (0..500, padrão 100).",
              "type": "number"
            },
            "saturation": {
              "description": "Escala de saturação em % (0..500, padrão 100).",
              "type": "number"
            }
          },
          "type": "object"
        },
        "magenta": {
          "additionalProperties": false,
          "properties": {
            "hue": {
              "description": "Deslocamento de matiz em graus (0..360).",
              "type": "number"
            },
            "lightness": {
              "description": "Escala de luminosidade em % (0..500, padrão 100).",
              "type": "number"
            },
            "saturation": {
              "description": "Escala de saturação em % (0..500, padrão 100).",
              "type": "number"
            }
          },
          "type": "object"
        },
        "overlap": {
          "type": "number"
        },
        "red": {
          "additionalProperties": false,
          "properties": {
            "hue": {
              "description": "Deslocamento de matiz em graus (0..360).",
              "type": "number"
            },
            "lightness": {
              "description": "Escala de luminosidade em % (0..500, padrão 100).",
              "type": "number"
            },
            "saturation": {
              "description": "Escala de saturação em % (0..500, padrão 100).",
              "type": "number"
            }
          },
          "type": "object"
        },
        "yellow": {
          "additionalProperties": false,
          "properties": {
            "hue": {
              "description": "Deslocamento de matiz em graus (0..360).",
              "type": "number"
            },
            "lightness": {
              "description": "Escala de luminosidade em % (0..500, padrão 100).",
              "type": "number"
            },
            "saturation": {
              "description": "Escala de saturação em % (0..500, padrão 100).",
              "type": "number"
            }
          },
          "type": "object"
        }
      },
      "type": "object"
    },
    "in_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "lift": {
      "description": "Vetor [R, G, B] para a roda de cor.",
      "items": {
        "type": "number"
      },
      "maxItems": 3,
      "minItems": 3,
      "type": "array"
    },
    "out_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "preset": {
      "enum": [
        "neutral",
        "cinematic_warm",
        "teal_orange",
        "film_matte",
        "vibrant_youtube",
        "moody_dark",
        "clean_commercial",
        "bw_high_contrast"
      ],
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "saturation": {
      "description": "Saturação (0.0..3.0; neutro 1.0).",
      "type": "number"
    },
    "shadows": {
      "description": "Ajuste de sombras na curva (-0.5..0.5).",
      "type": "number"
    },
    "temperature_k": {
      "description": "Temperatura de cor em Kelvin (1000..40000; neutro 6500).",
      "type": "number"
    },
    "track": {
      "default": "V1",
      "type": "string"
    },
    "vibrance": {
      "description": "Vibrance seletiva (-2.0..2.0; neutro 0.0).",
      "type": "number"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_enhance_voice`

Aplica cadeia modular de limpeza e masterização vocal (highpass, afftdn, agate, dialoguenhance, acompressor, deesser e alimiter) com presets prontos para podcast, YouTube, sala ruidosa e broadcast EBU.

Parameters (required in **bold**) — `compressor_ratio`, `deesser_amount`, `denoise_nr`, `dialogue_enhance`, `enable_gate`, `entry_index`, `highpass_hz`, `in_tc`, `limiter_db`, `out_tc`, `preset`, **`project_path`**, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "compressor_ratio": {
      "description": "Razão do compressor (1..20).",
      "type": "number"
    },
    "deesser_amount": {
      "description": "Intensidade do de-esser (0..1; 0 desativa).",
      "type": "number"
    },
    "denoise_nr": {
      "description": "Redução de ruído FFT em dB (0..97; 0 desativa).",
      "type": "number"
    },
    "dialogue_enhance": {
      "description": "Fator de realce de diálogo (0..3; 0 desativa).",
      "type": "number"
    },
    "enable_gate": {
      "description": "Ativa ou desativa o noise gate (avfilter.agate).",
      "type": "boolean"
    },
    "entry_index": {
      "type": "integer"
    },
    "highpass_hz": {
      "description": "Frequência de corte passa-alta em Hz (0 desativa).",
      "type": "number"
    },
    "in_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "limiter_db": {
      "description": "Teto do limiter em dB (-24..0; padrão -1.0).",
      "type": "number"
    },
    "out_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "preset": {
      "default": "podcast",
      "enum": [
        "podcast",
        "youtube_crispy",
        "noisy_room",
        "broadcast_ebu"
      ],
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "track": {
      "default": "A1",
      "type": "string"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_add_audio_visualizer`

Adiciona visualizador nativo de áudio MLT (audiowaveform, audiospectrum ou audiolevelgraph) sobre uma faixa ou clipe de vídeo.

Parameters (required in **bold**) — `bands`, `bgcolor`, `color`, `color_end`, `entry_index`, `fill`, `gorient`, `graph_type`, `in_tc`, `mirror`, `out_tc`, **`project_path`**, `rect`, `style`, `thickness`, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "bands": {
      "default": 31,
      "description": "Número de bandas para style='spectrum'.",
      "type": "integer"
    },
    "bgcolor": {
      "default": "#00000000",
      "type": "string"
    },
    "color": {
      "default": "#FF00E5FF",
      "description": "Cor principal (#RRGGBB, #AARRGGBB, 0xRRGGBBAA ou nome).",
      "type": "string"
    },
    "color_end": {
      "description": "Segunda cor opcional para gradiente (color.2).",
      "type": "string"
    },
    "entry_index": {
      "type": "integer"
    },
    "fill": {
      "default": false,
      "type": "boolean"
    },
    "gorient": {
      "default": "vertical",
      "enum": [
        "vertical",
        "horizontal"
      ],
      "type": "string"
    },
    "graph_type": {
      "description": "Subtipo visual para spectrum (bar|line) ou levelgraph (bar|segment).",
      "enum": [
        "bar",
        "line",
        "segment"
      ],
      "type": "string"
    },
    "in_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "mirror": {
      "default": false,
      "type": "boolean"
    },
    "out_tc": {
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "project_path": {
      "type": "string"
    },
    "rect": {
      "default": "5% 78% 90% 18%",
      "description": "Retângulo 'X Y W H' em pixels ou porcentagens.",
      "type": "string"
    },
    "style": {
      "default": "waveform",
      "enum": [
        "waveform",
        "spectrum",
        "levelgraph"
      ],
      "type": "string"
    },
    "thickness": {
      "default": 3,
      "type": "integer"
    },
    "track": {
      "default": "V1",
      "type": "string"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_smart_reframe`

Reenquadra vídeo para 9:16, 1:1, 4:5 ou 16:9 sem barras pretas, usando fundo desfocado (mode='blur_bg' via pillar_echo) ou corte/pan com foco animável (mode='crop_pan' via qtblend). Use track_subject com keyframes_xy ou tracking_json_path e update_project_profile=true para converter o projeto.

Parameters (required in **bold**) — `blur`, `entry_index`, `focus_points`, `focus_x`, `focus_y`, `keyframes_xy`, `mode`, **`project_path`**, `smoothing`, **`target_aspect`**, `track`, `tracking_json_path`, `update_project_profile`, `zoom`

<details><summary>Input schema</summary>

```json
{
  "if": {
    "properties": {
      "mode": {
        "const": "track_subject"
      }
    },
    "required": [
      "mode"
    ]
  },
  "properties": {
    "blur": {
      "default": 4.0,
      "description": "Raio de desfoque em % da largura (usado em mode='blur_bg').",
      "type": "number"
    },
    "entry_index": {
      "type": "integer"
    },
    "focus_points": {
      "description": "Pontos de rastreamento/foco ao longo do tempo para mode='crop_pan'.",
      "items": {
        "properties": {
          "focus_x": {
            "default": 0.5,
            "type": "number"
          },
          "focus_y": {
            "default": 0.5,
            "type": "number"
          },
          "time_s": {
            "type": "number"
          },
          "zoom": {
            "default": 1.0,
            "type": "number"
          }
        },
        "required": [
          "time_s"
        ],
        "type": "object"
      },
      "type": "array"
    },
    "focus_x": {
      "default": 0.5,
      "type": "number"
    },
    "focus_y": {
      "default": 0.5,
      "type": "number"
    },
    "keyframes_xy": {
      "items": {
        "properties": {
          "time_s": {
            "minimum": 0,
            "type": "number"
          },
          "x": {
            "maximum": 1,
            "minimum": 0,
            "type": "number"
          },
          "y": {
            "maximum": 1,
            "minimum": 0,
            "type": "number"
          }
        },
        "required": [
          "time_s",
          "x",
          "y"
        ],
        "type": "object"
      },
      "minItems": 1,
      "type": "array"
    },
    "mode": {
      "default": "crop_pan",
      "enum": [
        "blur_bg",
        "pillar_echo",
        "crop_pan",
        "track_subject"
      ],
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "smoothing": {
      "default": 0.65,
      "description": "Peso da posição anterior por amostra. 0 segue diretamente, 1 fixa a primeira posição.",
      "maximum": 1,
      "minimum": 0,
      "type": "number"
    },
    "target_aspect": {
      "enum": [
        "9:16",
        "1:1",
        "4:5",
        "16:9"
      ],
      "type": "string"
    },
    "track": {
      "default": "V1",
      "type": "string"
    },
    "tracking_json_path": {
      "description": "JSON do tracker, tempo em segundos ou frame com fps e centro normalizado.",
      "type": "string"
    },
    "update_project_profile": {
      "default": false,
      "description": "Quando true, atualiza a resolução e DAR do <profile> do projeto para o target_aspect.",
      "type": "boolean"
    },
    "zoom": {
      "default": 1.0,
      "type": "number"
    }
  },
  "required": [
    "project_path",
    "target_aspect"
  ],
  "then": {
    "oneOf": [
      {
        "required": [
          "keyframes_xy"
        ]
      },
      {
        "required": [
          "tracking_json_path"
        ]
      }
    ]
  },
  "type": "object"
}
```

</details>

### `kdenlive_render_scopes`

Renderiza painel técnico de 3 escopos de vídeo (Waveform RGB/IRE + Vectorscope + Histogram) em PNG e calcula métricas reais de luminância/saturação/clipping via ffmpeg signalstats. Use return_image=true para exibir o PNG inline.

Parameters (required in **bold**) — `media_path`, `output_path`, `project_path`, `return_image`, `time_tc`, `width`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "media_path": {
      "description": "Arquivo de vídeo/imagem fonte (alternativa a project_path).",
      "type": "string"
    },
    "output_path": {
      "description": "Caminho do PNG de saída (opcional; gera temporário se omitido).",
      "type": "string"
    },
    "project_path": {
      "description": "Projeto .kdenlive fonte (alternativa a media_path).",
      "type": "string"
    },
    "return_image": {
      "default": false,
      "description": "Quando true, anexa o PNG dos scopes inline na resposta MCP.",
      "type": "boolean"
    },
    "time_tc": {
      "default": 0,
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    },
    "width": {
      "default": 1212,
      "type": "integer"
    }
  },
  "type": "object"
}
```

</details>

### `kdenlive_archive_project`

Empacota o projeto .kdenlive e todas as mídias/LUTs/legendas/lumas referenciadas em um diretório portátil autossuficiente (output_dir/media/...), reescrevendo caminhos relativos com <mlt root> e podendo podar clipes não usados do bin.

Parameters (required in **bold**) — **`output_dir`**, `overwrite`, **`project_path`**, `prune_unused`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "output_dir": {
      "description": "Diretório de destino do pacote arquivado (diferente da pasta original).",
      "type": "string"
    },
    "overwrite": {
      "default": false,
      "type": "boolean"
    },
    "project_path": {
      "type": "string"
    },
    "prune_unused": {
      "default": false,
      "description": "Remove do projeto arquivado produtores do bin que não estão na timeline.",
      "type": "boolean"
    }
  },
  "required": [
    "project_path",
    "output_dir"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_relink_media`

Localiza mídias faltando em um projeto .kdenlive pesquisando recursivamente em search_dirs e bibliotecas locais configuradas, religando por nome exato, case-insensitive ou stem com suporte a dry_run e salvamento atômico com snapshot.

Parameters (required in **bold**) — `dry_run`, `include_libraries`, `max_depth`, **`project_path`**, `search_dirs`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "dry_run": {
      "default": false,
      "description": "Quando true, apenas simula e relata correspondências sem modificar o projeto.",
      "type": "boolean"
    },
    "include_libraries": {
      "default": true,
      "description": "Inclui as bibliotecas locais configuradas na busca.",
      "type": "boolean"
    },
    "max_depth": {
      "default": 4,
      "description": "Profundidade máxima de busca recursiva (1..12).",
      "type": "integer"
    },
    "project_path": {
      "type": "string"
    },
    "search_dirs": {
      "description": "Pastas onde buscar os arquivos perdidos.",
      "items": {
        "type": "string"
      },
      "type": "array"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_check_craft_suite`

Detecta aplicativos ArtCraft (instalados via MSI e portáteis), versões, gateway craft-ai-mcp e recursos disponíveis. Use refresh para atualizar ou install_mode para escolher entre instalado e portátil.

Parameters (required in **bold**) — `install_mode`, `refresh`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "install_mode": {
      "enum": [
        "auto",
        "installed",
        "portable"
      ],
      "type": "string"
    },
    "refresh": {
      "type": "boolean"
    }
  },
  "required": [],
  "type": "object"
}
```

</details>

### `kdenlive_create_thumbnail`

Cria capa de imagem ou quadro do projeto em time_tc. Aceita PSD transparente e texto.

Parameters (required in **bold**) — `fallback_ffmpeg`, `format`, `height`, `install_mode`, **`output_path`**, `project_path`, `return_image`, `source_image_path`, `subtitle`, `template_psd`, `text_overrides`, `time_tc`, `title`, `width`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "fallback_ffmpeg": {
      "type": "boolean"
    },
    "format": {
      "enum": [
        "png",
        "webp"
      ],
      "type": "string"
    },
    "height": {
      "type": "integer"
    },
    "install_mode": {
      "enum": [
        "auto",
        "installed",
        "portable"
      ],
      "type": "string"
    },
    "output_path": {
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "return_image": {
      "type": "boolean"
    },
    "source_image_path": {
      "type": "string"
    },
    "subtitle": {
      "type": "string"
    },
    "template_psd": {
      "type": "string"
    },
    "text_overrides": {
      "type": "object"
    },
    "time_tc": {
      "oneOf": [
        {
          "type": "string"
        },
        {
          "minimum": 0,
          "type": "number"
        }
      ]
    },
    "title": {
      "type": "string"
    },
    "width": {
      "type": "integer"
    }
  },
  "required": [
    "output_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_soundcraft_roundtrip`

Masteriza mídia ou faixas A1/A2 em WAV 48 kHz com SoundCraft e permite reimportar o resultado.

Parameters (required in **bold**) — `commands`, `import_to_project`, `install_mode`, `media_path`, `normalize`, `output_path`, `output_track`, `project_path`, `session_path`, `target_lufs`, `tracks`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "commands": {
      "items": {
        "type": "object"
      },
      "type": "array"
    },
    "import_to_project": {
      "type": "boolean"
    },
    "install_mode": {
      "enum": [
        "auto",
        "installed",
        "portable"
      ],
      "type": "string"
    },
    "media_path": {
      "type": "string"
    },
    "normalize": {
      "type": "boolean"
    },
    "output_path": {
      "type": "string"
    },
    "output_track": {
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "session_path": {
      "type": "string"
    },
    "target_lufs": {
      "type": "number"
    },
    "tracks": {
      "items": {
        "type": "string"
      },
      "type": "array"
    }
  },
  "required": [],
  "type": "object"
}
```

</details>

### `kdenlive_render_vector_asset`

Rasteriza vetor para sobreposição RGBA ou máscara luma, ou exporta SVG.

Parameters (required in **bold**) — `add_to_track`, `duration_s`, `height`, `install_mode`, `output_mode`, **`output_path`**, `position_tc`, `project_path`, `return_image`, **`vector_path`**, `width`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "add_to_track": {
      "type": "string"
    },
    "duration_s": {
      "type": "number"
    },
    "height": {
      "type": "integer"
    },
    "install_mode": {
      "enum": [
        "auto",
        "installed",
        "portable"
      ],
      "type": "string"
    },
    "output_mode": {
      "enum": [
        "rgba_png",
        "luma_pgm",
        "svg"
      ],
      "type": "string"
    },
    "output_path": {
      "type": "string"
    },
    "position_tc": {
      "oneOf": [
        {
          "type": "string"
        },
        {
          "minimum": 0,
          "type": "number"
        }
      ]
    },
    "project_path": {
      "type": "string"
    },
    "return_image": {
      "type": "boolean"
    },
    "vector_path": {
      "type": "string"
    },
    "width": {
      "type": "integer"
    }
  },
  "required": [
    "vector_path",
    "output_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_add_2d_animation`

Renderiza animação AniCraft com transparência e cache, por padrão em V2.

Parameters (required in **bold**) — **`anicraft_path`**, `format`, `fps`, `from_frame`, `install_mode`, `position_tc`, **`project_path`**, `scale`, `to_frame`, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "anicraft_path": {
      "type": "string"
    },
    "format": {
      "enum": [
        "prores",
        "webp",
        "apng",
        "png_seq"
      ],
      "type": "string"
    },
    "fps": {
      "type": "number"
    },
    "from_frame": {
      "type": "integer"
    },
    "install_mode": {
      "enum": [
        "auto",
        "installed",
        "portable"
      ],
      "type": "string"
    },
    "position_tc": {
      "oneOf": [
        {
          "type": "string"
        },
        {
          "minimum": 0,
          "type": "number"
        }
      ]
    },
    "project_path": {
      "type": "string"
    },
    "scale": {
      "type": "number"
    },
    "to_frame": {
      "type": "integer"
    },
    "track": {
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "anicraft_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_develop_photo_sequence`

Revela fotos ordenadas com LightCraft. Use fps para timelapse ou slide_duration_s para apresentação.

Parameters (required in **bold**) — `format`, `fps`, `input_dir`, `install_mode`, **`output_dir`**, `photo_paths`, `preset_path`, `project_path`, `settings`, `slide_duration_s`, `track`, `transition_s`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "format": {
      "enum": [
        "png",
        "jpg"
      ],
      "type": "string"
    },
    "fps": {
      "type": "number"
    },
    "input_dir": {
      "type": "string"
    },
    "install_mode": {
      "enum": [
        "auto",
        "installed",
        "portable"
      ],
      "type": "string"
    },
    "output_dir": {
      "type": "string"
    },
    "photo_paths": {
      "items": {
        "type": "string"
      },
      "type": "array"
    },
    "preset_path": {
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "settings": {
      "type": "object"
    },
    "slide_duration_s": {
      "type": "number"
    },
    "track": {
      "type": "string"
    },
    "transition_s": {
      "type": "number"
    }
  },
  "required": [
    "output_dir"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_import_deck_as_video`

Exporta slides do DeckCraft e monta capítulos com dissoluções na timeline.

Parameters (required in **bold**) — `add_markers`, **`deck_path`**, `install_mode`, **`project_path`**, `slide_duration_s`, `track`, `transition_s`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "add_markers": {
      "type": "boolean"
    },
    "deck_path": {
      "type": "string"
    },
    "install_mode": {
      "enum": [
        "auto",
        "installed",
        "portable"
      ],
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "slide_duration_s": {
      "type": "number"
    },
    "track": {
      "type": "string"
    },
    "transition_s": {
      "type": "number"
    }
  },
  "required": [
    "project_path",
    "deck_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_apply_film_emulation`

Exporta filmcraft_path (.fcproj) ou usa media_path como fallback. Aplica halation e grain (0..1) com FFmpeg e reimporta.

Parameters (required in **bold**) — `dry_run`, `filmcraft_path`, `grain`, `halation`, `install_mode`, `media_path`, `position_tc`, **`project_path`**, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "dry_run": {
      "type": "boolean"
    },
    "filmcraft_path": {
      "type": "string"
    },
    "grain": {
      "type": "number"
    },
    "halation": {
      "type": "number"
    },
    "install_mode": {
      "enum": [
        "auto",
        "installed",
        "portable"
      ],
      "type": "string"
    },
    "media_path": {
      "type": "string"
    },
    "position_tc": {
      "oneOf": [
        {
          "type": "string"
        },
        {
          "minimum": 0,
          "type": "number"
        }
      ]
    },
    "project_path": {
      "type": "string"
    },
    "track": {
      "type": "string"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_import_design_overlay`

Exporta página DesignCraft ou artboard FigCraft como PNG RGBA em V2+.

Parameters (required in **bold**) — `app`, `artboard`, **`design_path`**, `dry_run`, `duration_s`, `install_mode`, `page`, `position_tc`, **`project_path`**, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "app": {
      "enum": [
        "auto",
        "designcraft",
        "figcraft"
      ],
      "type": "string"
    },
    "artboard": {
      "type": "string"
    },
    "design_path": {
      "type": "string"
    },
    "dry_run": {
      "type": "boolean"
    },
    "duration_s": {
      "type": "number"
    },
    "install_mode": {
      "enum": [
        "auto",
        "installed",
        "portable"
      ],
      "type": "string"
    },
    "page": {
      "type": "integer"
    },
    "position_tc": {
      "oneOf": [
        {
          "type": "string"
        },
        {
          "minimum": 0,
          "type": "number"
        }
      ]
    },
    "project_path": {
      "type": "string"
    },
    "track": {
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "design_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_vfx_roto_isolate`

Isola o sujeito em ProRes 4444 na V3. Informe pontos em pixels ou traços. dry_run consulta modelos.

Parameters (required in **bold**) — `dry_run`, `entry_index`, `in_tc`, `model`, `out_tc`, `output_track`, `points`, **`project_path`**, `strokes`, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "dry_run": {
      "type": "boolean"
    },
    "entry_index": {
      "type": "integer"
    },
    "in_tc": {
      "oneOf": [
        {
          "type": "string"
        },
        {
          "minimum": 0,
          "type": "number"
        }
      ]
    },
    "model": {
      "type": "string"
    },
    "out_tc": {
      "oneOf": [
        {
          "type": "string"
        },
        {
          "minimum": 0,
          "type": "number"
        }
      ]
    },
    "output_track": {
      "type": "string"
    },
    "points": {
      "items": {
        "items": {
          "type": "number"
        },
        "maxItems": 2,
        "minItems": 2,
        "type": "array"
      },
      "type": "array"
    },
    "project_path": {
      "type": "string"
    },
    "strokes": {
      "items": {
        "type": "object"
      },
      "type": "array"
    },
    "track": {
      "type": "string"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_vfx_remove_object`

Preenche uma máscara retangular [x,y,largura,altura] ou poligonal e recompõe o vídeo.

Parameters (required in **bold**) — `alpha_expansion`, `dry_run`, `entry_index`, `in_tc`, `lighting_correction`, `mask_points`, `mask_rect`, `method`, `out_tc`, `output_track`, **`project_path`**, `replace_clip`, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "alpha_expansion": {
      "type": "number"
    },
    "dry_run": {
      "type": "boolean"
    },
    "entry_index": {
      "type": "integer"
    },
    "in_tc": {
      "oneOf": [
        {
          "type": "string"
        },
        {
          "minimum": 0,
          "type": "number"
        }
      ]
    },
    "lighting_correction": {
      "enum": [
        "none",
        "subtle",
        "moderate",
        "strong"
      ],
      "type": "string"
    },
    "mask_points": {
      "items": {
        "items": {
          "type": "number"
        },
        "maxItems": 2,
        "minItems": 2,
        "type": "array"
      },
      "type": "array"
    },
    "mask_rect": {
      "items": {
        "type": "number"
      },
      "type": "array"
    },
    "method": {
      "enum": [
        "object",
        "surface",
        "edgeBlend"
      ],
      "type": "string"
    },
    "out_tc": {
      "oneOf": [
        {
          "type": "string"
        },
        {
          "minimum": 0,
          "type": "number"
        }
      ]
    },
    "output_track": {
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "replace_clip": {
      "type": "boolean"
    },
    "track": {
      "type": "string"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_vfx_track_and_pin`

Rastreia ponto, rosto ou câmera e vincula texto, mídia ou desfoque.

Parameters (required in **bold**) — `blur_region`, `callout_text`, `dry_run`, `entry_index`, `in_tc`, `mask_rect`, `mode`, `out_tc`, `output_track`, `pin_asset_path`, `point`, **`project_path`**, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "blur_region": {
      "items": {
        "type": "number"
      },
      "type": "array"
    },
    "callout_text": {
      "type": "string"
    },
    "dry_run": {
      "type": "boolean"
    },
    "entry_index": {
      "type": "integer"
    },
    "in_tc": {
      "oneOf": [
        {
          "type": "string"
        },
        {
          "minimum": 0,
          "type": "number"
        }
      ]
    },
    "mask_rect": {
      "items": {
        "type": "number"
      },
      "type": "array"
    },
    "mode": {
      "enum": [
        "2d_point",
        "face",
        "3d_camera"
      ],
      "type": "string"
    },
    "out_tc": {
      "oneOf": [
        {
          "type": "string"
        },
        {
          "minimum": 0,
          "type": "number"
        }
      ]
    },
    "output_track": {
      "type": "string"
    },
    "pin_asset_path": {
      "type": "string"
    },
    "point": {
      "items": {
        "type": "number"
      },
      "type": "array"
    },
    "project_path": {
      "type": "string"
    },
    "track": {
      "type": "string"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_vfx_warp_stabilize`

Estabiliza o trecho mantendo duração e áudio original.

Parameters (required in **bold**) — `crop_mode`, `dry_run`, `entry_index`, `in_tc`, `out_tc`, `output_track`, **`project_path`**, `replace_clip`, `rolling_shutter`, `smoothness`, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "crop_mode": {
      "enum": [
        "none",
        "crop",
        "auto",
        "synthesize"
      ],
      "type": "string"
    },
    "dry_run": {
      "type": "boolean"
    },
    "entry_index": {
      "type": "integer"
    },
    "in_tc": {
      "oneOf": [
        {
          "type": "string"
        },
        {
          "minimum": 0,
          "type": "number"
        }
      ]
    },
    "out_tc": {
      "oneOf": [
        {
          "type": "string"
        },
        {
          "minimum": 0,
          "type": "number"
        }
      ]
    },
    "output_track": {
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "replace_clip": {
      "type": "boolean"
    },
    "rolling_shutter": {
      "type": "boolean"
    },
    "smoothness": {
      "type": "number"
    },
    "track": {
      "type": "string"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_add_audio_reactive_graphic`

Converte a amplitude da faixa de áudio em animação transparente na faixa de vídeo indicada.

Parameters (required in **bold**) — `accent_color`, `audio_track`, `dry_run`, `entry_index`, `in_tc`, `logo_path`, `out_tc`, `output_track`, **`project_path`**, `style`, `title_text`, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "accent_color": {
      "type": "string"
    },
    "audio_track": {
      "type": "string"
    },
    "dry_run": {
      "type": "boolean"
    },
    "entry_index": {
      "type": "integer"
    },
    "in_tc": {
      "oneOf": [
        {
          "type": "string"
        },
        {
          "minimum": 0,
          "type": "number"
        }
      ]
    },
    "logo_path": {
      "type": "string"
    },
    "out_tc": {
      "oneOf": [
        {
          "type": "string"
        },
        {
          "minimum": 0,
          "type": "number"
        }
      ]
    },
    "output_track": {
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "style": {
      "enum": [
        "pulse_ring",
        "bars_spectrum",
        "logo_bounce",
        "glow_beat"
      ],
      "type": "string"
    },
    "title_text": {
      "type": "string"
    },
    "track": {
      "type": "string"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_import_aep_motion`

Importa uma composição After Effects, aplica ajustes e mantém metadados para reedição.

Parameters (required in **bold**) — **`aep_path`**, `allow_losses`, `comp_name`, `fit_mode`, `position_tc`, **`project_path`**, `property_overrides`, `quality`, `resolution`, `text_overrides`, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "aep_path": {
      "type": "string"
    },
    "allow_losses": {
      "type": "boolean"
    },
    "comp_name": {
      "type": "string"
    },
    "fit_mode": {
      "enum": [
        "auto",
        "none"
      ],
      "type": "string"
    },
    "position_tc": {
      "oneOf": [
        {
          "type": "string"
        },
        {
          "minimum": 0,
          "type": "number"
        }
      ]
    },
    "project_path": {
      "type": "string"
    },
    "property_overrides": {
      "items": {
        "type": "object"
      },
      "type": "array"
    },
    "quality": {
      "enum": [
        "draft",
        "best"
      ],
      "type": "string"
    },
    "resolution": {
      "enum": [
        "half",
        "full"
      ],
      "type": "string"
    },
    "text_overrides": {
      "type": "object"
    },
    "track": {
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "aep_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_interchange_timeline`

Exporta projeto para output_path ou cria project_path de input_path OTIO ou EDL. FPS e dimensões opcionais para EDL.

Parameters (required in **bold**) — **`direction`**, **`format`**, `fps`, `height`, `input_path`, `output_path`, **`project_path`**, `send_to_effectcraft`, `width`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "direction": {
      "enum": [
        "export",
        "import"
      ],
      "type": "string"
    },
    "format": {
      "enum": [
        "otio",
        "edl",
        "xml",
        "fcpxml"
      ],
      "type": "string"
    },
    "fps": {
      "type": "number"
    },
    "height": {
      "type": "integer"
    },
    "input_path": {
      "type": "string"
    },
    "output_path": {
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "send_to_effectcraft": {
      "type": "boolean"
    },
    "width": {
      "type": "integer"
    }
  },
  "required": [
    "project_path",
    "direction",
    "format"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_transcribe_audio`

Transcreve mídia ou faixa A1 com motor local. dry_run lista motores e modelos. Gera SRT, JSON e legendas ASS sincronizadas por palavra.

Parameters (required in **bold**) — `apply_styled_subtitles`, `detect_filler_words`, `dry_run`, `engine`, `language`, `media_path`, `model`, `output_json_path`, `output_srt_path`, `project_path`, `style_preset`, `track`, `word_timestamps`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "apply_styled_subtitles": {
      "default": false,
      "type": "boolean"
    },
    "detect_filler_words": {
      "default": false,
      "type": "boolean"
    },
    "dry_run": {
      "default": false,
      "type": "boolean"
    },
    "engine": {
      "enum": [
        "auto",
        "whisper_cpp",
        "faster_whisper",
        "whisper",
        "vosk"
      ],
      "type": "string"
    },
    "language": {
      "default": "auto",
      "type": "string"
    },
    "media_path": {
      "minLength": 1,
      "type": "string"
    },
    "model": {
      "description": "Nome ou caminho do modelo local (.bin, .gguf, .pt ou pasta).",
      "type": "string"
    },
    "output_json_path": {
      "minLength": 1,
      "type": "string"
    },
    "output_srt_path": {
      "minLength": 1,
      "type": "string"
    },
    "project_path": {
      "minLength": 1,
      "type": "string"
    },
    "style_preset": {
      "enum": [
        "karaoke_highlight",
        "cinema_clean",
        "box_caption",
        "reels_bold"
      ],
      "type": "string"
    },
    "track": {
      "minLength": 1,
      "type": "string"
    },
    "word_timestamps": {
      "default": true,
      "type": "boolean"
    }
  },
  "required": [],
  "type": "object"
}
```

</details>

### `kdenlive_sync_multicam_audio`

Alinha câmeras por correlação de áudio com arquivo ou faixa A1. Offset positivo atrasa a câmera. Informe destinos vazios por mídia ou deixe criar faixas.

Parameters (required in **bold**) — `analysis_window_s`, `apply_to_project`, `audio_tracks`, `max_offset_s`, **`media_paths`**, `project_path`, `reference_media_path`, `reference_track`, `video_tracks`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "analysis_window_s": {
      "default": 60,
      "maximum": 600,
      "minimum": 0.1,
      "type": "number"
    },
    "apply_to_project": {
      "default": false,
      "type": "boolean"
    },
    "audio_tracks": {
      "items": {
        "minLength": 1,
        "type": "string"
      },
      "type": "array"
    },
    "max_offset_s": {
      "default": 30,
      "minimum": 0,
      "type": "number"
    },
    "media_paths": {
      "items": {
        "minLength": 1,
        "type": "string"
      },
      "minItems": 1,
      "type": "array"
    },
    "project_path": {
      "minLength": 1,
      "type": "string"
    },
    "reference_media_path": {
      "minLength": 1,
      "type": "string"
    },
    "reference_track": {
      "minLength": 1,
      "type": "string"
    },
    "video_tracks": {
      "items": {
        "minLength": 1,
        "type": "string"
      },
      "type": "array"
    }
  },
  "required": [
    "media_paths"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_manage_sequences`

Lista, cria, aninha, expande ou exclui sequências. create copia a seleção da faixa de origem. Índices começam em zero e incluem lacunas. nest insere na posição indicada.

Parameters (required in **bold**) — **`action`**, `audio_tracks`, `entry_index`, `entry_indices`, `force`, `from_track`, `in_tc`, `name`, `out_tc`, `position_tc`, **`project_path`**, `sequence_id`, `target_track`, `video_tracks`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "action": {
      "enum": [
        "list",
        "create",
        "nest",
        "unnest",
        "delete"
      ],
      "type": "string"
    },
    "audio_tracks": {
      "maximum": 64,
      "minimum": 0,
      "type": "integer"
    },
    "entry_index": {
      "minimum": 0,
      "type": "integer"
    },
    "entry_indices": {
      "items": {
        "minimum": 0,
        "type": "integer"
      },
      "type": "array"
    },
    "force": {
      "default": false,
      "type": "boolean"
    },
    "from_track": {
      "minLength": 1,
      "type": "string"
    },
    "in_tc": {
      "description": "Segundos ou HH:MM:SS.mmm. Fim exclusivo.",
      "oneOf": [
        {
          "minimum": 0,
          "type": "number"
        },
        {
          "minLength": 1,
          "type": "string"
        }
      ]
    },
    "name": {
      "minLength": 1,
      "type": "string"
    },
    "out_tc": {
      "description": "Segundos ou HH:MM:SS.mmm. Fim exclusivo.",
      "oneOf": [
        {
          "minimum": 0,
          "type": "number"
        },
        {
          "minLength": 1,
          "type": "string"
        }
      ]
    },
    "position_tc": {
      "description": "Segundos ou HH:MM:SS.mmm. Fim exclusivo.",
      "oneOf": [
        {
          "minimum": 0,
          "type": "number"
        },
        {
          "minLength": 1,
          "type": "string"
        }
      ]
    },
    "project_path": {
      "minLength": 1,
      "type": "string"
    },
    "sequence_id": {
      "minLength": 1,
      "type": "string"
    },
    "target_track": {
      "minLength": 1,
      "type": "string"
    },
    "video_tracks": {
      "maximum": 64,
      "minimum": 0,
      "type": "integer"
    }
  },
  "required": [
    "project_path",
    "action"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_batch_export`

Renderiza vídeos, áudio, miniaturas e arquivos editoriais com validação e relatório por entrega. filename deve ser um nome simples. Para vários vídeos longos ou pesados, divida em chamadas separadas para evitar timeout do cliente MCP.

Parameters (required in **bold**) — `base_name`, **`deliverables`**, `hw_accel`, **`output_dir`**, **`project_path`**, `soft_sub_track`, `stop_on_error`, `validate_first`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "base_name": {
      "minLength": 1,
      "type": "string"
    },
    "deliverables": {
      "items": {
        "properties": {
          "audio_format": {
            "enum": [
              "mp3",
              "wav",
              "flac"
            ],
            "type": "string"
          },
          "chapter_format": {
            "enum": [
              "youtube",
              "ffmetadata",
              "json"
            ],
            "type": "string"
          },
          "filename": {
            "minLength": 1,
            "type": "string"
          },
          "in_tc": {
            "description": "Segundos ou HH:MM:SS.mmm. Fim exclusivo.",
            "oneOf": [
              {
                "minimum": 0,
                "type": "number"
              },
              {
                "minLength": 1,
                "type": "string"
              }
            ]
          },
          "kind": {
            "enum": [
              "master_video",
              "vertical_reels",
              "square_social",
              "audio_podcast",
              "thumbnail",
              "chapters",
              "otio",
              "credits"
            ],
            "type": "string"
          },
          "out_tc": {
            "description": "Segundos ou HH:MM:SS.mmm. Fim exclusivo.",
            "oneOf": [
              {
                "minimum": 0,
                "type": "number"
              },
              {
                "minLength": 1,
                "type": "string"
              }
            ]
          },
          "preset": {
            "minLength": 1,
            "type": "string"
          },
          "reframe_mode": {
            "enum": [
              "blur_bg",
              "crop_pan"
            ],
            "type": "string"
          },
          "soft_sub_track": {
            "minLength": 1,
            "type": "string"
          },
          "time_tc": {
            "description": "Segundos ou HH:MM:SS.mmm. Fim exclusivo.",
            "oneOf": [
              {
                "minimum": 0,
                "type": "number"
              },
              {
                "minLength": 1,
                "type": "string"
              }
            ]
          }
        },
        "required": [
          "kind"
        ],
        "type": "object"
      },
      "minItems": 1,
      "type": "array"
    },
    "hw_accel": {
      "enum": [
        "auto",
        "qsv",
        "nvenc",
        "amf",
        "vaapi",
        "videotoolbox",
        "cpu"
      ],
      "type": "string"
    },
    "output_dir": {
      "minLength": 1,
      "type": "string"
    },
    "project_path": {
      "minLength": 1,
      "type": "string"
    },
    "soft_sub_track": {
      "minLength": 1,
      "type": "string"
    },
    "stop_on_error": {
      "default": false,
      "type": "boolean"
    },
    "validate_first": {
      "default": true,
      "type": "boolean"
    }
  },
  "required": [
    "project_path",
    "output_dir",
    "deliverables"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_edit_by_transcript`

Remove palavras e intervalos em sincronia, com fades de áudio.

Parameters (required in **bold**) — `auto_link`, `dry_run`, `filler_words`, `linked_tracks`, `micro_fade_ms`, **`project_path`**, `remove_fillers`, `remove_ranges`, `track`, **`transcript_json_path`**

<details><summary>Input schema</summary>

```json
{
  "additionalProperties": false,
  "properties": {
    "auto_link": {
      "default": true,
      "type": "boolean"
    },
    "dry_run": {
      "type": "boolean"
    },
    "filler_words": {
      "items": {
        "minLength": 1,
        "type": "string"
      },
      "minItems": 1,
      "type": "array"
    },
    "linked_tracks": {
      "items": {
        "minLength": 1,
        "type": "string"
      },
      "minItems": 1,
      "type": "array"
    },
    "micro_fade_ms": {
      "default": 25.0,
      "minimum": 0,
      "type": "number"
    },
    "project_path": {
      "type": "string"
    },
    "remove_fillers": {
      "type": "boolean"
    },
    "remove_ranges": {
      "items": {
        "additionalProperties": false,
        "properties": {
          "end_s": {
            "minimum": 0,
            "type": "number"
          },
          "start_s": {
            "minimum": 0,
            "type": "number"
          }
        },
        "required": [
          "start_s",
          "end_s"
        ],
        "type": "object"
      },
      "type": "array"
    },
    "track": {
      "default": "V1",
      "type": "string"
    },
    "transcript_json_path": {
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "transcript_json_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_auto_switch_multicam`

Alterna câmeras por energia de fala nas faixas pareadas.

Parameters (required in **bold**) — **`audio_tracks`**, `both_speaking_wide`, `dry_run`, `l_cut_s`, `min_hold_s`, **`project_path`**, **`video_tracks`**, `wide_track`

<details><summary>Input schema</summary>

```json
{
  "additionalProperties": false,
  "properties": {
    "audio_tracks": {
      "items": {
        "minLength": 1,
        "type": "string"
      },
      "minItems": 1,
      "type": "array"
    },
    "both_speaking_wide": {
      "type": "boolean"
    },
    "dry_run": {
      "type": "boolean"
    },
    "l_cut_s": {
      "default": 0.3,
      "minimum": 0,
      "type": "number"
    },
    "min_hold_s": {
      "default": 2.5,
      "minimum": 0,
      "type": "number"
    },
    "project_path": {
      "type": "string"
    },
    "video_tracks": {
      "items": {
        "minLength": 1,
        "type": "string"
      },
      "minItems": 1,
      "type": "array"
    },
    "wide_track": {
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "audio_tracks",
    "video_tracks"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_add_jl_cut`

Estende o áudio antes (J) ou depois (L) do vídeo.

Parameters (required in **bold**) — **`audio_track`**, **`entry_index`**, **`kind`**, **`offset_s`**, **`project_path`**, **`track`**

<details><summary>Input schema</summary>

```json
{
  "additionalProperties": false,
  "properties": {
    "audio_track": {
      "type": "string"
    },
    "entry_index": {
      "minimum": 0,
      "type": "integer"
    },
    "kind": {
      "enum": [
        "j_cut",
        "l_cut"
      ],
      "type": "string"
    },
    "offset_s": {
      "minimum": 0,
      "type": "number"
    },
    "project_path": {
      "type": "string"
    },
    "track": {
      "default": "V1",
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "kind",
    "offset_s",
    "track",
    "audio_track",
    "entry_index"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_match_color`

Aproxima luminância, temperatura e saturação de um quadro.

Parameters (required in **bold**) — `dry_run`, **`entry_index`**, **`project_path`**, **`reference_path`**, `reference_s`, `strength`, `track`

<details><summary>Input schema</summary>

```json
{
  "additionalProperties": false,
  "properties": {
    "dry_run": {
      "type": "boolean"
    },
    "entry_index": {
      "minimum": 0,
      "type": "integer"
    },
    "project_path": {
      "type": "string"
    },
    "reference_path": {
      "type": "string"
    },
    "reference_s": {
      "minimum": 0,
      "type": "number"
    },
    "strength": {
      "maximum": 1,
      "minimum": 0,
      "type": "number"
    },
    "track": {
      "default": "V1",
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "reference_path",
    "entry_index"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_assemble_on_beats`

Monta mídia entre batidas consecutivas com fades nas pontas.

Parameters (required in **bold**) — `audio_path`, `beat_times_s`, **`media_paths`**, `min_clip_s`, **`project_path`**, `track`, `transition_s`

<details><summary>Input schema</summary>

```json
{
  "additionalProperties": false,
  "oneOf": [
    {
      "required": [
        "beat_times_s"
      ]
    },
    {
      "required": [
        "audio_path"
      ]
    }
  ],
  "properties": {
    "audio_path": {
      "type": "string"
    },
    "beat_times_s": {
      "items": {
        "minimum": 0,
        "type": "number"
      },
      "minItems": 1,
      "type": "array"
    },
    "media_paths": {
      "items": {
        "minLength": 1,
        "type": "string"
      },
      "minItems": 1,
      "type": "array"
    },
    "min_clip_s": {
      "minimum": 0,
      "type": "number"
    },
    "project_path": {
      "type": "string"
    },
    "track": {
      "default": "V1",
      "type": "string"
    },
    "transition_s": {
      "minimum": 0,
      "type": "number"
    }
  },
  "required": [
    "project_path",
    "media_paths"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_add_mask`

Spotlight em coordenadas normalizadas de centro e tamanho.

Parameters (required in **bold**) — `dim_background`, `entry_index`, `height`, `invert`, **`project_path`**, **`shape`**, `softness`, `track`, `width`, `x`, `y`

<details><summary>Input schema</summary>

```json
{
  "additionalProperties": false,
  "properties": {
    "dim_background": {
      "maximum": 1,
      "minimum": 0,
      "type": "number"
    },
    "entry_index": {
      "minimum": 0,
      "type": "integer"
    },
    "height": {
      "maximum": 1,
      "minimum": 0,
      "type": "number"
    },
    "invert": {
      "type": "boolean"
    },
    "project_path": {
      "type": "string"
    },
    "shape": {
      "enum": [
        "circle",
        "rect",
        "vignette"
      ],
      "type": "string"
    },
    "softness": {
      "maximum": 1,
      "minimum": 0,
      "type": "number"
    },
    "track": {
      "default": "V1",
      "type": "string"
    },
    "width": {
      "maximum": 1,
      "minimum": 0,
      "type": "number"
    },
    "x": {
      "maximum": 1,
      "minimum": 0,
      "type": "number"
    },
    "y": {
      "maximum": 1,
      "minimum": 0,
      "type": "number"
    }
  },
  "required": [
    "project_path",
    "shape"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_manage_brand_kit`

Gerencia kits locais e aplica padrões ao projeto e LUT à faixa.

Parameters (required in **bold**) — **`action`**, `id`, `kit`, `project_path`, `track`

<details><summary>Input schema</summary>

```json
{
  "additionalProperties": false,
  "oneOf": [
    {
      "properties": {
        "action": {
          "const": "list"
        }
      }
    },
    {
      "properties": {
        "action": {
          "enum": [
            "get",
            "delete"
          ]
        }
      },
      "required": [
        "id"
      ]
    },
    {
      "properties": {
        "action": {
          "const": "save"
        }
      },
      "required": [
        "id",
        "kit"
      ]
    },
    {
      "properties": {
        "action": {
          "const": "apply"
        }
      },
      "required": [
        "id",
        "project_path"
      ]
    }
  ],
  "properties": {
    "action": {
      "enum": [
        "list",
        "get",
        "save",
        "delete",
        "apply"
      ],
      "type": "string"
    },
    "id": {
      "pattern": "^[A-Za-z0-9_-]{1,64}$",
      "type": "string"
    },
    "kit": {
      "additionalProperties": false,
      "minProperties": 1,
      "properties": {
        "ass_style": {
          "minLength": 1,
          "type": "string"
        },
        "default_lut": {
          "minLength": 1,
          "type": "string"
        },
        "font": {
          "minLength": 1,
          "type": "string"
        },
        "lower_third": {
          "minLength": 1,
          "type": "string"
        },
        "palette": {
          "items": {
            "pattern": "^#[a-fA-F0-9]{6}$",
            "type": "string"
          },
          "type": "array"
        },
        "target_lufs": {
          "maximum": 0,
          "minimum": -70,
          "type": "number"
        }
      },
      "type": "object"
    },
    "project_path": {
      "type": "string"
    },
    "track": {
      "default": "V1",
      "type": "string"
    }
  },
  "required": [
    "action"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_detect_highlights`

Ranqueia trechos sem sobreposição por fala, RMS e cortes. Padrões de 8 a 45 segundos.

Parameters (required in **bold**) — `max_s`, **`media_path`**, `min_s`, `top_n`, **`transcript_json_path`**

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "max_s": {
      "default": 45,
      "exclusiveMinimum": 0,
      "type": "number"
    },
    "media_path": {
      "type": "string"
    },
    "min_s": {
      "default": 8,
      "exclusiveMinimum": 0,
      "type": "number"
    },
    "top_n": {
      "default": 5,
      "maximum": 100,
      "minimum": 1,
      "type": "integer"
    },
    "transcript_json_path": {
      "type": "string"
    }
  },
  "required": [
    "transcript_json_path",
    "media_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_suggest_broll`

Pesquisa footage local por segmento. provider envia termos ao serviço habilitado. apply exige project_path e insere apenas arquivos locais sem áudio em V2.

Parameters (required in **bold**) — `apply`, `library`, `project_path`, `provider`, `top_n`, **`transcript_json_path`**

<details><summary>Input schema</summary>

```json
{
  "if": {
    "properties": {
      "apply": {
        "const": true
      }
    },
    "required": [
      "apply"
    ]
  },
  "properties": {
    "apply": {
      "default": false,
      "type": "boolean"
    },
    "library": {
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "provider": {
      "enum": [
        "pexels",
        "pixabay"
      ],
      "type": "string"
    },
    "top_n": {
      "default": 5,
      "maximum": 100,
      "minimum": 1,
      "type": "integer"
    },
    "transcript_json_path": {
      "type": "string"
    }
  },
  "required": [
    "transcript_json_path"
  ],
  "then": {
    "required": [
      "project_path"
    ]
  },
  "type": "object"
}
```

</details>

### `kdenlive_close_gaps`

Remove todas as lacunas (<blank>) de uma faixa fechando o espaço entre clipes (ripple), com suporte opcional a linked_tracks / auto_link para manter sincronia A/V.

Parameters (required in **bold**) — `auto_link`, `linked_tracks`, `min_gap_s`, **`project_path`**, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "auto_link": {
      "default": false,
      "description": "Se true, fecha lacunas também na faixa pareada de áudio/vídeo correspondente (ex.: V1 -> A1).",
      "type": "boolean"
    },
    "linked_tracks": {
      "description": "Lista explícita de faixas adicionais nas quais fechar lacunas juntas.",
      "items": {
        "type": "string"
      },
      "type": "array"
    },
    "min_gap_s": {
      "default": 0.0,
      "description": "Fecha apenas lacunas com duração >= min_gap_s (padrão: 0.0 = todas).",
      "minimum": 0.0,
      "type": "number"
    },
    "project_path": {
      "type": "string"
    },
    "track": {
      "default": "V1",
      "type": "string"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_copy_attributes`

Copia filtros (cor, grade, transformação, efeitos) de um clipe referência para outros clipes da faixa destino (ou apenas clipes do mesmo producer_id).

Parameters (required in **bold**) — **`project_path`**, `replace_existing`, `same_producer_only`, `services`, **`source_entry_index`**, `source_track`, `target_entry_indices`, `target_track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "project_path": {
      "type": "string"
    },
    "replace_existing": {
      "default": false,
      "description": "Se true, remove filtros existentes de mesmo mlt_service nos clipes destino antes de copiar.",
      "type": "boolean"
    },
    "same_producer_only": {
      "default": false,
      "description": "Se true, copia apenas para clipes que usam o mesmo producer_id do clipe de origem.",
      "type": "boolean"
    },
    "services": {
      "description": "Lista opcional de mlt_service para copiar (se omitido, copia todos os filtros não-internos do clipe).",
      "items": {
        "type": "string"
      },
      "type": "array"
    },
    "source_entry_index": {
      "minimum": 0,
      "type": "integer"
    },
    "source_track": {
      "default": "V1",
      "type": "string"
    },
    "target_entry_indices": {
      "description": "Índices específicos na faixa destino (se omitido, aplica a todos os clipes da faixa destino exceto o de origem).",
      "items": {
        "minimum": 0,
        "type": "integer"
      },
      "type": "array"
    },
    "target_track": {
      "description": "Faixa destino (padrão: mesma faixa de origem).",
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "source_entry_index"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_diff_project`

Compara um projeto .kdenlive contra outro arquivo .kdenlive ou contra um snapshot automático em .<projeto>.kdenlive.history/, retornando delta de duração, faixas, clipes, filtros e marcadores.

Parameters (required in **bold**) — `other_project_path`, **`project_path`**, `snapshot_id`, `steps_back`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "other_project_path": {
      "description": "Outro projeto .kdenlive para comparar como estado 'before' (alternativa a snapshot_id/steps_back).",
      "type": "string"
    },
    "project_path": {
      "description": "Projeto atual (estado 'after').",
      "type": "string"
    },
    "snapshot_id": {
      "description": "ID de snapshot de kdenlive_list_snapshots para usar como estado 'before'.",
      "type": "string"
    },
    "steps_back": {
      "default": 1,
      "description": "Quantos snapshots voltar quando other_project_path e snapshot_id são omitidos (padrão: 1 = último snapshot).",
      "minimum": 1,
      "type": "integer"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_clean_cache`

Inspeciona e limpa caches associados a um projeto .kdenlive (motion_cache, history, redo, proxies, vfx_cache) com dry_run=true por padrão e relatório de MB liberáveis.

Parameters (required in **bold**) — `categories`, `dry_run`, `keep_latest_snapshots`, **`project_path`**

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "categories": {
      "description": "Categorias a limpar (padrão: ['all']).",
      "items": {
        "enum": [
          "all",
          "motion_cache",
          "history",
          "redo",
          "proxies",
          "vfx_cache"
        ],
        "type": "string"
      },
      "type": "array"
    },
    "dry_run": {
      "default": true,
      "description": "Se true (padrão), apenas calcula o espaço liberável sem apagar arquivos.",
      "type": "boolean"
    },
    "keep_latest_snapshots": {
      "default": 5,
      "description": "Quantos snapshots mais recentes preservar em .kdenlive.history/ (padrão: 5).",
      "minimum": 0,
      "type": "integer"
    },
    "project_path": {
      "type": "string"
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_open_timeline_ui`

Abre o MCP App interativo Kdenlive Timeline Studio (inline no chat, painel lateral aux_pane ou sidebar global) com timeline multi-faixa, monitor melt com scrubbing, validação ao vivo e ações rápidas. Todos os parâmetros são opcionais.

Parameters (required in **bold**) — `focus_time_s`, `project_path`, `search_dir`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "focus_time_s": {
      "description": "Posição inicial opcional da agulha em segundos.",
      "minimum": 0.0,
      "type": "number"
    },
    "project_path": {
      "description": "Caminho de um arquivo .kdenlive (opcional; se omitido, descobre projetos recentes automaticamente).",
      "type": "string"
    },
    "search_dir": {
      "description": "Diretório opcional para buscar arquivos .kdenlive.",
      "type": "string"
    }
  },
  "type": "object"
}
```

</details>

### `kdenlive_ui_render_frame`

App-only: renderiza um frame do projeto .kdenlive via melt (normal, split Antes/Depois ou scopes RGB) e retorna data_url para o monitor do MCP App.

Parameters (required in **bold**) — `mode`, **`project_path`**, `split_position`, `time_tc`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "mode": {
      "default": "normal",
      "enum": [
        "normal",
        "compare_raw",
        "scopes"
      ],
      "type": "string"
    },
    "project_path": {
      "type": "string"
    },
    "split_position": {
      "default": 0.5,
      "maximum": 0.9,
      "minimum": 0.1,
      "type": "number"
    },
    "time_tc": {
      "default": 0,
      "oneOf": [
        {
          "type": "number"
        },
        {
          "type": "string"
        }
      ]
    }
  },
  "required": [
    "project_path"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_ui_quick_action`

App-only: executa ações rápidas diretas do MCP App (reload, undo, redo, promote_drafts, toggle_mute, toggle_hide, remove_clip, close_gaps, open_in_kdenlive) e devolve o estado atualizado da timeline.

Parameters (required in **bold**) — **`action`**, `entry_index`, **`project_path`**, `ripple`, `track`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "action": {
      "enum": [
        "reload",
        "undo",
        "redo",
        "promote_drafts",
        "toggle_mute",
        "toggle_hide",
        "remove_clip",
        "close_gaps",
        "open_in_kdenlive"
      ],
      "type": "string"
    },
    "entry_index": {
      "minimum": 0,
      "type": "integer"
    },
    "project_path": {
      "type": "string"
    },
    "ripple": {
      "default": true,
      "type": "boolean"
    },
    "track": {
      "type": "string"
    }
  },
  "required": [
    "project_path",
    "action"
  ],
  "type": "object"
}
```

</details>

### `kdenlive_ui_list_projects`

App-only: lista projetos .kdenlive recentes no workspace e pastas padrão para o seletor do MCP App.

Parameters (required in **bold**) — `limit`, `search_dir`

<details><summary>Input schema</summary>

```json
{
  "properties": {
    "limit": {
      "default": 30,
      "maximum": 100,
      "minimum": 1,
      "type": "integer"
    },
    "search_dir": {
      "type": "string"
    }
  },
  "type": "object"
}
```

</details>

## Resources (8)

### `Kdenlive Project & Export Presets`

Presets prontos de projeto (1080p, 4K, Reels, Cinema) e exportação.

`kdenlive://presets` · `application/json`

### `Kdenlive Local Assets Library`

Catálogo local de presets de efeitos, LUTs .cube, overlays, máscaras luma, SFX e templates EffectCraft (assets/motion/).

`kdenlive://assets` · `application/json`

### `EffectCraft Motion Graphics Catalog`

Catálogo unificado de templates locais (.ecproj/.ectemplate), 8 templates built-in do EffectCraft e 8 text presets nativos.

`kdenlive://motion-catalog` · `application/json`

### `EffectCraft JSX Cookbook`

Receitas JSX verificadas para EffectCraft (KDENLIVE_WIDTH/HEIGHT/FPS, sourceRectAtTime, easing por expressão, texto cinético e undo groups).

`kdenlive://effectcraft-jsx-cookbook` · `text/markdown`

### `Kdenlive Local & Optional External Libraries`

Registro de bibliotecas locais configuradas (~/.kdenlive-mcp/libraries.json), pastas nativas Kdenlive/EffectCraft, status de sandbox e provedores externos opcionais.

`kdenlive://libraries` · `application/json`

### `ArtCraft / CraftSuite Ecosystem Status`

Inventário ao vivo dos aplicativos open-source em Rust da família ArtCraft/storytold (EffectCraft, SoundCraft, PhotoCraft, VectorCraft, LightCraft, AniCraft, DeckCraft, DesignCraft, FigCraft, MaterialCraft, TextureCraft, FilmCraft) e gateway craft-ai-mcp.

`kdenlive://craft-suite` · `application/json`

### `Color Grading, Safe Zones & Audio Loudness Specs`

Especificações técnicas de loudness (LUFS/True Peak), safe zones (16:9 e 9:16) e receitas MLT validadas (timeremap, glaxnimate, lift_gamma_gain, afftdn, pillar_echo).

`kdenlive://color-and-audio-specs` · `application/json`

### `Kdenlive Timeline Studio (MCP App UI)`

Interface interativa autocontida (SEP-1865 / @modelcontextprotocol/ext-apps) para timeline multi-faixa, scrubbing no melt, validação e ações rápidas.

`ui://kdenlive/timeline.html` · `text/html;profile=mcp-app`

## Prompts (10)

### `edit-reels`

Edição dinâmica vertical 9:16 com cortes de silêncio, legendas estilizadas ASS, zoom/ritmo e áudio normalizado.

- `media_path` (optional) — Caminho do vídeo de entrada (opcional)
- `style` (optional) — Estilo visual/ritmo desejado (ex.: dinâmico, clean, impactante)

### `clean-podcast`

Limpeza de silêncios, normalização EBU R128, preset clean_voice_podcast, ducking de trilha e exportação de capítulos YouTube.

- `media_path` (optional) — Caminho do vídeo/áudio do podcast (opcional)
- `style` (optional) — Tom/ritmo desejado (ex.: natural, ágil, broadcast)

### `cinematic-grade`

Preservação de resolução/FPS originais, aplicação de LUT .cube ou preset cinematográfico, fades suaves, preview inline e exportação GPU.

- `media_path` (optional) — Caminho do vídeo original (opcional)
- `style` (optional) — Look cinematográfico desejado (ex.: teal_and_gold, warm_cinema, filmic)

### `motion-graphics`

Combina EffectCraft (motion graphics com canal alpha, lower-thirds, títulos cinéticos, badges e scripts JSX) diretamente na timeline do Kdenlive.

- `media_path` (optional) — Caminho do vídeo base (opcional)
- `style` (optional) — Tipo de motion graphic desejado (ex.: lower_third_modern, title_kinetic_hero, callout_badge ou script JSX)

### `youtube-graphics-pack`

Pacote completo para YouTube: lower-thirds, chapter cards sincronizados com marcadores, CTA Inscreva-se e transições stinger com SFX.

- `media_path` (optional) — Caminho do vídeo principal (opcional)
- `style` (optional) — Identidade visual/tom desejado (ex.: tech, educacional, corporativo)

### `reels-viral-graphics`

Gráficos verticais 9:16 com safe zones: hook inicial, KPIs/callouts, legendas cinéticas e fluxo Draft → Master.

- `media_path` (optional) — Caminho do vídeo vertical (opcional)
- `style` (optional) — Ritmo visual desejado (ex.: impactante, clean, creator)

### `youtube-full-production`

Produção completa YouTube combinando Kdenlive + EffectCraft + SoundCraft (master de áudio) + PhotoCraft (thumbnail PSD) + capítulos.

- `media_path` (optional) — Caminho do vídeo principal (opcional)
- `style` (optional) — Identidade visual/tom desejado (ex.: tech, review, documental)

### `slides-to-course-video`

Converte apresentações DeckCraft (.deckcraft/.pptx) em vídeo de aula/explicador no Kdenlive com marcadores, transições e voiceover.

- `media_path` (optional) — Caminho do deck (.deckcraft/.pptx) ou áudio de narração (opcional)
- `style` (optional) — Ritmo desejado (ex.: aula, pitch, corporativo)

### `vfx-text-behind-subject`

Isola o apresentador/objeto com Roto Brush SAM2 (EffectCraft) para posicionar títulos gigantes ou motion graphics atrás do sujeito na timeline do Kdenlive.

- `media_path` (optional) — Caminho do vídeo de entrada (opcional)
- `style` (optional) — Estilo da tipografia atrás do sujeito (ex.: bold, editorial, neon)

### `multicam-podcast`

Fluxo de podcast: limpeza de voz/ruído, SoundCraft round-trip, visualizador de áudio nativo, ducking e exportação de capítulos.

- `media_path` (optional) — Caminho do episódio principal (opcional)
- `style` (optional) — Estilo de masterização/visual (ex.: studio, broadcast, youtube)
