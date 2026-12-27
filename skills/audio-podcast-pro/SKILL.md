---
name: audio-podcast-pro
description: Edite podcasts e entrevistas no Kdenlive com redução de ruído, voz, ducking, masterização SoundCraft, visualizadores e capítulos.
---

# Podcast e entrevista

1. Inspecione o projeto, confirme qual microfone está em cada faixa e ouça uma amostra de fala, silêncio e sobreposição. Preserve o vínculo entre áudio e vídeo ao cortar. Use `kdenlive_detect_silence` para localizar pausas e revise respirações antes de remover material.
2. Meça o original com `kdenlive_analyze_audio`. Experimente `kdenlive_enhance_voice` com `denoise_nr` baixo em um trecho. Compare as consoantes no mesmo volume e reduza a intensidade se houver som metálico. Ajuste filtro de graves e compressão por voz.
3. Use `kdenlive_duck_audio` para abaixar a música sob a fala. Confira se a trilha volta gradualmente nas pausas e se todas as vozes acionam o efeito.
4. Para masterizar, consulte `kdenlive_check_craft_suite`. Exporte somente faixas que devem entrar na mistura. Exemplo para `kdenlive_soundcraft_roundtrip` com dois microfones já editados

   ```json
   {"project_path":"D:/job/ep.kdenlive","tracks":["A1","A2"],"output_path":"D:/job/ep-master.wav","normalize":true,"target_lufs":-16,"import_to_project":true,"output_track":"A_Master"}
   ```

   Use `session_path` para abrir uma sessão e `commands` para comandos confirmados no SoundCraft. Sem a CLI, use `kdenlive_normalize_audio`. Ao ouvir o master, silencie os originais para evitar soma em dobro.

## Alvos iniciais

| Entrega | LUFS integrados | Pico verdadeiro máximo |
|---|---:|---:|
| Podcast estéreo | −16 | −1 dBTP |
| Podcast mono | −19 | −1 dBTP |
| Vídeo para web | −14 | −1,5 dBTP |

Ajuste ao contrato da entrega. Meça de novo após codificar. Evite aplicar duas normalizações em sequência.

Para vídeo de áudio, use `kdenlive_add_audio_visualizer` com forma de onda ou espectro na faixa audível. Marque a abertura em zero e cada mudança de assunto com `kdenlive_add_marker`. Exporte com `kdenlive_export_chapters` e `format="youtube"`. Confira a ordem, a grafia dos convidados e a sincronização de uma frase no início e no fim.

## Edição de entrevistas com a Onda 5

1. Transcreva com tempos por palavra. Em `kdenlive_edit_by_transcript`, simule `remove_fillers=true` com `dry_run=true`. Confira as pausas e as faixas vinculadas antes de aplicar. Refaça a transcrição após cortes que alterem os tempos.
2. Passe `audio_tracks` e `video_tracks` na mesma ordem a `kdenlive_auto_switch_multicam`. Aumente `min_hold_s` se houver trocas demais. Use `kdenlive_add_jl_cut` com `kind="j_cut"` para antecipar a próxima voz ou `"l_cut"` para prolongar a atual. Confira as sobras de áudio em cada corte.
3. Para selecionar chamadas, execute `kdenlive_detect_highlights` com `media_path`, `transcript_json_path`, `min_s=15`, `max_s=45` e `top_n=3`. Ouça o começo e o fim de cada candidato em contexto. O ranking usa densidade de palavras, RMS e mudanças de cena.
4. Confira em `kdenlive_open_timeline_ui` o sincronismo entre as vozes, câmeras e legendas. Para uma trilha opcional, gere ASS com `soft_sub_track=true` em `kdenlive_add_styled_subtitles`. Passe o caminho retornado como `soft_sub_track` no exportador de vídeo.
