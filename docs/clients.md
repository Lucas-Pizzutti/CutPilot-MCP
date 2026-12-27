# Connect CutPilot (kdenlive-mcp) · v0.14.0

> CutPilot is the public brand for the native Rust `kdenlive-mcp` server. The binary name (`kdenlive-mcp`) and MCP tool prefix (`kdenlive_*`) stay unchanged for backwards compatibility.

Choose one configuration per client. The client launches the server over stdio without arguments. Replace `/path/to/bin/kdenlive-mcp` with the absolute path to the extracted executable. On Windows, use forward slashes such as `C:/Tools/Kdenlive-MCP/bin/kdenlive-mcp.exe`. For a source build, point to `server-rs/target/release/kdenlive-mcp` instead (add `.exe` on Windows).

Merge entries with existing settings. Keep machine-specific paths in your local client configuration. The repository's portable `mcp_config.json` assumes the Windows plugin root as the working directory.

## Codex CLI

Add this table to `~/.codex/config.toml`.

```toml
[mcp_servers.kdenlive]
command = "/path/to/bin/kdenlive-mcp"
args = []
```

Alternatively, run `codex mcp add kdenlive -- "/path/to/bin/kdenlive-mcp"`. Check registration with `codex mcp list`. Start Codex from this repository to load its editing instructions in `AGENTS.md`.

## Claude Code

Run the [Claude Code command](https://code.claude.com/docs/en/mcp) from the project directory.

```sh
claude mcp add --transport stdio kdenlive -- "/path/to/bin/kdenlive-mcp"
claude mcp list
```

## Claude Desktop, Cursor and Antigravity

Use the same JSON in the relevant file.

| Client | Location |
| --- | --- |
| [Claude Desktop](https://modelcontextprotocol.io/docs/develop/build-server) | Open Settings → Developer → Edit Config (`claude_desktop_config.json`). |
| [Cursor](https://cursor.com/docs/context/mcp) | `.cursor/mcp.json` in the workspace or `~/.cursor/mcp.json` globally. |
| [Antigravity](https://antigravity.google/docs/mcp/) | `~/.gemini/config/mcp_config.json` globally or `.agents/mcp_config.json` in the workspace. Skip this if the installed plugin already registers the server. |

```json
{
  "mcpServers": {
    "kdenlive": {
      "command": "/path/to/bin/kdenlive-mcp",
      "args": []
    }
  }
}
```

## VS Code

For the [editor-managed configuration](https://code.visualstudio.com/docs/agents/run/manage-mcp-servers), create `.vscode/mcp.json` in a trusted workspace. This file uses `servers` as its top-level key.

```json
{
  "servers": {
    "kdenlive": {
      "type": "stdio",
      "command": "/path/to/bin/kdenlive-mcp",
      "args": []
    }
  }
}
```

## Toolset profiles (optional, saves context tokens)

By default the server exposes all **130 tools** (`--profile full`). For day-to-day editing in clients with tighter context windows (such as Claude Desktop or Cursor), pass `--profile creator` in `args` (or set `KDENLIVE_MCP_PROFILE=creator`):

- `minimal` — core timeline editing, inspection, preview and export.
- `creator` *(recommended for everyday editing)* — core editing, audio/voice cleanup, color/LUTs, subtitles, motion graphics and Timeline Studio UI.
- `studio` — adds VFX round-trips, ArtCraft/CraftSuite, local libraries and Wave 4/5 workflows.
- `full` *(default)* — all 130 tools.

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

## Verify the connection

Restart your client and ask it to run `kdenlive_check_environment`. A tool response confirms the connection even when media dependencies are missing. Check the client's `PATH` for `ffmpeg`, `ffprobe` and `melt`. For optional motion rendering, set `EFFECTCRAFT_CLI` to the executable path in the server's environment.

Run `kdenlive_list_assets`. If the bundled presets are missing, keep `assets/` beside `bin/` or set `KDENLIVE_MCP_ASSETS` to the absolute assets directory.

[Browse the tool reference](./TOOLS.md) · [Open the showcase](./index.html)
