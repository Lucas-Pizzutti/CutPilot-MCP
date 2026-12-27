#!/usr/bin/env python3
"""
Node-free single-file bundler for the Kdenlive-MCP native MCP App (SEP-1865).
Combines:
  - ui/vendor/ext-apps-bundle.mjs (official @modelcontextprotocol/ext-apps/app-with-deps)
  - ui/timeline.css
  - ui/timeline.js
into a single CSP-safe HTML file:
  - assets/ui/timeline.html  (embedded into kdenlive-mcp.exe via include_str!)
"""
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
UI_DIR = ROOT / "ui"
OUT_HTML = ROOT / "assets" / "ui" / "timeline.html"

HTML_BODY = """<!doctype html>
<html lang="pt-BR">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Kdenlive Timeline Studio</title>
<style>
__CSS__
</style>
</head>
<body>
<div class="app">
  <div class="topbar">
    <div class="brand-group">
      <span class="brand-title"><span class="brand-dot"></span>Kdenlive Studio</span>
      <select id="proj-select" class="proj-select" aria-label="Projeto Kdenlive"></select>
    </div>
    <div class="btn-group">
      <button id="btn-reload" class="sm" title="Recarregar do disco">Recarregar</button>
      <button id="btn-undo" class="sm" title="Desfazer (Ctrl+Z)">Undo (0)</button>
      <button id="btn-redo" class="sm" title="Refazer (Ctrl+Shift+Z)">Redo (0)</button>
      <button id="btn-promote" class="sm amber" hidden>Promover Drafts → Master</button>
      <button id="btn-open-gui" class="sm" title="Abrir no Kdenlive Desktop">Abrir Kdenlive</button>
    </div>
  </div>

  <div class="stats-bar">
    <div id="stats-pills" class="stats-pills"></div>
    <div class="btn-group">
      <span id="range-pill" class="pill accent" hidden></span>
      <span class="pill">Agulha: <strong id="playhead-tc">00:00.00</strong></span>
    </div>
  </div>

  <div id="toast" class="toast" hidden>
    <span id="toast-msg"></span>
    <button id="toast-close" class="toast-close" aria-label="Fechar aviso">×</button>
  </div>

  <div id="empty-state" class="panel empty-state">
    <strong>Nenhum projeto .kdenlive carregado</strong>
    <p>Peça ao agente para abrir ou criar um projeto, ou clique abaixo para buscar projetos recentes.</p>
    <button id="btn-refresh-list" class="primary">Buscar projetos .kdenlive</button>
  </div>

  <div id="workspace" hidden style="display:flex;flex-direction:column;gap:10px;">
    <div class="panel">
      <div class="monitor-head">
        <div class="btn-group">
          <button id="toggle-monitor" class="sm">Ocultar Monitor</button>
          <div class="seg-group" role="tablist" aria-label="Modo de preview">
            <button id="mode-normal" class="sm active" role="tab">Normal</button>
            <button id="mode-compare_raw" class="sm" role="tab">Split Antes/Depois</button>
            <button id="mode-scopes" class="sm" role="tab">Scopes RGB</button>
          </div>
          <label id="split-wrap" class="split-wrap" hidden>
            Split <input id="split-slider" type="range" min="0.1" max="0.9" step="0.05" value="0.5" style="width:76px;">
            <span id="split-val">50%</span>
          </label>
        </div>
        <button id="btn-render-frame" class="sm primary">Renderizar Frame</button>
      </div>
      <div id="monitor-body">
        <div id="monitor-stage" class="monitor-stage"></div>
        <div class="transport-bar">
          <div class="btn-group">
            <button id="btn-start" class="icon" title="Início (Home)">⏮</button>
            <button id="btn-back-1s" class="icon" title="-1s (Shift+←)">-1s</button>
            <button id="btn-back-1f" class="icon" title="-1 frame (←)">◀</button>
            <span id="tc-readout" class="tc-readout">00:00.00 / 00:00.00</span>
            <button id="btn-fwd-1f" class="icon" title="+1 frame (→)">▶</button>
            <button id="btn-fwd-1s" class="icon" title="+1s (Shift+→)">+1s</button>
            <button id="btn-end" class="icon" title="Fim (End)">⏭</button>
          </div>
          <div class="btn-group">
            <button id="btn-mark-in" class="sm" title="Marcar In (I ou [)">In [</button>
            <button id="btn-mark-out" class="sm" title="Marcar Out (O ou ])">Out ]</button>
            <button id="btn-clear-range" class="sm" hidden>Limpar</button>
          </div>
        </div>
      </div>
    </div>

    <div class="panel">
      <div class="timeline-controls">
        <div class="btn-group">
          <span style="font-weight:700;font-size:12px;">Timeline Multi-Faixa</span>
          <span class="kbd-hint">←/→ frame · I/O trecho · arraste na régua</span>
        </div>
        <div class="btn-group">
          <label class="zoom-wrap">Zoom <input id="zoom" type="range" min="1" max="16" step="0.5" value="1" style="width:90px;"><span id="zoom-val">1x</span></label>
          <button id="btn-fit" class="sm">Fit</button>
        </div>
      </div>
      <div id="timeline-frame" class="timeline-frame">
        <div id="timeline" class="timeline"></div>
      </div>
    </div>

    <div class="panel details-wrap">
      <div class="details-top">
        <span id="details-title" class="details-title">Detalhes</span>
        <div id="details-actions" class="details-actions"></div>
      </div>
      <div id="details-chips" class="meta-grid"></div>
    </div>

    <div class="panel">
      <details class="val-box">
        <summary id="val-summary">Validação</summary>
        <ul id="val-list" class="val-list"></ul>
      </details>
    </div>
  </div>
</div>
<script type="module">
__SDK_IIFE__
__APP_JS__
</script>
</body>
</html>
"""


