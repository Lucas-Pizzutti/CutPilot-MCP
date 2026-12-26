const children = (el, tag) => Array.from(el?.children || []).filter(x => x.localName === tag);
const prop = (el, key) => children(el, "property").find(x => x.getAttribute("name") === key)?.textContent.trim();
const attr = (el, key) => el?.getAttribute(key);
const basename = path => (path ? String(path).split(/[\\/]/).pop() : "");

function summarizeFilters(el) {
  return children(el, "filter")
    .filter(f => prop(f, "internal_added") !== "237")
    .map(f => {
      const service = prop(f, "mlt_service") || f.id || "filter";
      const extras = [];
      for (const key of ["level", "av.f", "av.g", "resource", "rect", "file", "filename"]) {
        const val = prop(f, key);
        if (val) extras.push(key + "=" + (key === "resource" || key === "file" || key === "filename" ? basename(val) : val));
      }
      return extras.length ? service + " (" + extras.slice(0, 2).join(", ") + ")" : service;
    });
}

export function parseProject(xml) {
  if (/<!DOCTYPE/i.test(xml)) throw Error("Unsupported XML document type.");
  const doc = new DOMParser().parseFromString(xml, "application/xml");
  const root = doc.documentElement;
  if (root.localName !== "mlt" || doc.querySelector("parsererror")) throw Error("Expected a valid MLT XML project.");
  const warnings = new Set();
  const warn = msg => warnings.add(msg);
  const profile = doc.querySelector("profile");
  const width = Number(attr(profile, "width")) || 0;
  const height = Number(attr(profile, "height")) || 0;
  const profileName = attr(profile, "description") || "";
  let fps = Number(attr(profile, "frame_rate_num")) / Number(attr(profile, "frame_rate_den"));
  if (!(fps > 0 && fps <= 1000)) {
    fps = 25;
    warn("Missing or invalid frame rate. Using 25 fps.");
  }
  function frames(value, fallback = 0) {
    if (value == null || value === "") return fallback;
    const str = String(value).trim().replace(",", ".");
    const clock = str.match(/^(\d+):(\d+):(\d+)(?:([.:;])(\d+))?$/);
    if (clock) {
      const [, h, m, s, sep, sub] = clock;
      const seconds = h * 3600 + m * 60 + Number(s);
      return Math.round(seconds * fps + (sep === "." ? Number("0." + sub) * fps : Number(sub || 0)));
    }
    if (/^\d+$/.test(str) && Number.isSafeInteger(+str)) return +str;
    warn("Invalid time value: " + str.slice(0, 60));
    return fallback;
  }
  function json(el, key) {
    const raw = prop(el, key);
    if (!raw) return null;
    try { return JSON.parse(raw); }
    catch { warn("Invalid JSON in " + key + " on " + el.id); return null; }
  }
  const nodes = new Map();
  for (const el of root.children) {
    if (!el.id) continue;
    if (nodes.has(el.id)) warn("Duplicate ID: " + el.id);
    nodes.set(el.id, el);
  }
  const tractors = children(root, "tractor");
  const named = nodes.get(attr(root, "producer"));
  const main = tractors.find(t => prop(t, "kdenlive:projectTractor") === "1")
    || (named?.localName === "tractor" && named) || tractors.find(t => t.id === "main_tractor") || tractors.at(-1);
  const tracks = [], transitions = [], markers = [];
  let duration = 1;
  let draftMotionCount = 0;
  const visited = new Set();
  function visit(el, name, audio, hidden) {
    if (!el) return;
    if (visited.has(el)) { warn("Repeated or cyclic track: " + el.id); return; }
    visited.add(el);
    audio ||= prop(el, "kdenlive:audio_track") === "1";
    name ||= prop(el, "kdenlive:track_name");
    if (el.localName === "tractor") {
      for (const [index, track] of children(el, "track").entries()) {
        const id = attr(track, "producer");
        if (id === "black_track") continue;
        const child = nodes.get(id);
        if (!child) warn("Missing track: " + id);
        else if (["tractor","playlist"].includes(child.localName)) {
          visit(child, name, audio || attr(track, "hide") === "video", index > 0 && child.localName === "playlist" && el !== main);
        }
      }
      for (const tr of children(el, "transition")) {
        if (prop(tr, "internal_added") === "237" || prop(tr, "always_active") === "1") continue;
        const start = frames(attr(tr, "in"));
        const end = frames(attr(tr, "out"), duration - 1) + 1;
        if (end <= start) { warn("Invalid transition range: " + tr.id); continue; }
        const label = prop(tr, "mlt_service") || tr.id || "Transition";
        const luma = basename(prop(tr, "resource"));
        const infoParts = [el.id + " · tracks " + (prop(tr,"a_track") ?? "?") + " → " + (prop(tr,"b_track") ?? "?")];
        if (luma) infoParts.push("Mask: " + luma);
        transitions.push({start, end, label, info: infoParts.join("\n")});
        duration = Math.max(duration, end);
      }
      return;
    }
    let cursor = 0;
    const items = [];
    const trackFilters = summarizeFilters(el);
    for (const entry of el.children) {
      if (entry.localName === "blank") { cursor += frames(attr(entry, "length")); continue; }
      if (entry.localName !== "entry") continue;
      const id = attr(entry, "producer");
      const src = nodes.get(id);
      if (!src) warn("Missing producer: " + id);
      const from = frames(attr(entry, "in"));
      const out = frames(attr(entry, "out") ?? attr(src, "out"), frames(prop(src, "length")) - 1);
      if (out < from) warn("Invalid or missing clip range on " + id + ". Showing one frame.");
      const end = cursor + Math.max(1, out - from + 1);
      const opts = json(src, "kdenlive:ec_render_opts");
      const ecSource = json(src, "kdenlive:ec_source");
      const ecOverrides = json(src, "kdenlive:ec_overrides");
      const tier = prop(src, "kdenlive:ec_tier");
      const isMotion = Boolean(opts || tier || prop(src, "kdenlive:ec_id"));
      const quality = isMotion
        ? (tier === "draft" || opts?.quality === "draft" || ["half","third","quarter"].includes(opts?.resolution) ? "draft" : "best") : "";
      if (quality === "draft") draftMotionCount++;
      const filters = [...summarizeFilters(entry), ...summarizeFilters(src)];
      const resource = prop(src, "resource");
      const label = prop(src, "kdenlive:clipname") || basename(resource) || id || "Unknown";
      const lines = [
        [el.id, id, "Source frame " + from].filter(Boolean).join(" · "),
        resource && "Resource: " + resource,
        ecSource?.value && "Template: " + basename(ecSource.value) + (ecSource.type ? " (" + ecSource.type + ")" : ""),
        opts && "Render: " + [opts.quality, opts.resolution, opts.format, opts.prores_profile && "ProRes " + opts.prores_profile].filter(Boolean).join(" · "),
        ecOverrides && Object.values(ecOverrides).some(Boolean) && "Overrides: " + JSON.stringify(ecOverrides),
        filters.length && "Filters (" + filters.length + "): " + filters.join(", ")
      ].filter(Boolean);
      items.push({start: cursor, end, label, quality, filters, info: lines.join("\n")});
      cursor = end;
    }
    if (items.length || !hidden) tracks.push({name: name || el.id, audio, items, filters: trackFilters});
    duration = Math.max(duration, cursor);
  }
  if (main) visit(main);
  else {
    warn("No project tractor. Showing available playlists.");
    for (const el of children(root, "playlist")) if (el.id !== "main_bin") visit(el);
  }
  if (!tracks.length) warn("No timeline playlists found.");
  if (draftMotionCount > 0) {
    warn(draftMotionCount + " EffectCraft motion graphic" + (draftMotionCount === 1 ? "" : "s") + " still in draft quality — promote to best/full before final export.");
  }
  for (const el of [nodes.get("main_bin"), ...tractors]) {
    const guides = json(el, "kdenlive:docproperties.guides") || json(el, "kdenlive:sequenceproperties.guides");
    if (!Array.isArray(guides)) continue;
    for (const guide of guides) {
      if (guide?.pos == null) { warn("Guide without a position."); continue; }
      const start = frames(guide.pos);
      markers.push({start, label: guide.comment || "Guide", info: "Marker"});
      duration = Math.max(duration, start + 1);
    }
  }
  return {tracks, transitions, markers, duration, fps, width, height, profileName, warnings: [...warnings]};
}
