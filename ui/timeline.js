/* Kdenlive Timeline Studio — MCP App (SEP-1865 / @modelcontextprotocol/ext-apps) */
const { App, applyDocumentTheme, applyHostStyleVariables, applyHostFonts } = McpExtApps;

const app = new App({ name: "Kdenlive Timeline Studio", version: "0.14.0" }, {});

const state = {
  data: null,
  projects: [],
  selected: null,
  playheadS: 0,
  rangeInS: null,
  rangeOutS: null,
  zoom: 1,
  monitorOpen: true,
  previewMode: "normal",
  splitPos: 0.5,
  previewUrl: null,
  previewMeta: "",
  renderingFrame: false,
  busy: false,
  confirmDeleteKey: null,
  confirmDeleteTimer: null,
  toast: null,
  toastErr: false,
  toastTimer: null,
  caps: {},
};

const $ = (id) => document.getElementById(id);

function fmtTc(sec) {
  const s = Math.max(0, Number(sec) || 0);
  const m = Math.floor(s / 60);
  const rem = (s - m * 60).toFixed(2).padStart(5, "0");
  return `${String(m).padStart(2, "0")}:${rem}`;
}

function normalizedRange() {
  if (state.rangeInS == null || state.rangeOutS == null) return null;
  const a = Math.min(state.rangeInS, state.rangeOutS);
  const b = Math.max(state.rangeInS, state.rangeOutS);
  if (b - a < 0.02) return null;
  return { start: a, end: b };
}

function setToast(msg, isErr = false) {
  if (state.toastTimer) {
    clearTimeout(state.toastTimer);
    state.toastTimer = null;
  }
  state.toast = msg;
  state.toastErr = isErr;
  renderToast();
  if (msg && !isErr) {
    state.toastTimer = setTimeout(() => {
      state.toast = null;
      renderToast();
    }, 3800);
  }
}

function renderToast() {
  const el = $("toast");
  if (!el) return;
  if (!state.toast) {
    el.hidden = true;
    return;
  }
  el.hidden = false;
  el.className = "toast" + (state.toastErr ? " err" : "");
  $("toast-msg").textContent = state.toast;
}

function extractPayload(result) {
  if (!result) return null;
  if (result.structuredContent && typeof result.structuredContent === "object") {
    return result.structuredContent;
  }
  const textBlock = (result.content || []).find((b) => b.type === "text" && b.text);
  if (textBlock) {
    try { return JSON.parse(textBlock.text); } catch { /* ignore */ }
  }
  return null;
}

async function callTool(name, args) {
  if (!state.caps?.serverTools && typeof app.callServerTool !== "function") {
    throw new Error("Host não expõe serverTools.");
  }
  const res = await app.callServerTool({ name, arguments: args });
  const payload = extractPayload(res);
  if (res?.isError) {
    throw new Error(payload?.error || (res.content?.[0]?.text ?? "Erro ao executar ferramenta"));
  }
  return payload;
}

function applyData(payload) {
  if (!payload || typeof payload !== "object") return;
  if (Array.isArray(payload.projects)) {
    state.projects = payload.projects;
  }
  if (payload.project_path) {
    const prevPath = state.data?.project_path;
    state.data = payload;
    if (prevPath !== payload.project_path) {
      state.selected = null;
      state.rangeInS = null;
      state.rangeOutS = null;
      state.previewUrl = null;
      state.previewMeta = "";
      state.playheadS = Number(payload.focus_time_s) || 0;
    } else if (typeof payload.focus_time_s === "number") {
      state.playheadS = payload.focus_time_s;
    }
  } else if (!state.data && payload.projects) {
    state.data = payload;
  }
  renderAll();
}

function setPlayheadOnly(sec) {
  const d = state.data;
  if (!d?.project_path) return;
  const maxDur = Math.max(0.04, Number(d.total_duration_s) || 0.04);
  state.playheadS = Math.max(0, Math.min(maxDur, sec));
  updatePlayheadPosition();
}

