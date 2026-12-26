import { parseProject } from "./parse.js";

const $ = id => document.getElementById(id);
const create = (parent, tag, cls, text = "") => {
  const el = document.createElement(tag);
  el.className = cls;
  el.textContent = text;
  parent.append(el);
  return el;
};
let project, current, request = 0;

function draw() {
  if (!project) return;
  const {tracks, markers, transitions, duration, fps} = project;
  const timeline = $("timeline");
  const pct = frames => 100 * frames / duration + "%";
  const time = frame => (frame / fps).toFixed(2) + "s";
  timeline.replaceChildren();
  const zoom = Number($("zoom").value);
  timeline.style.minWidth = "510px";
  timeline.style.width = zoom === 1 ? "100%" : Math.max($("frame").clientWidth, 510) * zoom + "px";
  function lane(label, kind, trackFilters = []) {
    const row = create(timeline, "div", "row");
    const head = create(row, "strong", trackFilters.length ? "has-fx" : "", label);
    head.title = trackFilters.length ? label + " · Track filters (" + trackFilters.length + "): " + trackFilters.join(", ") : label;
    if (trackFilters.length) {
      create(head, "em", "fx-pill", trackFilters.length + " fx");
      head.tabIndex = 0;
      const showTrack = () => {
        timeline.querySelector(".selected")?.classList.remove("selected");
        head.classList.add("selected");
        current = null;
        $("details").textContent = [
          "Track " + label + " (" + kind + ")",
          "Track filters (" + trackFilters.length + "):",
          ...trackFilters.map(f => "  • " + f)
        ].join("\n");
      };
      head.onclick = showTrack;
      head.onkeydown = e => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); showTrack(); } };
    }
    return create(row, "div", "lane " + kind);
  }
  const ruler = lane("TIME", "ruler");
  const rulerWidth = Math.max(ruler.clientWidth, 1);
  const interval = Math.max(1, Math.ceil(88 * duration / rulerWidth));
  timeline.style.setProperty("--grid", pct(interval));
  for (let i = 0; i < duration; i += interval) {
    if (i > 0 && (1 - i / duration) * rulerWidth < 54) continue;
    create(ruler, "span", "tick", time(i)).style.left = pct(i);
  }
  function plot(label, kind, items, trackFilters = []) {
    const row = lane(label, kind, trackFilters);
    for (const item of items) {
      const {start, end, quality, filters} = item;
      const button = create(row, "button", "item", item.label);
      if (quality) {
        button.classList.add("motion");
        if (quality === "draft") button.classList.add("draft");
        create(button, "small", "", "EC · " + quality + (filters?.length ? " · " + filters.length + " fx" : ""));
      } else if (filters?.length) {
        create(button, "small", "", filters.length + " fx");
      }
      button.style.left = pct(start);
      if (end != null) button.style.width = pct(end - start);
      const range = end == null ? time(start) + " · frame " + start
        : time(start) + " – " + time(end) + " · frames " + start + "–" + (end - 1);
      button.title = [item.label, quality && "EffectCraft " + quality, range, item.info].filter(Boolean).join("\n");
      if (current === item) button.classList.add("selected");
      button.onclick = () => {
        timeline.querySelector(".selected")?.classList.remove("selected");
        button.classList.add("selected");
        current = item;
        $("details").textContent = button.title;
      };
    }
  }
  plot("Markers", "marker", markers);
  for (const track of tracks.filter(t => !t.audio).reverse()) plot(track.name, "video", track.items, track.filters);
  plot("Transitions", "transition", transitions);
  for (const track of tracks.filter(t => t.audio)) plot(track.name, "audio", track.items, track.filters);
}

async function openProject(file) {
  const token = ++request;
  $("error").textContent = "";
  try {
    if (file?.size > 50 * 1024 * 1024) throw Error("Please select XML smaller than 50 MB.");
    const text = file ? await file.text() : await fetch("./sample.kdenlive").then(r => {
      if (!r.ok) throw Error("Unable to load sample.");
      return r.text();
    });
    if (token !== request) return;
    project = parseProject(text);
    const {tracks, markers, transitions, duration, fps, width, height, warnings} = project;
    current = null;
    $("name").textContent = file?.name || "Alpine Light · sample.kdenlive";
    const count = tracks.reduce((n, t) => n + t.items.length, 0);
    const filterCount = tracks.reduce((n, t) => n + (t.filters?.length || 0) + t.items.reduce((m, c) => m + (c.filters?.length || 0), 0), 0);
    const total = (n, label) => n + " " + label + (n === 1 ? "" : "s");
    $("stats").textContent = [
      width && height ? width + "×" + height : "",
      (duration / fps).toFixed(2) + "s", +fps.toFixed(3) + " fps", total(tracks.length, "track"),
      total(count, "clip"), filterCount ? total(filterCount, "filter") : "",
      total(transitions.length, "transition"), total(markers.length, "marker")
    ].filter(Boolean).join("  ·  ");
    $("details").textContent = "Select a clip, track with fx, marker or transition for timing, filters and source details.";
    $("validation").textContent = warnings.length ? "Validation warnings (" + warnings.length + ")" : "No structural warnings";
    $("warnings").replaceChildren();
    for (const msg of warnings) create($("warnings"), "li", "", msg);
    $("workspace").hidden = false;
    fit();
  } catch (err) {
    if (token === request) $("error").textContent = "Could not load project. " + err.message;
  }
}

function fit() {
  $("zoom").value = 1;
  $("frame").scrollLeft = 0;
  draw();
}
$("fit").onclick = fit;
$("zoom").oninput = draw;
$("example").onclick = () => openProject();
$("open").onclick = () => $("file").click();
$("file").onchange = event => {
  const file = event.target.files[0];
  if (file) openProject(file);
  event.target.value = "";
};
window.addEventListener("resize", draw);
window.addEventListener("dragover", event => {
  event.preventDefault();
  $("drop").classList.add("active");
});
window.addEventListener("dragleave", event => {
  if (!event.relatedTarget) $("drop").classList.remove("active");
});
window.addEventListener("drop", event => {
  event.preventDefault();
  $("drop").classList.remove("active");
  const file = event.dataTransfer.files[0];
  if (file) openProject(file);
});
