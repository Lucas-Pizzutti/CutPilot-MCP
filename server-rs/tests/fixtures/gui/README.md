## Projetos de regressão

Cópias reduzidas de projetos salvos pela GUI, obtidos nos anexos públicos do KDE. A versão vem de `kdenlive:docproperties.kdenliveversion`.

| Arquivo | Versão | Origem |
| --- | --- | --- |
| 24.kdenlive | 24.12.3 | [KDE 502949](https://bugs.kde.org/attachment.cgi?id=180365) |
| 25.kdenlive | 25.12.3 | [KDE 518990](https://bugs.kde.org/attachment.cgi?id=191531) |
| 26.kdenlive | 26.11.70 (desenvolvimento) | [KDE 528138](https://bugs.kde.org/attachment.cgi?id=197909) |

Preservamos os perfis, IDs, relações entre tratores, playlists, transições e o invólucro da sequência ativa. Removemos caminhos privados e propriedades editoriais. Acrescentamos em V1 uma imagem de oito segundos com LUT, uma cadeia timeremap e uma animação Glaxnimate. Esses recursos são referências de teste. A regressão visual cria a mídia localmente com FFmpeg.

Para rodar a parte visual, coloque melt e ffmpeg no PATH e execute `cargo test --locked --test gui_regression_tests -- --nocapture` dentro de server-rs.