async function scrubTo(sec, forceRender = false) {
  setPlayheadOnly(sec);
  const d = state.data;
  if (!d?.project_path) return;
  if (!state.monitorOpen && !forceRender) return;
  if (state.renderingFrame) return;

  state.renderingFrame = true;
  renderMonitor();
  try {
    const res = await callTool("kdenlive_ui_render_frame", {
      project_path: d.project_path,
      time_tc: Number(state.playheadS.toFixed(3)),
      mode: state.previewMode,
      split_position: state.splitPos,
    });
    if (res?.data_url) {
      state.previewUrl = res.data_url;
      state.previewMeta = `${fmtTc(res.time_s ?? state.playheadS)} · f${res.frame ?? "?"} · ${res.mode || state.previewMode}`;
    }
  } catch (err) {
    setToast(`Preview falhou: ${err.message}`, true);
  } finally {
    state.renderingFrame = false;
    renderMonitor();
  }
}

async function runQuickAction(action, extra = {}) {
  const d = state.data;
  const projectPath = extra.project_path || d?.project_path;
  if (!projectPath) return;
  state.busy = true;
  renderAll();
  setToast(`Executando ${action}...`);
  try {
    const res = await callTool("kdenlive_ui_quick_action", {
      project_path: projectPath,
      action,
      ...extra,
    });
    if (res?.timeline) {
      applyData(res.timeline);
    }
    setToast(res?.message || `Ação '${action}' concluída.`);
  } catch (err) {
    setToast(err.message, true);
  } finally {
    state.busy = false;
    renderAll();
  }
}

async function attachSelectionToChat() {
  if (!state.caps?.updateModelContext) return;
  const d = state.data;
  if (!d?.project_path) return;

  const range = normalizedRange();
  const sel = state.selected;
  let label = `🎬 ${d.project_name || "Projeto"} @ ${fmtTc(state.playheadS)}`;
  let lines = [`Projeto Kdenlive: ${d.project_path}`, `Posição da agulha: ${state.playheadS.toFixed(3)}s (${fmtTc(state.playheadS)})`];

  if (range) {
    const span = (range.end - range.start).toFixed(2);
    label = `✂️ Trecho ${fmtTc(range.start)}–${fmtTc(range.end)} (${span}s)`;
    lines = [
      `Trecho selecionado na timeline do Kdenlive:`,
      `- project_path: ${d.project_path}`,
      `- in_tc: ${range.start.toFixed(3)}s (${fmtTc(range.start)})`,
      `- out_tc: ${range.end.toFixed(3)}s (${fmtTc(range.end)})`,
      `- duração do trecho: ${span}s`,
    ];
    if (sel?.kind === "clip") {
      lines.push(`- clipe focado: ${sel.trackName} entry #${sel.clip.index} (${sel.clip.clipname || sel.clip.producer})`);
    } else if (sel?.kind === "track") {
      lines.push(`- faixa focada: ${sel.trackName} (${sel.trackId})`);
    }
  } else if (sel?.kind === "clip") {
    label = `🎬 ${sel.trackName} · ${sel.clip.clipname || sel.clip.producer} (${fmtTc(sel.clip.start_s)}–${fmtTc(sel.clip.end_s)})`;
    lines = [
      `Clipe selecionado na timeline do Kdenlive:`,
      `- project_path: ${d.project_path}`,
      `- track: ${sel.trackName} (${sel.trackId})`,
      `- entry_index: ${sel.clip.index}`,
      `- producer: ${sel.clip.producer} (${sel.clip.clipname || ""})`,
      `- intervalo na timeline: ${sel.clip.start_s}s até ${sel.clip.end_s}s (duração ${sel.clip.duration_s}s)`,
      `- in/out do clipe: ${sel.clip.in} .. ${sel.clip.out}`,
      sel.clip.filters?.length ? `- filtros: ${sel.clip.filters.join(", ")}` : null,
      sel.clip.ec_tier ? `- EffectCraft tier: ${sel.clip.ec_tier} (motion_id: ${sel.clip.ec_id || ""})` : null,
    ].filter(Boolean);
  } else if (sel?.kind === "marker") {
    label = `📍 Marcador @ ${fmtTc(sel.marker.time_s)} · ${sel.marker.comment}`;
    lines = [`Marcador Kdenlive em ${d.project_path}: ${sel.marker.time_s}s (frame ${sel.marker.pos}) — "${sel.marker.comment}"`];
  } else if (sel?.kind === "track") {
    label = `🎚️ Faixa ${sel.trackName}`;
    lines = [`Faixa selecionada em ${d.project_path}: ${sel.trackName} (${sel.trackId})`];
  }

  const text = lines.join("\n");
  try {
    await app.updateModelContext({
      content: [
        {
          type: "text",
          text,
          _meta: { "com.google.antigravity/ui": { label, description: text } },
        },
      ],
    });
    setToast(`Anexado ao chat: ${label}`);
  } catch (err) {
    setToast(`Falha ao anexar contexto: ${err.message}`, true);
  }
}

