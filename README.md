# Kdenlive-MCP · v0.14.0

<!-- Demo video embed placeholder: replace this blockquote with the GitHub-hosted MP4 attachment URL on its own line. -->
> **Demo video coming soon** · From interview footage to an editable timeline.
> Try the [timeline inspector](https://lucas-pizzutti.github.io/Kdenlive-MCP/inspector/) with its built-in sample.

[Português](README.pt-BR.md) · [Showcase](https://lucas-pizzutti.github.io/Kdenlive-MCP/) · [Connect a client](docs/clients.md) · [Tool reference](docs/TOOLS.md) · [Changelog](CHANGELOG.md)

Edit video from an MCP client and keep refining the same project in Kdenlive. The native Rust server reads and writes `.kdenlive` projects (MLT XML) and runs media tools locally over stdio.

## Try an edit

> Inspect interview.mp4 and create a new project matching its frame rate and resolution. Find pauses longer than two seconds. Show me the proposed cuts before changing the timeline, then render a contact sheet for review.

- **130 tools, 8 resources (+ 3 resource templates), 10 prompts, 5 modular skills and a native MCP App (SEP-1865)** cover the interactive Kdenlive Timeline Studio (`ui://kdenlive/timeline.html`), `--profile`/`--toolsets` filtering, Wave 5 editorial AI (transcript/filler cutting, multicam auto-switch, J/L-cuts, color matching, beat assembly, MLT masks, Brand Kits), local STT transcription, multicam audio sync, nested sequences, multi-format batch export, synchronized cuts, speed ramping (`timeremap`), native Lottie (`glaxnimate`), color grading & video scopes, voice cleanup, EffectCraft VFX round-trips (Roto SAM2, Content-Aware Fill, tracking, `.aep`, OTIO/EDL/FCPXML), ArtCraft/CraftSuite companion apps (PhotoCraft, SoundCraft, VectorCraft, AniCraft, LightCraft, DeckCraft, FilmCraft, DesignCraft), snapshots (`undo`/`redo`), and GPU export.
- **[12 EffectCraft templates](assets/motion/catalog.json)** support draft previews and full-quality replacements in place. Motion rendering requires EffectCraft CLI.
- **[16 effect presets](assets/presets.json)** ship alongside 6 LUTs, 5 luma masks, 3 overlays and 5 sound effects. Search your own libraries locally. External providers are off by default.

## Get started

1. Install [Kdenlive](https://kdenlive.org/download/). For analysis and rendering, make sure the client can find `ffprobe`, `ffmpeg` and MLT's `melt`. On Windows, try `winget install KDE.Kdenlive`.
2. Extract a [release](https://github.com/Lucas-Pizzutti/Kdenlive-MCP/releases) for Windows or Linux x86_64, or macOS arm64 or x86_64. Keep `bin/` and `assets/` together. You can also build from source with stable Rust.
3. [Register the executable](docs/clients.md) in your MCP client (pass `--profile creator` if you want a smaller toolset to save context tokens, or omit it for all 130 tools). Restart the client and ask it to call `kdenlive_check_environment`, then `kdenlive_list_assets`.

### Build from source

Run from the repository root.

```sh
cargo build --locked --release --manifest-path server-rs/Cargo.toml
cargo test --locked --manifest-path server-rs/Cargo.toml
```

Use `server-rs/target/release/kdenlive-mcp` (add `.exe` on Windows). On Windows, [build-and-sync.ps1](scripts/build-and-sync.ps1) also updates the repository binary and installed Antigravity plugin while preserving its configuration by default.

### Local docs and timeline inspector (offline)

The showcase catalog and `.kdenlive` timeline inspector in `docs/` run 100% locally in your browser (no backend, no file uploads). Because browsers block `fetch()` and ES modules over `file://`, serve `docs/` over local HTTP:

```sh
python -m http.server 4173 --bind 127.0.0.1 --directory docs
```

Then open `http://127.0.0.1:4173/` (showcase) or `http://127.0.0.1:4173/inspector/` (timeline inspector).

See [Codex instructions](AGENTS.md) and the [editing skill](skills/kdenlive/SKILL.md) for project safety, linked tracks and the EffectCraft workflow.

[MIT license](LICENSE)
