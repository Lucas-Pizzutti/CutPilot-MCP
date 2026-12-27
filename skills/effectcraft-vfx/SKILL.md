---
name: effectcraft-vfx
description: Use para recorte de sujeitos, remoção de objetos, rastreamento, estabilização, gráficos reativos ou importação de After Effects em timelines Kdenlive.
---

# VFX com ida e volta pelo EffectCraft

Comece com `kdenlive_check_craft_suite` e `kdenlive_inspect_project`. Confira FPS, resolução, faixas livres e índices de entrada, incluindo lacunas. Use tempos em segundos e fim exclusivo. Em um lote, passe o projeto no nível de `kdenlive_batch_edit`.

## Texto atrás da pessoa

1. Reserve V1 para o vídeo, V2 para o título e V3 para o recorte. Escolha um trecho curto e um ponto dentro da pessoa em pixels do quadro. Consulte `kdenlive_vfx_roto_isolate` com estes argumentos adaptados ao projeto.
   
   ```json
   {"project_path":"D:/job/corte.kdenlive","track":"V1","entry_index":0,"points":[[620,370]],"model":"sam2.1-hiera-tiny","output_track":"V3","dry_run":true}
   ```

2. Confira `model_installed` e a lista de modelos. Obtenha autorização antes de baixar pesos. Se necessário, use `classical` e `strokes` com traços `fg` e `bg`, cada qual com uma lista de pares em `points`. Examine os limites de propagação em planos longos.
3. Retire `dry_run` para renderizar em ProRes 4444 RGBA. Insira o título usando `kdenlive_add_motion_graphic` na V2 no mesmo início. Confira cabelo, mãos e oclusões no primeiro quadro, no meio e no fim.

## Outras operações

- Para Content-Aware Fill, passe `mask_rect` como [x, y, largura, altura] ou `mask_points` a `kdenlive_vfx_remove_object`. Comece com `method="object"`. Para paredes, experimente `surface`. Confira bordas e cintilação antes de usar `replace_clip` com um índice.
- Em `kdenlive_vfx_track_and_pin`, escolha `2d_point` e um ponto de alto contraste para uma etiqueta. Use `face` com retângulo inicial para rosto e `3d_camera` com paralaxe para GLB. Informe `callout_text`, `pin_asset_path` ou `blur_region`. Revise todos os quadros quando houver anonimização.
- Para tremor, execute `kdenlive_vfx_warp_stabilize` com suavização moderada e `crop_mode="auto"`. Compare bordas e sincronismo com A1.
- Para amplitude, use `kdenlive_add_audio_reactive_graphic` com `audio_track="A1"`, `track="V2"` e `style="pulse_ring"`. Em `logo_bounce`, forneça logo ou texto.
- Importe AEP com `kdenlive_import_aep_motion`, `comp_name`, `quality="draft"`, `resolution="half"` e `fit_mode="auto"`. Confirme fontes e plugins. Ajuste `text_overrides` por nome e `property_overrides` por propriedade. Promova a versão aprovada com `kdenlive_update_motion_graphic`. Para Lottie, prefira `kdenlive_add_lottie_animation` quando Glaxnimate estiver disponível.

## Acesso e revisão

No MCP do EffectCraft, consulte `agent_folders`. Limite `--automation-read-root` às entradas autorizadas e `--automation-write-root` à pasta de saída. Use `kdenlive_stage_asset` para ativos permitidos. Respeite recusas de scripts e caminhos. Preserve .vfx_cache enquanto o projeto referenciar seus arquivos. Confira prévias e execute `kdenlive_validate_project` antes de exportar.

## Tracking e continuidade de cor

Exporte centros normalizados do rosto ou ponto para `tracking_json_path` em `kdenlive_smart_reframe` com `mode="track_subject"`. Use um array de objetos com `time_s`, `x` e `y`, ou `{"fps":30,"frames":[{"frame":0,"center":[0.4,0.5]}]}`. O tempo é relativo ao clipe quando há `entry_index`. Use apenas uma origem de pontos. O peso anterior `smoothing=0` segue cada amostra e `1` fixa o primeiro centro.

Para igualar câmeras, escolha um quadro de referência neutro. Simule `kdenlive_match_color` com `reference_path`, `reference_s`, `entry_index`, `strength=0.5` e `dry_run=true`. Após aplicar, compare a pele e os realces com `kdenlive_render_preview` e `compare_raw=true`. Confira a passagem entre planos em `kdenlive_open_timeline_ui` antes de adicionar grão com `kdenlive_apply_film_emulation`.