async function sendAgentPrompt(message) {
  if (!state.caps?.message) return;
  try {
    await app.sendMessage({ role: "user", content: [{ type: "text", text: message }] });
    setToast("Pedido enviado ao chat.");
  } catch (err) {
    setToast(`Falha ao enviar mensagem: ${err.message}`, true);
  }
}

function updatePlayheadPosition() {
  const d = state.data;
  const dur = Math.max(0.04, Number(d?.total_duration_s) || 1);
  const pct = `${(Math.min(dur, Math.max(0, state.playheadS)) / dur) * 100}%`;
  document.querySelectorAll(".playhead").forEach((el) => {
    el.style.left = pct;
  });
  const totalTc = fmtTc(d?.total_duration_s || 0);
  const tcEl = $("tc-readout");
  if (tcEl) tcEl.textContent = `${fmtTc(state.playheadS)} / ${totalTc}`;
  const pillTc = $("playhead-tc");
  if (pillTc) pillTc.textContent = fmtTc(state.playheadS);
}

function renderMonitor() {
  const box = $("monitor-body");
  if (!box) return;
  box.hidden = !state.monitorOpen;
  $("toggle-monitor").textContent = state.monitorOpen ? "Ocultar Monitor" : "Mostrar Monitor";
  ["normal", "compare_raw", "scopes"].forEach((m) => {
    const b = $(`mode-${m}`);
    if (b) b.classList.toggle("active", state.previewMode === m);
  });

  const splitWrap = $("split-wrap");
  if (splitWrap) splitWrap.hidden = state.previewMode !== "compare_raw";
  const splitLbl = $("split-val");
  if (splitLbl) splitLbl.textContent = `${Math.round(state.splitPos * 100)}%`;

  const stage = $("monitor-stage");
  stage.classList.toggle("loading", state.renderingFrame);
  stage.replaceChildren();

  if (state.previewUrl) {
    const img = document.createElement("img");
    img.src = state.previewUrl;
    img.alt = state.previewMeta || "Preview frame";
    stage.append(img);
    const hud = document.createElement("div");
    hud.className = "monitor-hud";
    hud.textContent = state.previewMeta || fmtTc(state.playheadS);
    stage.append(hud);
  } else {
    const p = document.createElement("div");
    p.className = "monitor-placeholder";
    const strong = document.createElement("strong");
    strong.style.color = "#e2e8f0";
    strong.textContent = "Monitor de Preview (melt)";
    const hint = document.createElement("span");
    hint.textContent = "Arraste ou clique na régua TIME (ou aperte Renderizar Frame) para inspecionar o quadro exato.";
    p.append(strong, hint);
    stage.append(p);
  }

  if (state.renderingFrame) {
    const sp = document.createElement("div");
    sp.className = "monitor-spinner";
    const ring = document.createElement("span");
    ring.className = "spin-ring";
    const txt = document.createElement("span");
    txt.textContent = `Renderizando ${fmtTc(state.playheadS)}...`;
    sp.append(ring, txt);
    stage.append(sp);
  }

  const range = normalizedRange();
  const rPill = $("range-pill");
  if (rPill) {
    rPill.hidden = !range;
    if (range) {
      rPill.textContent = `Trecho: ${fmtTc(range.start)}–${fmtTc(range.end)} (${(range.end - range.start).toFixed(2)}s)`;
    }
  }
  const clearBtn = $("btn-clear-range");
  if (clearBtn) clearBtn.hidden = state.rangeInS == null && state.rangeOutS == null;
}

