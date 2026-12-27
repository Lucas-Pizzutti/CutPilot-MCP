# CutPilot · Edição de Vídeo com IA & Timeline Studio para Kdenlive

> **v0.14.0** · Servidor MCP nativo em Rust (`kdenlive-mcp`) + Timeline Studio SEP-1865 de código aberto

[English](README.md) · [Vitrine Pública](https://lucas-pizzutti.github.io/CutPilot-MCP/) · [Inspetor Offline](https://lucas-pizzutti.github.io/CutPilot-MCP/inspector/) · [Guia de Configuração](docs/clients.md) · [Referência (130 Ferramentas)](docs/TOOLS.md) · [Histórico de Versões](CHANGELOG.md)

O **CutPilot** conecta seu assistente de IA (Antigravity, Claude Desktop, Claude Code, Cursor, VS Code, Codex CLI, Goose) diretamente ao **Kdenlive**. Descreva a edição em linguagem natural — remova silêncios, transcreva falas localmente, sincronize multicâmera, faça color grading, crie legendas estilizadas ou exporte em lote para YouTube e Reels — salvando **projetos `.kdenlive` (MLT XML) 100% padrão** que você pode abrir e refinar manualmente no Kdenlive Desktop a qualquer momento.

![CutPilot Timeline Studio MCP App](docs/media/timeline-studio.png)

*Timeline Studio SEP-1865 nativo do CutPilot embutido em clientes MCP compatíveis — scrubbing ao vivo no `melt`, split Antes/Depois, Scopes RGB, Undo/Redo e validação do projeto.*

---

## Como Funciona

```mermaid
flowchart LR
    A["Cliente de IA<br/>(Antigravity, Claude, Cursor, VS Code, Codex)"] <-->|"MCP via stdio"| B["Servidor CutPilot<br/>(kdenlive-mcp · Rust)"]
    B -->|"Lê e grava MLT XML<br/>+ snapshots atômicos"| C["Projeto .kdenlive<br/>(Kdenlive 24/25/26)"]
    B -->|"Prévias, scopes e export GPU"| D["melt & ffmpeg locais"]
    C -->|"Abra e refine quando quiser"| E["Kdenlive Desktop GUI"]
    B -.->|"UI SEP-1865"| F["Timeline Studio MCP App"]
```

1. **Você descreve a edição** no seu cliente MCP, sem perder tempo com cortes repetitivos na mão.
2. **O CutPilot roda 100% local** via stdio como um único binário Rust (`kdenlive-mcp`). Nenhum vídeo é enviado para a nuvem e seus arquivos originais nunca são sobrescritos.
3. **Edição não-destrutiva e reversível:** alterações em sequência rodam de forma atômica em `kdenlive_batch_edit` (com `dry_run` e proteção contra conflito de arquivo) e snapshots automáticos (`undo` / `redo`).
4. **Revise visualmente ou continue no Kdenlive:** navegue frames reais dentro do **Timeline Studio MCP App**, inspecione pelo [inspetor offline no navegador](https://lucas-pizzutti.github.io/CutPilot-MCP/inspector/) ou abra o `.kdenlive` direto no Kdenlive Desktop.

### Exemplo de pedido

> *"Analise `entrevista.mp4` e crie um projeto com a mesma resolução e FPS. Transcreva localmente, remova pausas maiores que 2s e vícios de linguagem mantendo A/V sincronizado, sugira B-roll da minha biblioteca local em V2, crie legendas estilo karaoke e gere uma folha de contato para eu revisar antes de exportar."*

---

## O Que o CutPilot Possui e Faz

**130 ferramentas MCP · 8 resources (+ 3 resource templates dinâmicos) · 10 prompts · 5 skills modulares · 1 MCP App nativo SEP-1865**

| Área | Recursos Principais |
| :--- | :--- |
| **Timeline e Segurança** | Criação automática casando resolução/FPS, cortes/trims/splits exatos por frame, sincronia A/V automática, sequências aninhadas, `batch_edit` atômico (`dry_run` + guarda `expected_mtime_ms`), snapshots automáticos (`undo`/`redo`) e compatibilidade com projetos GUI do Kdenlive 24.x–26.x. |
| **Fala, Áudio e Cortes IA** | STT local (`whisper.cpp`, `faster-whisper`, `whisper`, `vosk`), corte por transcrição e filler words, detecção de destaques, auto-corte de silêncios, sync de áudio multicâmera e auto-switch por VAD, montagem na batida, J/L-cuts, normalização EBU R128, ducking e tratamento de voz. |
| **Cor, Legendas e Vertical 9:16** | Color grading, LUTs, color match, scopes RGB, máscaras MLT (spotlight/vinheta), legendas ASS/SRT bilíngues com destaque animado por palavra, reenquadramento 9:16 com rastreamento, rampa de velocidade (`timeremap`), Lottie nativo (`glaxnimate`) e Brand Kits reutilizáveis. |
| **Timeline Studio (MCP App)** | Interface visual interativa embutida (`ui://kdenlive/timeline.html`) com scrubbing exato no `melt`, comparativo Antes/Depois, Scopes RGB, mute/hide por faixa, promoção draft→master e ferramentas exclusivas do app (custo zero de tokens no chat). |
| **Exportação GPU e em Lote** | Detecta automaticamente `NVENC`, `QSV`, `AMF`, `VAAPI` e `VideoToolbox`. Faz corte lossless e fila multi-formato em 1 chamada (`batch_export`: master 16:9, Reels 9:16, 1:1, áudio podcast, capas, capítulos YouTube e intercâmbio OTIO/EDL/FCPXML). |
| **Motion Graphics & CraftSuite *(Opcional)*** | 12 templates EffectCraft inclusos com prévia rápida (`draft`) e promoção em 1 clique para ProRes 4444 `master`, VFX opcionais (Roto SAM2, Content-Aware Fill, tracking, `.aep`) e integração com apps ArtCraft/CraftSuite (SoundCraft, PhotoCraft, FilmCraft, DesignCraft, VectorCraft, AniCraft, DeckCraft). |

### Economize Contexto com `--profile`

Por padrão, o servidor expõe todas as **130 ferramentas** (`--profile full`). Em clientes com janela de contexto menor, passe `--profile` em `args` (ou defina `KDENLIVE_MCP_PROFILE`):

| Perfil | Ideal para | O que expõe |
| :--- | :--- | :--- |
| `minimal` | Contexto mínimo | Edição básica de timeline, inspeção, prévia e exportação |
| `creator` *(recomendado)* | Edição diária (YouTube / Reels) | Timeline, áudio/voz, cor/LUTs, legendas, motion graphics e Timeline Studio UI |
| `studio` | Pós-produção completa | Adiciona VFX, ArtCraft/CraftSuite, bibliotecas locais e fluxos IA Onda 4/5 |
| `full` *(padrão)* | Uso completo | Todas as 130 ferramentas MCP |

---

## O Que É Necessário Ter (Obrigatório vs Opcional)

Você **não precisa** de APIs pagas, Whisper ou EffectCraft para começar a editar.

| Componente | Status | Para que serve |
| :--- | :---: | :--- |
| **[Kdenlive](https://kdenlive.org/download/)** (`melt`, `ffmpeg`, `ffprobe`) | **Obrigatório** | Análise de mídia, prévias, renderização e edição manual no desktop. No Windows: `winget install KDE.Kdenlive`. |
| **Binário do CutPilot (`kdenlive-mcp`)** | **Obrigatório** | Baixe nos [Releases](https://github.com/Lucas-Pizzutti/CutPilot-MCP/releases) (Windows, Linux x86_64, macOS arm64/x86_64) ou compile do código-fonte. Mantenha `bin/` e `assets/` juntos. |
| **Um cliente MCP** | **Obrigatório** | Antigravity, Claude Desktop, Claude Code, Cursor, VS Code, Codex CLI ou Goose. |
| **STT Local** (`whisper.cpp` / `faster-whisper` / `whisper` / `vosk`) | Opcional | Transcrição offline, remoção de vícios de fala e legendas karaoke por palavra. |
| **EffectCraft CLI** (`EFFECTCRAFT_CLI`) | Opcional | Renderização de motion graphics `.ecproj`/`.ectemplate` com alpha e VFX. |
| **Apps ArtCraft / CraftSuite** | Opcional | Integrações complementares de estúdio (SoundCraft, PhotoCraft, FilmCraft, DesignCraft, etc.). |
| **Chaves de Stock** (`PEXELS_API_KEY`, `PIXABAY_API_KEY`, `FREESOUND_API_KEY`) | Opcional | Apenas se você ativar provedores externos da Onda 2. |

---

## Bibliotecas e Assets (Local Primeiro, Online Só Se Ativar)

O CutPilot organiza mídia em **três camadas claras**, priorizando privacidade e licenças:

1. **Camada 1 — Assets Offline Inclusos (`assets/`):**
   Já vem pronto com **16 presets de efeitos**, **6 LUTs de cinema**, **5 máscaras luma**, **3 overlays**, **5 SFX** e **12 templates de motion EffectCraft**. Funciona 100% offline.
2. **Camada 2 — Suas Bibliotecas Locais:**
   Cadastre pastas do seu disco (B-roll, filmagens, músicas, SFX, LUTs, fontes) com `kdenlive_add_library`. O CutPilot indexa localmente — sem copiar nem subir arquivos — permitindo buscar com `kdenlive_search_library` e sugerir/inserir B-roll mudo em V2 alinhado à transcrição via `kdenlive_suggest_broll`. Também permite salvar **Brand Kits** reutilizáveis localmente (`~/.kdenlive-mcp/brands/`).
3. **Camada 3 — Provedores Externos de Stock (Desativados por Padrão):**
   O CutPilot faz **zero requisições externas** até você optar explicitamente por habilitar:
   - **Onda 1 (sem chave, gratuitos / CC0 / CC):** KDE Store, Poly Haven, ambientCG, Fontsource, Openverse, Google Noto Lottie.
   - **Onda 2 (BYOK via variáveis de ambiente):** Pexels (`PEXELS_API_KEY`), Pixabay (`PIXABAY_API_KEY`), Freesound (`FREESOUND_API_KEY`).
   - **Segurança integrada:** allowlist HTTPS, proteção anti-SSRF, validação de magic-bytes dos arquivos baixados e exportação automática de créditos (`kdenlive_export_credits`), separando atribuições obrigatórias de itens CC0.

---

## Começando em 3 Passos

1. **Instale o Kdenlive** para ter `melt`, `ffmpeg` e `ffprobe` no sistema (Windows: `winget install KDE.Kdenlive`).
2. **Baixe o pacote da sua plataforma** em [GitHub Releases](https://github.com/Lucas-Pizzutti/CutPilot-MCP/releases) e extraia mantendo `bin/` e `assets/` lado a lado.
3. **Configure o servidor no seu cliente MCP** (veja o [Guia de Configuração](docs/clients.md) ou use o gerador interativo na [vitrine pública](https://lucas-pizzutti.github.io/CutPilot-MCP/#connect)):

```json
{
  "mcpServers": {
    "kdenlive": {
      "command": "/caminho/para/bin/kdenlive-mcp",
      "args": ["--profile", "creator"]
    }
  }
}
```

4. **Valide:** Reinicie o cliente e peça para rodar `kdenlive_check_environment` e `kdenlive_list_assets`.

---

## Compilando do Código-Fonte & Plugin Antigravity

Requer Rust estável. Execute na raiz do repositório:

```sh
cargo build --locked --release --manifest-path server-rs/Cargo.toml
cargo test --locked --manifest-path server-rs/Cargo.toml
```

O binário fica em `server-rs/target/release/kdenlive-mcp` (`.exe` no Windows). No Windows, [`scripts/build-and-sync.ps1`](scripts/build-and-sync.ps1) compila, testa, atualiza `bin/kdenlive-mcp.exe` e sincroniza o plugin instalado no Antigravity preservando o `mcp_config.json` local (use `-ConfigureEffectCraft` ou `-ConfigureCraftSuite` apenas se quiser habilitar esses servidores paralelos).

---

## Vitrine e Inspetor Offline (no Navegador)

O catálogo interativo e o inspetor de projetos `.kdenlive` em `docs/` rodam 100% no navegador sem backend nem upload de arquivos:

![CutPilot Inspetor Offline de Timeline](docs/media/timeline-inspector.png)

Como navegadores bloqueiam `fetch()` e módulos ES em `file://`, sirva `docs/` via HTTP local:

```sh
python -m http.server 4173 --bind 127.0.0.1 --directory docs
```

Depois abra `http://127.0.0.1:4173/` (vitrine) ou `http://127.0.0.1:4173/inspector/` (inspetor de timeline).

---

## Documentação e Licença

- [Guia de Configuração dos Clientes](docs/clients.md) · [Referência Completa (130 Ferramentas)](docs/TOOLS.md) · [Histórico de Versões](CHANGELOG.md)
- [Regras para Agentes](AGENTS.md) · [Skill de Edição](skills/kdenlive/SKILL.md)
- Distribuído sob a [Licença MIT](LICENSE). *CutPilot é um projeto comunitário independente e não é afiliado ao KDE nem à equipe do Kdenlive.*
