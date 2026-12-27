# CutPilot · AI Video Editing & Timeline Studio for Kdenlive

> **v0.14.0** · Open-source native Rust MCP server (`kdenlive-mcp`) + SEP-1865 Timeline Studio

[Português (PT-BR)](README.pt-BR.md) · [Public Showcase](https://lucas-pizzutti.github.io/Kdenlive-MCP/) · [Offline Timeline Inspector](https://lucas-pizzutti.github.io/Kdenlive-MCP/inspector/) · [Setup Guide](docs/clients.md) · [130 Tools Reference](docs/TOOLS.md) · [Changelog](CHANGELOG.md)

**CutPilot** connects your AI assistant (Antigravity, Claude Desktop, Claude Code, Cursor, VS Code, Codex CLI, Goose) directly to **Kdenlive**. Describe edits in plain language—cut silences, transcribe speech locally, sync multicam footage, grade color, style captions, or batch-export for YouTube & Reels—while saving **100% standard `.kdenlive` (MLT XML) projects** that stay completely editable by hand in Kdenlive Desktop.

![CutPilot Timeline Studio MCP App](docs/media/timeline-studio.png)

*CutPilot's native SEP-1865 Timeline Studio embedded directly in supported MCP hosts — live `melt` frame scrubbing, Before/After color split, RGB scopes, Undo/Redo, and project validation.*

---

## How It Works

```mermaid
flowchart LR
    A["AI Client<br/>(Antigravity, Claude, Cursor, VS Code, Codex)"] <-->|"MCP over stdio"| B["CutPilot Server<br/>(kdenlive-mcp · Rust)"]
    B -->|"Reads & writes MLT XML<br/>+ atomic snapshots"| C[".kdenlive Project<br/>(Kdenlive 24/25/26)"]
    B -->|"Previews, scopes & GPU export"| D["Local melt & ffmpeg"]
    C -->|"Open & refine anytime"| E["Kdenlive Desktop GUI"]
    B -.->|"SEP-1865 UI"| F["Timeline Studio MCP App"]
```

1. **You describe the edit** in your MCP client—no manual timeline clicking required for repetitive rough cuts.
2. **CutPilot runs 100% locally** over stdio as a single Rust binary (`kdenlive-mcp`). It never uploads your footage and never overwrites original media files.
3. **Every edit is non-destructive and reversible:** multi-step operations run atomically via `kdenlive_batch_edit` (with `dry_run` and file-conflict guards) and automatic snapshots (`undo` / `redo`).
4. **Review visually or take over in Kdenlive:** scrub rendered frames inside the embedded **Timeline Studio MCP App**, inspect projects in the [offline browser inspector](https://lucas-pizzutti.github.io/Kdenlive-MCP/inspector/), or open the `.kdenlive` file directly in Kdenlive Desktop.

### Example prompt

> *"Probe `interview.mp4` and create a matching project. Transcribe speech locally, remove pauses longer than 2 seconds and filler words while keeping A/V synced, suggest B-roll from my local library on V2, add animated karaoke subtitles, and render a contact sheet before exporting."*

---

## What CutPilot Includes & Does

**130 MCP tools · 8 resources (+ 3 dynamic resource templates) · 10 prompts · 5 modular skills · 1 native SEP-1865 MCP App**

| Area | Key Capabilities |
| :--- | :--- |
| **Timeline & Safety** | Auto-project matching source resolution/FPS, frame-exact cuts/trims/splits, linked A/V tracks, nested sequences, atomic `batch_edit` (`dry_run` + `expected_mtime_ms` conflict guard), automatic snapshots (`undo`/`redo`), Kdenlive 24.x–26.x GUI compatibility. |
| **Speech, Audio & Smart Cuts** | Local STT (`whisper.cpp`, `faster-whisper`, `whisper`, `vosk`), transcript & filler-word cutting, highlight detection, silence auto-cut, multicam audio sync & VAD auto-switch, beat detection & beat assembly, J/L-cuts, EBU R128 loudness normalization, audio ducking & voice cleanup. |
| **Color, Captions & Vertical 9:16** | Color grading, LUTs, color match, RGB video scopes, MLT spotlight/vignette masks, animated word-pop & bilingual ASS/SRT subtitles, subject-tracking smart reframe, speed ramping (`timeremap`), native Lottie (`glaxnimate`) & reusable Brand Kits. |
| **Timeline Studio (MCP App)** | Embedded SEP-1865 interactive UI (`ui://kdenlive/timeline.html`) with live `melt` frame scrubbing, Before/After split slider, RGB scopes, track mute/hide, draft→master promotion & zero-token app-only tools. |
| **GPU & Multi-Format Export** | Auto-detects `NVENC`, `QSV`, `AMF`, `VAAPI` and `VideoToolbox`. Supports lossless cuts and 1-call `batch_export` queues (16:9 master, 9:16 Reels, 1:1 social, podcast audio, thumbnails, YouTube chapters, OTIO/EDL/FCPXML interchange). |
| **Motion Graphics & CraftSuite *(Optional)*** | 12 built-in EffectCraft templates with fast draft previews and 1-click promotion to ProRes 4444 master, optional VFX round-trips (Roto SAM2, Content-Aware Fill, tracking, `.aep`) and companion ArtCraft/CraftSuite apps (SoundCraft, PhotoCraft, FilmCraft, DesignCraft, VectorCraft, AniCraft, DeckCraft). |

### Keep AI Context Lean with `--profile`

By default, CutPilot exposes all **130 tools** (`--profile full`). For clients with smaller context windows, pass `--profile` in `args` (or set `KDENLIVE_MCP_PROFILE`):

| Profile | Best for | What it exposes |
| :--- | :--- | :--- |
| `minimal` | Ultra-lean context | Core timeline editing, inspection, preview & export |
| `creator` *(recommended)* | Daily YouTube / Reels editing | Core editing, audio/voice, color/LUTs, subtitles, motion graphics & Timeline Studio UI |
| `studio` | Full post-production | Adds VFX round-trips, ArtCraft/CraftSuite, local libraries & Wave 4/5 AI workflows |
| `full` *(default)* | Power users | All 130 MCP tools |

---

## Requirements (Required vs Optional)

You **do not** need AI APIs, Whisper, or EffectCraft just to start editing.

| Component | Status | Purpose |
| :--- | :---: | :--- |
| **[Kdenlive](https://kdenlive.org/download/)** (`melt`, `ffmpeg`, `ffprobe`) | **Required** | Media probing, frame previews, rendering & manual GUI editing. Windows: `winget install KDE.Kdenlive`. |
| **CutPilot binary (`kdenlive-mcp`)** | **Required** | Download from [Releases](https://github.com/Lucas-Pizzutti/Kdenlive-MCP/releases) (Windows, Linux x86_64, macOS arm64/x86_64) or build from source. Keep `bin/` and `assets/` together. |
| **An MCP client** | **Required** | Antigravity, Claude Desktop, Claude Code, Cursor, VS Code, Codex CLI or Goose. |
| **Local STT** (`whisper.cpp` / `faster-whisper` / `whisper` / `vosk`) | Optional | Local speech-to-text, filler-word cutting & word-level karaoke captions. |
| **EffectCraft CLI** (`EFFECTCRAFT_CLI`) | Optional | Rendering `.ecproj`/`.ectemplate` motion graphics with alpha & VFX round-trips. |
| **ArtCraft / CraftSuite apps** | Optional | Studio companion integrations (SoundCraft, PhotoCraft, FilmCraft, DesignCraft, etc.). |
| **Stock API Keys** (`PEXELS_API_KEY`, `PIXABAY_API_KEY`, `FREESOUND_API_KEY`) | Optional | Only if you opt into Wave 2 external stock providers. |

---

## Libraries & Asset System (Local-First, Opt-In Online)

CutPilot organizes assets in **three clear tiers** with privacy and license safety built in:

1. **Tier 1 — Bundled Offline Assets (`assets/`):**
   Ships ready out of the box with **16 effect presets**, **6 cinema LUTs**, **5 luma masks**, **3 overlays**, **5 SFX**, and **12 EffectCraft motion templates**. Works 100% offline.
2. **Tier 2 — Your Local Media Libraries:**
   Register your own folders of footage, B-roll, music, SFX, LUTs, or fonts using `kdenlive_add_library`. CutPilot indexes them locally—without copying or uploading files—so your AI can search with `kdenlive_search_library` and automatically suggest silent V2 B-roll matching your transcript via `kdenlive_suggest_broll`. You can also save reusable **Brand Kits** locally (`~/.kdenlive-mcp/brands/`).
3. **Tier 3 — External Stock Providers (Disabled by Default):**
   CutPilot makes **zero external network calls** unless you explicitly opt in:
   - **Wave 1 (zero-auth, free / CC0 / CC):** KDE Store, Poly Haven, ambientCG, Fontsource, Openverse, Google Noto Lottie.
   - **Wave 2 (BYOK via env vars):** Pexels (`PEXELS_API_KEY`), Pixabay (`PIXABAY_API_KEY`), Freesound (`FREESOUND_API_KEY`).
   - **Built-in guardrails:** HTTPS host allowlist, SSRF protection, file magic-byte verification, and automatic license credits generation via `kdenlive_export_credits` (separating required attributions from CC0).

---

## Quick Start

1. **Install Kdenlive** so `melt`, `ffmpeg`, and `ffprobe` are available on your system (Windows: `winget install KDE.Kdenlive`).
2. **Download a release** from [GitHub Releases](https://github.com/Lucas-Pizzutti/Kdenlive-MCP/releases) and extract it keeping `bin/` and `assets/` side by side.
3. **Register the server in your MCP client** (see [Setup Guide](docs/clients.md) or use the interactive config generator on the [public showcase](https://lucas-pizzutti.github.io/Kdenlive-MCP/#connect)):

```json
{
  "mcpServers": {
    "kdenlive": {
      "command": "/path/to/bin/kdenlive-mcp",
      "args": ["--profile", "creator"]
    }
  }
}
```

4. **Verify:** Restart your client and ask it to run `kdenlive_check_environment` and `kdenlive_list_assets`.

---

## Build from Source

Requires stable Rust. Run from the repository root:

```sh
cargo build --locked --release --manifest-path server-rs/Cargo.toml
cargo test --locked --manifest-path server-rs/Cargo.toml
```

The compiled binary is written to `server-rs/target/release/kdenlive-mcp` (`.exe` on Windows). On Windows, [`scripts/build-and-sync.ps1`](scripts/build-and-sync.ps1) also updates `bin/kdenlive-mcp.exe` and mirrors the installed Antigravity plugin while preserving your local `mcp_config.json`.

---

## Offline Showcase & Browser Timeline Inspector

The interactive catalog and `.kdenlive` timeline inspector in `docs/` run 100% locally in your browser with zero uploads:

![CutPilot Offline Timeline Inspector](docs/media/timeline-inspector.png)

Because browsers block `fetch()` and ES modules over `file://`, serve `docs/` locally over HTTP:

```sh
python -m http.server 4173 --bind 127.0.0.1 --directory docs
```

Then open `http://127.0.0.1:4173/` (showcase) or `http://127.0.0.1:4173/inspector/` (timeline inspector).

---

## Documentation & License

- [Client Setup Guide](docs/clients.md) · [Full 130-Tool Reference](docs/TOOLS.md) · [Changelog](CHANGELOG.md)
- [Agent Workflow Guidelines](AGENTS.md) · [Editing Skill](skills/kdenlive/SKILL.md)
- Released under the [MIT License](LICENSE). *CutPilot is an independent community project and is not affiliated with KDE or the Kdenlive team.*