def wrap_sdk_as_iife(sdk_src: str) -> str:
    idx = sdk_src.rfind("export{")
    if idx < 0:
        raise RuntimeError("Could not find trailing export{...} in ext-apps-bundle.mjs")
    body = sdk_src[:idx]
    export_clause = sdk_src[idx:].strip()
    m = re.match(r"^export\{(.+)\};?$", export_clause, re.DOTALL)
    if not m:
        raise RuntimeError("Unexpected export clause syntax in ext-apps-bundle.mjs")
    wanted = {
        "App",
        "applyDocumentTheme",
        "applyHostStyleVariables",
        "applyHostFonts",
        "getDocumentTheme",
    }
    pairs = []
    for item in m.group(1).split(","):
        item = item.strip()
        if " as " in item:
            local, exported = [p.strip() for p in item.split(" as ", 1)]
        else:
            local = exported = item
        if exported in wanted:
            pairs.append(f"{exported}:{local}")
    if len(pairs) < 3:
        raise RuntimeError(f"Expected SDK exports not found; got {pairs}")
    return f"const McpExtApps=(()=>{{{body}\nreturn{{{','.join(pairs)}}};}})();"


def main() -> None:
    css = (UI_DIR / "timeline.css").read_text(encoding="utf-8")
    app_js = (UI_DIR / "timeline.js").read_text(encoding="utf-8")
    sdk_src = (UI_DIR / "vendor" / "ext-apps-bundle.mjs").read_text(encoding="utf-8")
    sdk_iife = wrap_sdk_as_iife(sdk_src)

    if "</script" in sdk_iife.lower() or "</script" in app_js.lower():
        raise RuntimeError("Unsafe </script sequence found in bundled JS")

    html = (
        HTML_BODY.replace("__CSS__", css)
        .replace("__SDK_IIFE__", sdk_iife)
        .replace("__APP_JS__", app_js)
    )
    OUT_HTML.parent.mkdir(parents=True, exist_ok=True)
    OUT_HTML.write_text(html, encoding="utf-8")
    print(f"Built {OUT_HTML} ({len(html.encode('utf-8')):,} bytes)")


if __name__ == "__main__":
    main()
