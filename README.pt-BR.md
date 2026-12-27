# Kdenlive-MCP · v0.14.0

[English](README.md) · [Vitrine](https://lucas-pizzutti.github.io/Kdenlive-MCP/) · [Configuração dos clientes](docs/clients.md) · [Ferramentas](docs/TOOLS.md) · [Histórico de versões](CHANGELOG.md)

Monte e revise vídeos pelo seu cliente MCP e continue a edição no Kdenlive. O servidor nativo em Rust usa stdio, processa a mídia localmente e lê e grava projetos `.kdenlive` (MLT XML).

> Crie um projeto com a resolução e a taxa de quadros de entrevista.mp4. Identifique pausas de mais de dois segundos e me mostre os cortes propostos. Depois da aprovação, aplique os cortes mantendo áudio e vídeo sincronizados.

## Instalação

1. Instale o [Kdenlive](https://kdenlive.org/download/). No Windows, use `winget install KDE.Kdenlive`. Confira se o servidor consegue localizar `melt`, `ffmpeg` e `ffprobe` para análise e renderização.
2. Extraia o [pacote da sua plataforma](https://github.com/Lucas-Pizzutti/Kdenlive-MCP/releases) mantendo `bin/` e `assets/` na mesma pasta. Há pacotes para Windows e Linux x86_64 e macOS arm64 e x86_64.
3. [Configure o cliente MCP](docs/clients.md) (use `--profile creator` se quiser reduzir os schemas para economizar contexto, ou omita para todas as 130 ferramentas) e reinicie-o. Peça para executar `kdenlive_check_environment` e `kdenlive_list_assets`.

Para compilar com Rust estável, execute na raiz do repositório e use o binário em `server-rs/target/release/`.

```sh
cargo build --locked --release --manifest-path server-rs/Cargo.toml
cargo test --locked --manifest-path server-rs/Cargo.toml
```

## Recursos

- **130 ferramentas, 8 recursos MCP (+ 3 resource templates), 10 prompts, 5 skills modulares e MCP App nativo (SEP-1865)** para o Kdenlive Timeline Studio (`ui://kdenlive/timeline.html`), filtro `--profile`/`--toolsets`, Onda 5 editorial (corte por transcrição/fillers, auto-switch multicam, J/L-cuts, color match, beat-sync, máscaras MLT, Brand Kits), transcrição local (Whisper/Vosk), sincronização multicâmera por áudio, sequências aninhadas, fila de exportação multi-formato, cortes sincronizados, rampa de velocidade (`timeremap`), Lottie nativo (`glaxnimate`), color grading com scopes, tratamento de voz, VFX no EffectCraft, apps ArtCraft/CraftSuite (incl. FilmCraft e DesignCraft), provedores Onda 1/2, `undo`/`redo` e exportação GPU. Explore também o [inspetor de linha do tempo offline](https://lucas-pizzutti.github.io/Kdenlive-MCP/inspector/).
- **[16 presets](assets/presets.json)** de cor, efeitos visuais e áudio, 6 LUTs, 5 máscaras luma, 3 sobreposições e 5 efeitos sonoros. Registre pastas pessoais com `kdenlive_add_library` e pesquise com `kdenlive_search_library`. Os provedores externos ficam desativados por padrão.
- **[12 modelos EffectCraft](assets/motion/catalog.json)** para animações com transparência. Instale `effectcraft-cli` e indique o caminho em `EFFECTCRAFT_CLI` se necessário. Confira as camadas em `kdenlive://motion-catalog`, gere a prévia com `quality="draft"` e troque para `quality="best"` e `resolution="full"` antes da exportação.

## Antigravity e EffectCraft

No Windows, `.\scripts\build-and-sync.ps1` compila, testa e sincroniza o plugin instalado, preservando o `mcp_config.json` local. O arquivo do repositório mantém o caminho relativo `./bin/kdenlive-mcp.exe`.

Para habilitar também o servidor MCP do EffectCraft, use a opção `-ConfigureEffectCraft` do [script](scripts/build-and-sync.ps1). Ela faz backup da configuração instalada e define as pastas autorizadas. Revise essas permissões antes de adicionar outras pastas com `-ExtraWriteRoots` ou `-ExtraReadRoots`.

Consulte o [guia de edição](skills/kdenlive/SKILL.md) para escolher entre os dois servidores, trabalhar com proxies e validar o projeto antes de exportar.

## Vitrine e inspetor locais (offline)

A vitrine do catálogo e o inspetor de projetos `.kdenlive` em `docs/` rodam 100% no navegador (sem backend nem upload de arquivos). Como navegadores bloqueiam `fetch()` e módulos ES em `file://`, sirva a pasta `docs/` via HTTP local:

```sh
python -m http.server 4173 --bind 127.0.0.1 --directory docs
```

Depois abra `http://127.0.0.1:4173/` (vitrine) ou `http://127.0.0.1:4173/inspector/` (inspetor de linha do tempo).

[Licença MIT](LICENSE)