function renderTimeline() {
  const d = state.data;
  const tl = $("timeline");
  tl.replaceChildren();
  if (!d?.project_path) return;
  const dur = Math.max(0.1, Number(d.total_duration_s) || 1);
  const frameEl = $("timeline-frame");
  const baseW = Math.max(frameEl.clientWidth || 560, 540);
  tl.style.width = state.zoom === 1 ? "100%" : `${Math.round(baseW * state.zoom)}px`;
  const pct = (s) => `${(Math.max(0, s) / dur) * 100}%`;
  const range = normalizedRange();

  const makeRow = (label, kind, extraHeadFn, dimmed = false, headSelected = false) => {
    const row = document.createElement("div");
    row.className = "row" + (dimmed ? " is-dimmed" : "");
    const head = document.createElement("div");
    head.className = "head" + (headSelected ? " selected" : "");
    const top = document.createElement("div");
    top.className = "head-top";
    const strong = document.createElement("span");
    strong.textContent = label;
    top.append(strong);
    head.append(top);
    if (extraHeadFn) extraHeadFn(head, top);
    const lane = document.createElement("div");
    lane.className = `lane ${kind}`;
    if (range) {
      const band = document.createElement("div");
      band.className = "range-band";
      band.style.left = pct(range.start);
      band.style.width = pct(range.end - range.start);
      lane.append(band);
    }
    const ph = document.createElement("div");
    ph.className = "playhead";
    ph.style.left = pct(state.playheadS);
    lane.append(ph);
    row.append(head, lane);
    tl.append(row);
    return lane;
  };

  // Ruler with drag-to-scrub
  const ruler = makeRow("TIME", "ruler");
  const step = Math.max(1, Math.ceil(dur / Math.max(5, Math.floor((baseW * state.zoom) / 96))));
  for (let t = 0; t <= dur; t += step) {
    const tick = document.createElement("span");
    tick.className = "tick";
    tick.textContent = fmtTc(t);
    tick.style.left = pct(t);
    ruler.append(tick);
  }

  const clientXToTime = (clientX) => {
    const rect = ruler.getBoundingClientRect();
    const ratio = Math.max(0, Math.min(1, (clientX - rect.left) / Math.max(1, rect.width)));
    return ratio * dur;
  };

  ruler.onmousedown = (ev) => {
    ev.preventDefault();
    setPlayheadOnly(clientXToTime(ev.clientX));
    const onMove = (mv) => setPlayheadOnly(clientXToTime(mv.clientX));
    const onUp = (up) => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      scrubTo(clientXToTime(up.clientX), false);
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  // Markers
  const markers = d.markers || [];
  if (markers.length) {
    const mlane = makeRow(`Markers (${markers.length})`, "marker");
    for (const m of markers) {
      const b = document.createElement("button");
      b.className = "item";
      if (state.selected?.kind === "marker" && state.selected.marker.pos === m.pos) {
        b.classList.add("selected");
      }
      b.style.left = pct(m.time_s);
      b.textContent = m.comment || fmtTc(m.time_s);
      b.title = `${fmtTc(m.time_s)} · ${m.comment || ""}`;
      b.onclick = () => {
        state.selected = { kind: "marker", marker: m };
        renderAll();
        scrubTo(m.time_s, false);
      };
      mlane.append(b);
    }
  }

  const tracks = d.tracks || [];
  const videoTracks = tracks.filter((t) => !t.is_audio).slice().reverse();
  const audioTracks = tracks.filter((t) => t.is_audio);

  const renderTrackRow = (t) => {
    const kind = t.is_audio ? "audio" : "video";
    const dimmed = Boolean(t.muted || t.hidden);
    const isTrackSel = state.selected?.kind === "track" && state.selected.trackId === t.id;
    const lane = makeRow(
      t.name || t.id,
      kind,
      (head, top) => {
        const fxCount = (t.track_filters || []).length;
        if (fxCount > 0) {
          const badge = document.createElement("span");
          badge.className = "fx-dot";
          badge.textContent = `${fxCount}fx`;
          top.append(badge);
        }
        const act = document.createElement("div");
        act.className = "head-actions";
        const mBtn = document.createElement("button");
        mBtn.className = "track-btn" + (t.muted ? " on" : "");
        mBtn.textContent = "M";
        mBtn.title = t.muted ? "Desmutar faixa" : "Mutar faixa";
        mBtn.onclick = (e) => {
          e.stopPropagation();
          runQuickAction("toggle_mute", { track: t.name || t.id });
        };
        act.append(mBtn);
        if (!t.is_audio) {
          const hBtn = document.createElement("button");
          hBtn.className = "track-btn" + (t.hidden ? " on" : "");
          hBtn.textContent = "H";
          hBtn.title = t.hidden ? "Mostrar faixa" : "Ocultar faixa";
          hBtn.onclick = (e) => {
            e.stopPropagation();
            runQuickAction("toggle_hide", { track: t.name || t.id });
          };
          act.append(hBtn);
        }
        head.append(act);
        head.style.cursor = "pointer";
        head.onclick = () => {
          state.selected = { kind: "track", trackId: t.id, trackName: t.name || t.id, track: t };
          renderAll();
        };
      },
      dimmed,
      isTrackSel
    );

    for (const c of t.entries || []) {
      if (c.type !== "clip" && c.type !== "entry") continue;
      const b = document.createElement("button");
      b.className = "item";
      if (c.ec_tier) {
        b.classList.add("motion");
        if (c.ec_tier === "draft") b.classList.add("draft");
      }
      if (
        state.selected?.kind === "clip" &&
        state.selected.trackId === t.id &&
        state.selected.clip.index === c.index
      ) {
        b.classList.add("selected");
      }
      b.style.left = pct(c.start_s);
      b.style.width = pct(Math.max(0.05, c.duration_s));
      const lbl = document.createElement("span");
      lbl.textContent = c.clipname || c.producer || "clip";
      b.append(lbl);
      const tags = [];
      if (c.ec_tier) tags.push(`EC·${c.ec_tier}`);
      if (c.filters?.length) tags.push(`${c.filters.length}fx`);
      if (tags.length) {
        const sm = document.createElement("small");
        sm.textContent = tags.join(" ");
        b.append(sm);
      }
      b.title = `${c.clipname || c.producer} (${fmtTc(c.start_s)} – ${fmtTc(c.end_s)})`;
      b.onclick = () => {
        state.selected = { kind: "clip", trackId: t.id, trackName: t.name || t.id, clip: c };
        renderAll();
        scrubTo(c.start_s + Math.min(0.5, c.duration_s / 2), false);
      };
      lane.append(b);
    }
  };

  videoTracks.forEach(renderTrackRow);

  const trans = d.custom_transitions || [];
  if (trans.length) {
    const tlane = makeRow(`Trans (${trans.length})`, "transition");
    for (const tr of trans) {
      const b = document.createElement("button");
      b.className = "item";
      b.style.left = pct(tr.start_s || 0);
      b.style.width = pct(Math.max(0.15, (tr.end_s || 0.5) - (tr.start_s || 0)));
      b.textContent = tr.service || tr.id;
      tlane.append(b);
    }
  }

  audioTracks.forEach(renderTrackRow);
}

function addMetaChip(container, label, value) {
  const sp = document.createElement("span");
  sp.className = "meta-chip";
  sp.append(`${label}: `);
  const st = document.createElement("strong");
  st.textContent = value;
  sp.append(st);
  container.append(sp);
}

function renderDetails() {
  const d = state.data;
  const titleEl = $("details-title");
  const chips = $("details-chips");
  const acts = $("details-actions");
  chips.replaceChildren();
  acts.replaceChildren();

  if (!d?.project_path) {
    titleEl.textContent = "Selecione um projeto .kdenlive acima";
    return;
  }

  const sel = state.selected;
  const range = normalizedRange();

  if (!sel) {
    titleEl.textContent = d.project_name || d.project_path;
    addMetaChip(chips, "Arquivo", d.project_path);
    addMetaChip(chips, "Agulha", fmtTc(state.playheadS));
  } else if (sel.kind === "clip") {
    const c = sel.clip;
    titleEl.textContent = `${sel.trackName} · #${c.index} · ${c.clipname || c.producer}`;
    addMetaChip(chips, "Timeline", `${fmtTc(c.start_s)} – ${fmtTc(c.end_s)}`);
    addMetaChip(chips, "Duração", `${c.duration_s}s`);
    addMetaChip(chips, "Frames", `${c.in}–${c.out}`);
    addMetaChip(chips, "Filtros", c.filters?.length ? c.filters.join(", ") : "nenhum");
    if (c.ec_tier) addMetaChip(chips, "EffectCraft", c.ec_tier);

    const markClipBtn = document.createElement("button");
    markClipBtn.className = "sm";
    markClipBtn.textContent = "Marcar In/Out do clipe";
    markClipBtn.onclick = () => {
      state.rangeInS = c.start_s;
      state.rangeOutS = c.end_s;
      renderAll();
    };
    acts.append(markClipBtn);

    const delKey = `${sel.trackId}:${c.index}`;
    const confirming = state.confirmDeleteKey === delKey;
    const delBtn = document.createElement("button");
    delBtn.className = "sm danger";
    delBtn.textContent = confirming ? "Confirmar exclusão?" : "Excluir clipe";
    delBtn.onclick = () => {
      if (!confirming) {
        state.confirmDeleteKey = delKey;
        if (state.confirmDeleteTimer) clearTimeout(state.confirmDeleteTimer);
        state.confirmDeleteTimer = setTimeout(() => {
          state.confirmDeleteKey = null;
          renderDetails();
        }, 3500);
        renderDetails();
      } else {
        state.confirmDeleteKey = null;
        runQuickAction("remove_clip", { track: sel.trackName, entry_index: c.index, ripple: true });
      }
    };
    acts.append(delBtn);
  } else if (sel.kind === "track") {
    const t = sel.track;
    titleEl.textContent = `Faixa ${sel.trackName} (${t.is_audio ? "Áudio" : "Vídeo"})`;
    addMetaChip(chips, "Clipes", String(t.clip_count ?? 0));
    addMetaChip(chips, "Filtros", (t.track_filters || []).join(", ") || "nenhum");
    if (t.muted) addMetaChip(chips, "Estado", "Mutada");
    if (t.hidden) addMetaChip(chips, "Visibilidade", "Oculta");

    const gapBtn = document.createElement("button");
    gapBtn.className = "sm";
    gapBtn.textContent = "Fechar lacunas";
    gapBtn.onclick = () => runQuickAction("close_gaps", { track: sel.trackName });
    acts.append(gapBtn);
  } else if (sel.kind === "marker") {
    titleEl.textContent = `Marcador @ ${fmtTc(sel.marker.time_s)}`;
    addMetaChip(chips, "Frame", String(sel.marker.pos));
    addMetaChip(chips, "Título", sel.marker.comment || "-");
  }

  if (range) {
    addMetaChip(chips, "Trecho In/Out", `${fmtTc(range.start)} – ${fmtTc(range.end)}`);
  }

  if (state.caps?.updateModelContext) {
    const ctxBtn = document.createElement("button");
    ctxBtn.className = "sm primary";
    ctxBtn.textContent = range ? "Anexar trecho ao chat" : "Anexar seleção ao chat";
    ctxBtn.onclick = attachSelectionToChat;
    acts.append(ctxBtn);
  }
  if (state.caps?.message) {
    const warnCount = (d.validation?.errors?.length || 0) + (d.validation?.warnings?.length || 0);
    const msgBtn = document.createElement("button");
    msgBtn.className = "sm";
    msgBtn.textContent = warnCount > 0 ? `Corrigir ${warnCount} aviso(s) no chat` : "Pedir ajuste ao agente";
    msgBtn.onclick = () => {
      const prompt = warnCount > 0
        ? `Revise e corrija os ${warnCount} erro(s)/aviso(s) encontrados no projeto ${d.project_path}.`
        : range
          ? `No projeto ${d.project_path}, revise o trecho entre ${fmtTc(range.start)} e ${fmtTc(range.end)} e sugira ajustes.`
          : `Analise a timeline de ${d.project_path} em torno de ${fmtTc(state.playheadS)} e sugira melhorias.`;
      sendAgentPrompt(prompt);
    };
    acts.append(msgBtn);
  }
}

function renderValidation() {
  const d = state.data;
  const sum = $("val-summary");
  const list = $("val-list");
  list.replaceChildren();
  if (!d?.validation) {
    sum.textContent = "Validação indisponível";
    return;
  }
  const errs = d.validation.errors || [];
  const warns = d.validation.warnings || [];
  const drafts = d.motion_draft_count || 0;
  sum.textContent = `Validação: ${errs.length} erro(s) · ${warns.length} aviso(s) · ${drafts} draft(s) EffectCraft`;
  for (const e of errs) {
    const li = document.createElement("li");
    li.style.color = "var(--danger)";
    li.textContent = `[ERRO] ${typeof e === "string" ? e : JSON.stringify(e)}`;
    list.append(li);
  }
  for (const w of warns) {
    const li = document.createElement("li");
    li.style.color = "var(--amber)";
    li.textContent = `[AVISO] ${typeof w === "string" ? w : JSON.stringify(w)}`;
    list.append(li);
  }
  if (!errs.length && !warns.length && !drafts) {
    const li = document.createElement("li");
    li.style.color = "var(--green)";
    li.textContent = "Projeto validado sem erros estruturais nem drafts pendentes.";
    list.append(li);
  }
}

function renderAll() {
  const d = state.data;
  const sel = $("proj-select");
  sel.replaceChildren();
  const projs = state.projects.length ? state.projects : (d?.project_path ? [{ path: d.project_path, name: d.project_name || d.project_path }] : []);
  if (!projs.length) {
    const opt = document.createElement("option");
    opt.value = "";
    opt.textContent = "Nenhum .kdenlive encontrado";
    sel.append(opt);
  } else {
    for (const p of projs) {
      const opt = document.createElement("option");
      opt.value = p.path;
      opt.textContent = p.name || p.path;
      if (d?.project_path && p.path === d.project_path) opt.selected = true;
      sel.append(opt);
    }
  }

  const hasProj = Boolean(d?.project_path);
  $("workspace").hidden = !hasProj;
  $("empty-state").hidden = hasProj;

  $("btn-reload").disabled = !hasProj || state.busy;
  $("btn-undo").disabled = !hasProj || state.busy || !(d?.undo_count > 0);
  $("btn-undo").textContent = `Undo (${d?.undo_count ?? 0})`;
  $("btn-redo").disabled = !hasProj || state.busy || !(d?.redo_count > 0);
  $("btn-redo").textContent = `Redo (${d?.redo_count ?? 0})`;
  $("btn-open-gui").disabled = !hasProj || state.busy;

  const drafts = d?.motion_draft_count || 0;
  const promBtn = $("btn-promote");
  promBtn.hidden = drafts === 0;
  promBtn.disabled = state.busy;
  promBtn.textContent = `Promover ${drafts} Draft(s) → Master`;

  const pills = $("stats-pills");
  pills.replaceChildren();
  if (hasProj) {
    const addPill = (text, cls = "") => {
      const sp = document.createElement("span");
      sp.className = "pill" + (cls ? ` ${cls}` : "");
      sp.textContent = text;
      pills.append(sp);
    };
    const prof = d.profile || {};
    if (prof.width && prof.height) addPill(`${prof.width}×${prof.height}`);
    if (d.fps) addPill(`${Number(d.fps).toFixed(2).replace(/\.00$/, "")} fps`);
    addPill(fmtTc(d.total_duration_s));
    addPill(`${(d.tracks || []).length} faixas`);
    if (d.kdenlive_lock_detected) addPill("GUI Lock", "warn");
    if (d.validation?.valid) addPill("Válido", "ok");
    else if (d.validation) addPill("Com erros", "err");
  }

  renderToast();
  if (hasProj) {
    renderMonitor();
    renderTimeline();
    renderDetails();
    renderValidation();
    updatePlayheadPosition();
  }
}

function stepPlayhead(deltaS) {
  if (!state.data?.project_path) return;
  scrubTo(state.playheadS + deltaS, false);
}

function wireDom() {
  $("toast-close").onclick = () => {
    state.toast = null;
    renderToast();
  };
  $("proj-select").onchange = (e) => {
    const path = e.target.value;
    if (path) runQuickAction("reload", { project_path: path });
  };
  $("btn-reload").onclick = () => runQuickAction("reload");
  $("btn-undo").onclick = () => runQuickAction("undo");
  $("btn-redo").onclick = () => runQuickAction("redo");
  $("btn-promote").onclick = () => runQuickAction("promote_drafts");
  $("btn-open-gui").onclick = () => runQuickAction("open_in_kdenlive");
  $("toggle-monitor").onclick = () => {
    state.monitorOpen = !state.monitorOpen;
    renderMonitor();
  };
  $("btn-render-frame").onclick = () => scrubTo(state.playheadS, true);

  ["normal", "compare_raw", "scopes"].forEach((m) => {
    $(`mode-${m}`).onclick = () => {
      state.previewMode = m;
      renderMonitor();
      if (state.data?.project_path) scrubTo(state.playheadS, true);
    };
  });

  $("split-slider").oninput = (e) => {
    state.splitPos = Number(e.target.value) || 0.5;
    $("split-val").textContent = `${Math.round(state.splitPos * 100)}%`;
  };
  $("split-slider").onchange = () => {
    if (state.previewMode === "compare_raw" && state.data?.project_path) {
      scrubTo(state.playheadS, true);
    }
  };

  $("btn-start").onclick = () => scrubTo(0, false);
  $("btn-back-1s").onclick = () => stepPlayhead(-1);
  $("btn-back-1f").onclick = () => stepPlayhead(-(1 / (Number(state.data?.fps) || 30)));
  $("btn-fwd-1f").onclick = () => stepPlayhead(1 / (Number(state.data?.fps) || 30));
  $("btn-fwd-1s").onclick = () => stepPlayhead(1);
  $("btn-end").onclick = () => scrubTo(Math.max(0, (Number(state.data?.total_duration_s) || 0) - 0.04), false);

  $("btn-mark-in").onclick = () => {
    state.rangeInS = state.playheadS;
    if (state.rangeOutS != null && state.rangeOutS < state.rangeInS) state.rangeOutS = null;
    renderAll();
  };
  $("btn-mark-out").onclick = () => {
    state.rangeOutS = state.playheadS;
    if (state.rangeInS == null) state.rangeInS = 0;
    renderAll();
  };
  $("btn-clear-range").onclick = () => {
    state.rangeInS = null;
    state.rangeOutS = null;
    renderAll();
  };

  $("zoom").oninput = (e) => {
    state.zoom = Number(e.target.value) || 1;
    $("zoom-val").textContent = `${state.zoom}x`;
    renderTimeline();
  };
  $("btn-fit").onclick = () => {
    state.zoom = 1;
    $("zoom").value = "1";
    $("zoom-val").textContent = "1x";
    renderTimeline();
  };

  $("btn-refresh-list").onclick = async () => {
    try {
      const res = await callTool("kdenlive_ui_list_projects", {});
      if (res?.projects) {
        state.projects = res.projects;
        if (res.projects.length && !state.data?.project_path) {
          await runQuickAction("reload", { project_path: res.projects[0].path });
        } else {
          renderAll();
        }
      }
    } catch (err) {
      setToast(err.message, true);
    }
  };

  window.addEventListener("keydown", (e) => {
    if (!state.data?.project_path) return;
    if (["INPUT", "SELECT", "TEXTAREA"].includes(document.activeElement?.tagName)) return;
    const fps = Number(state.data.fps) || 30;
    if (e.key === "ArrowLeft") {
      e.preventDefault();
      stepPlayhead(e.shiftKey ? -1 : -(1 / fps));
    } else if (e.key === "ArrowRight") {
      e.preventDefault();
      stepPlayhead(e.shiftKey ? 1 : 1 / fps);
    } else if (e.key === "Home") {
      e.preventDefault();
      scrubTo(0, false);
    } else if (e.key === "End") {
      e.preventDefault();
      scrubTo(Math.max(0, (Number(state.data.total_duration_s) || 0) - 0.04), false);
    } else if (e.key === "i" || e.key === "I" || e.key === "[") {
      state.rangeInS = state.playheadS;
      renderAll();
    } else if (e.key === "o" || e.key === "O" || e.key === "]") {
      state.rangeOutS = state.playheadS;
      if (state.rangeInS == null) state.rangeInS = 0;
      renderAll();
    } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "z") {
      e.preventDefault();
      if (e.shiftKey) {
        if (state.data.redo_count > 0) runQuickAction("redo");
      } else if (state.data.undo_count > 0) {
        runQuickAction("undo");
      }
    }
  });
}

