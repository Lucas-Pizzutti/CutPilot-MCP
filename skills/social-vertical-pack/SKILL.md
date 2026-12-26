---
name: social-vertical-pack
description: Prepare versões verticais 9:16 para Reels, Shorts e TikTok com reenquadramento, legendas ASS, ganchos, cortes na batida e capas.
---

# Vídeo vertical

Crie uma versão separada em 1080 × 1920 com o FPS do original. Confira orientação e duração com `kdenlive_probe_media`. Marque o trecho que entrega a promessa do vídeo e use uma frase curta ou um gesto como abertura.

1. Aplique `kdenlive_smart_reframe` em `mode="crop_pan"`. Use `focus_points` nas mudanças de posição do rosto. Para grupos ou telas que perderiam conteúdo, experimente `blur_bg`. Verifique se não sobraram barras pretas.
2. Detecte batidas com `kdenlive_detect_beats` na trilha fornecida. Escolha as batidas que reforçam a fala e ajuste os cortes em quadros. Use `kdenlive_add_speed` para taxa constante ou `kdenlive_add_speed_ramp` para acelerar e voltar à velocidade normal. Confira o sincronismo antes das legendas.
3. Insira o gancho com `kdenlive_add_motion_graphic` em V2. No template `callout_badge`, revise as camadas Label e Value. Para texto atrás da pessoa, siga a skill effectcraft-vfx e reserve V3.
4. Revise o SRT e gere ASS com `kdenlive_add_styled_subtitles`. Experimente `karaoke_highlight` e confira a temporização palavra por palavra. Use duas linhas curtas com contraste suficiente.
5. Como ponto de partida, deixe livres 10% no topo, 20% embaixo e 15% à direita. Confira as zonas seguras na interface de cada destino. Evite cobrir olhos, produto e controles.
6. Gere uma capa com `kdenlive_create_thumbnail`, `project_path`, `time_tc`, `width=1080`, `height=1920`, `output_path` e `return_image=true`. Use PSD transparente no PhotoCraft ou `fallback_ffmpeg=true`. Mantenha o título legível em recortes centrais.

Revise o primeiro segundo, a rampa e o último quadro com `kdenlive_render_contact_sheet`. Valide o projeto, exporte cada versão separadamente e confira as dimensões e o áudio do arquivo final.
