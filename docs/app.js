'use strict';
const $ = selector => document.querySelector(selector);
const human = id => id.replaceAll('_', ' ').replace(/\b\w/g, ch => ch.toUpperCase());
const list = value => [value ?? []].flat();
const repoData = './data/catalog.json';

function domain(name) {
  if (/craft_suite|soundcraft|thumbnail|vector|2d_animation|photo_sequence|deck/.test(name)) return 'CraftSuite';
  if (/vfx_|roto|aep|lottie|motion|effectcraft|stinger/.test(name)) return 'Motion / VFX';
  if (/suggest_broll|library|libraries|stage_asset|fetch_asset|credits/.test(name)) return 'Libraries';
  if (/audio|silence|sfx|beat|voice|transcribe|multicam/.test(name)) return 'Audio';
  if (/render|export|filmstrip|lossless|scopes/.test(name)) return 'Output';
  if (/detect_highlights|media|probe|proxy|scene|stabilize|archive|relink|interchange/.test(name)) return 'Media';
  if (/color_grade|censor|reframe|effect|filter|lut|overlay|key|fade|transform|burns/.test(name)) return 'Effects';
  if (/open_timeline_ui|edit_by_transcript|clip|gap|track|marker|transition|title|subtitle|speed|freeze|sequence/.test(name)) return 'Timeline';
  return 'Project';
}

function catalog({tools, templates, presets, assets}) {
  const groups = {
    'MCP tools': tools.map(t => {
      const name = t.name.replace(/^kdenlive_/, '');
      return {
        id:t.name, title:human(name), category:domain(name), info:t.name,
        description:t.description,
        meta:'Required: ' + (list(t.required).join(', ') || 'none') +
          '\nAll arguments: ' + (list(t.params).join(', ') || 'none')
      };
    }),
    EffectCraft: templates.map(t => ({
      ...t, title:human(t.id), category:'Motion / ' + human(t.category),
      info:t.aspect_ratios.join(', ') + ' · ' + t.default_duration_s + 's · ' + t.fps + ' fps',
      meta:t.file + '\nEditable layers: ' + t.editable_layers.join(', ')
    })),
    Presets: Object.entries(presets).map(([id,p]) => ({
      id, title:human(id), category:p.category, description:p.description,
      info:p.filters.map(f => f.mlt_service.split('.').pop()).join(' → '),
      meta:JSON.stringify(p.filters,null,2)
    })),
    Assets: assets.map(a => ({
      ...a,title:human(a.id),info:a.file,
      meta:'assets/' + a.category + '/' + a.file
    }))
  };
  let active = 'MCP tools', limit = 12;
  const tabs = $('#tabs');
  for (const [name, items] of Object.entries(groups)) {
    const tab = document.createElement('button');
    tab.textContent = name;
    const count = document.createElement('span');
    count.textContent = items.length;
    tab.append(count);
    tab.onclick = () => {
      active = name;
      limit = 12;
      $('#search').value = '';
      render();
    };
    tabs.append(tab);
  }
  function render() {
    for (const [i, tab] of [...tabs.children].entries()) {
      tab.setAttribute('aria-pressed', Object.keys(groups)[i] === active);
    }
    const words = $('#search').value.trim().toLowerCase().split(/\s+/);
    const results = groups[active].filter(item => {
      const haystack = Object.values(item).join(' ').toLowerCase();
      return words.every(word => haystack.includes(word));
    });
    $('#search').placeholder = 'Search ' + active + '…';
    $('#summary').textContent = results.length ?
      Math.min(limit,results.length) + ' of ' + results.length + ' · ' + active :
      'No matches in ' + active + '. Try a different query or category.';
    $('#grid').replaceChildren(...results.slice(0, limit).map(item => {
      const card = document.createElement('button');
      card.className = 'card';
      card.innerHTML = '<span class="tag"></span><strong></strong><small></small>';
      card.children[0].textContent = item.category;
      card.children[1].textContent = item.title;
      card.children[2].textContent = item.info;
      card.onclick = () => {
        $('#title').textContent = item.title;
        $('#kind').textContent = active + ' / ' + item.category;
        $('#detail').textContent = item.description || '';
        $('#metadata').textContent = item.meta;
        $('#notice').textContent = '';
        $('#copyId').onclick = () => copy(item.id, $('#notice'));
        $('dialog').showModal();
      };
      return card;
    }));
    $('#more').hidden = results.length <= limit;
  }
  $('#more').onclick = () => { limit += 12; render(); };
  $('#search').oninput = () => { limit = 12; render(); };
  $('#close').onclick = () => $('dialog').close();
  render();
}
fetch(repoData).then(response => response.json()).then(catalog).catch(() => {
  $('#summary').textContent = 'Catalog unavailable. Open this page over HTTP or see the full tool reference.';
});

