---
name: craftsuite-studio
description: Coordene aplicativos ArtCraft em Rust para produzir mídia, slides, vetores, fotos RAW, áudio e animações e integrar o resultado ao Kdenlive.
---

# Estúdio CraftSuite

Leia `kdenlive://craft-suite`. Após instalar um aplicativo, chame `kdenlive_check_craft_suite` com `refresh=true`. Verifique `cli_path` e versão. Uma GUI instalada pode vir sem CLI. Configure a variável correspondente, por exemplo `VECTORCRAFT_CLI`, e reinicie o servidor se necessário.

## Escolha a etapa

| Origem | Ação | Verificação |
|---|---|---|
| PhotoCraft | `kdenlive_create_thumbnail` com PSD transparente sobre imagem ou quadro | Confira o título e a proporção com `return_image=true` |
| VectorCraft | `kdenlive_render_vector_asset` com `vector_path` e `output_mode="rgba_png"` | Use PNG em V2 ou gere `luma_pgm` para luma |
| LightCraft | `kdenlive_develop_photo_sequence` com fotos, preset ou ajustes e uma pasta vazia | Confira a ordem e a exposição antes do timelapse |
| AniCraft | `kdenlive_add_2d_animation` com arquivo .anicraft e `format="prores"` | Confira o alpha sobre uma cor diferente |
| DeckCraft | `kdenlive_import_deck_as_video` com .pptx ou .deckcraft | Reserve V1 e V2 para dissoluções e confira capítulos |
| SoundCraft | `kdenlive_soundcraft_roundtrip` com faixas de voz e trilha | Evite duplicar o master e os stems |
| EffectCraft | Use a skill effectcraft-vfx para composição e rastreamento | Revise uma prévia de baixa resolução |

Para uma aula, importe o deck com cinco segundos por slide, confira os capítulos e sincronize a narração. Ajuste a duração dos slides antes de inserir vinhetas e gráficos. Agrupe as operações compatíveis em `kdenlive_batch_edit`. Guarde os caches ao mover o projeto.

## Intercâmbio

Para FilmCraft, exporte com `kdenlive_interchange_timeline` usando `direction="export"`, `format="otio"`, `project_path` e `output_path`. Use `send_to_effectcraft=true` para uma cópia .ecproj. Para retornar, passe `direction="import"`, `input_path` e um novo `project_path`. Confira os cortes e os marcadores. Renderize efeitos complexos antes do intercâmbio. Para EDL externo, confirme FPS, resolução e caminhos das mídias.

Use DesignCraft e FigCraft para preparar artes e MaterialCraft e TextureCraft para mapas PBR. Confira canais, espaço de cor e vínculos no GLB antes da composição. Para operações adicionais, consulte as ferramentas expostas pelo gateway `craft-ai-mcp` se estiver conectado. Respeite as pastas autorizadas e mantenha os originais separados das saídas.