function applyHostCtx(ctx) {
  if (!ctx) return;
  if (ctx.theme) applyDocumentTheme(ctx.theme);
  if (ctx.styles?.variables) applyHostStyleVariables(ctx.styles.variables);
  if (ctx.styles?.css?.fonts) applyHostFonts(ctx.styles.css.fonts);
}

// Register handlers BEFORE connect() so no host notification is missed.
app.ontoolinput = ({ arguments: args }) => {
  if (args?.project_path) {
    setToast(`Carregando ${args.project_path}...`);
  }
};

app.ontoolresult = (result) => {
  const payload = extractPayload(result);
  if (payload) {
    state.toast = null;
    applyData(payload);
  }
};

app.ontoolcancelled = () => {
  setToast("Operação cancelada.", true);
};

app.onhostcontextchanged = (ctx) => {
  applyHostCtx(ctx);
};

// Optional preview hook for local visual QA without host
window.__KDENLIVE_DEMO_LOAD__ = (payload, caps = { updateModelContext: true, message: true }) => {
  state.caps = caps;
  applyData(payload);
};

wireDom();

(async () => {
  try {
    await app.connect();
    state.caps = app.getHostCapabilities() || {};
    applyHostCtx(app.getHostContext());
    renderAll();
  } catch (err) {
    setToast(`Modo preview local (fora de host MCP App).`, false);
  }
})();