async function copy(value, feedback) {
  try {
    await navigator.clipboard.writeText(value);
    feedback.textContent = 'Copied!';
  } catch {
    feedback.textContent = 'Copy manually: ' + value;
  }
}
function configure() {
  const command = $('#path').value.trim() || 'kdenlive-mcp';
  const client = $('#client').value;
  const settings = client === 'VS Code' ? {servers:{kdenlive:{type:'stdio',command,args:[]}}} :
    {mcpServers:{kdenlive:{command,args:[]}}};
  $('#config').textContent = client === 'Codex CLI' ?
    '[mcp_servers.kdenlive]\ncommand = ' + JSON.stringify(command) + '\nargs = []' :
    JSON.stringify(settings,null,2);
  $('#feedback').textContent = '';
}
$('#path').oninput = $('#client').onchange = configure;
$('#copy').onclick = () => copy($('#config').textContent, $('#feedback'));
configure();

// Self-contained, silent 10-second illustration. No media or remote fonts required.
function preview() {
  const ctx = $('canvas').getContext('2d');
  const sky = ctx.createLinearGradient(0,0,0,480);
  ['#343063','#92578c','#ff9678','#ffde99','#846699','#151c35'].forEach((c,i)=>sky.addColorStop(i/5,c));
  let seed = 123;
  const random = () => (seed = seed * 16807 % 2147483647) / 2147483647;
  const peaks = ['#bc6575','#864668','#4c345d','#282143','#12152b'].map((color,i) => {
    const ridge = new Path2D();
    ridge.moveTo(-100,480);
    let noise = 0;
    for(let x=-100;x<1200;x+=3){
      noise = noise*.9 + (random()-.5)*11;
      const y = 215 + i*48 + Math.sin(x/59+i)*20 + Math.sin(x/21)*5 + noise -
        Math.abs(x-635)*(.15+i*.05);
      ridge.lineTo(x,y);
    }
    ridge.lineTo(1200,480);
    return {color,ridge};
  });
  function draw(t) {
    ctx.fillStyle = sky;
    ctx.fillRect(0,0,1000,480);
    ctx.fillStyle = '#fff4c1';
    ctx.beginPath();
    ctx.arc(640,139+t*4,68,0,Math.PI*2);
    ctx.fill();
    peaks.forEach(({color,ridge},i)=>{
      ctx.save();
      ctx.translate(-t*i*2,0);
      ctx.fillStyle = color;
      ctx.fill(ridge);
      ctx.restore();
      if (i === 2) {
        ctx.fillStyle = sky;
        ctx.fillRect(0,300,1000,180);
        for (let j=0;j<90;j++) {
          ctx.fillStyle = '#ffd9a575';
          ctx.fillRect(635 + Math.sin(j*8+t)*j*.9,300+j*2,8+j%35,1);
        }
      }
    });
    $('.lower').style.opacity = Math.max(0,Math.min(1,(t-1)*3,(5.5-t)*3));
    $('.head').style.left = t*10+'%';
    const pad = n => String(Math.floor(n)).padStart(2,'0');
    $('#time').value = '00:00:' + pad(t) + ':' + pad(t%1*30);
  }
  let t = 2, playing = false, start;
  function toggle(){
    playing = !playing;
    $('#play').textContent = playing ? 'Ⅱ' : '▶';
    $('#play').setAttribute('aria-label',playing ? 'Pause preview' : 'Play preview');
    if (playing) {
      if (t>=10) t=0;
      start = performance.now() - t*1000;
      requestAnimationFrame(frame);
    }
  }
  function frame(now){
    if(!playing) return;
    t = Math.min(10,(now-start)/1000);
    draw(t);
    if(t>=10) toggle();
    else requestAnimationFrame(frame);
  }
  $('#play').onclick = toggle;
  draw(t);
}
preview();
