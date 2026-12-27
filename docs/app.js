'use strict';
const $ = selector => document.querySelector(selector);
const $$ = selector => [...document.querySelectorAll(selector)];
const human = id => id.replaceAll('_', ' ').replace(/\b\w/g, ch => ch.toUpperCase());
const list = value => [value ?? []].flat();
const repoData = './data/catalog.json';

const I18N = {
  en: {
    'brand.sub': 'for Kdenlive',
    'nav.how': 'How it works',
    'nav.features': 'Capabilities',
    'nav.requirements': 'Requirements',
    'nav.libraries': 'Libraries',
    'nav.catalog': 'Catalog',
    'nav.inspector': 'Inspector',
    'hero.badge': 'CutPilot · for Kdenlive',
    'hero.title': 'Edit Kdenlive timelines with<br><em>plain language.</em>',
    'hero.lead': 'CutPilot is an open-source native Rust MCP server and SEP-1865 Timeline Studio. Your AI assistant cuts clips, removes silences, transcribes speech, grades color and renders locally—while saving standard .kdenlive projects you can refine by hand anytime.',
    'hero.cta1': 'Connect your client <b>↓</b>',
    'hero.cta2': 'Explore 130 tools',
    'hero.cta3': 'Offline inspector ↗',
    'stat.tools': 'MCP tools',
    'stat.app': 'Timeline App',
    'stat.rust': 'Local stdio',
    'stat.local': '100% local',
    'shot.tab1': 'Timeline Studio (MCP App)',
    'shot.tab2': 'Offline Inspector',
    'shot.desc1': 'Native MCP App embedded in Antigravity, Claude, Cursor & VS Code — live melt scrubbing, before/after split & RGB scopes.',
    'shot.desc2': 'Zero-upload browser viewer for .kdenlive projects — inspect tracks, cuts, EffectCraft tiers and project validation offline.',
    'shot.link': 'Open browser inspector ↗',
    'how.eyebrow': 'Architecture',
    'how.title': 'How CutPilot works',
    'how.sub': "No proprietary cloud editor, no locked project files. Everything runs locally on your machine using Kdenlive's native MLT XML format.",
    'how.s1.t': 'Describe your edit',
    'how.s1.p': 'Ask your MCP client (Antigravity, Claude, Cursor, VS Code, Codex CLI) to inspect footage, remove pauses, add subtitles or assemble a vertical cut.',
    'how.s2.t': 'Rust engine runs locally',
    'how.s2.p': 'The native kdenlive-mcp binary analyzes media over stdio, executes atomic multi-step edits with automatic snapshots (undo/redo) and never touches your raw footage.',
    'how.s3.t': 'Real .kdenlive & melt',
    'how.s3.p': 'Projects are saved as standard Kdenlive 24/25/26 MLT XML. Previews, contact sheets, scopes and GPU exports render directly through local melt and ffmpeg.',
    'how.s4.t': 'Review & refine anywhere',
    'how.s4.p': 'Scrub frames right inside the embedded Timeline Studio MCP App, inspect in the browser, or open the exact project in Kdenlive Desktop to keep editing manually.',
    'how.promptLabel': 'Example prompt',
    'how.promptText': '"Probe interview.mp4 and create a matching project. Transcribe speech locally, remove pauses longer than 2s and filler words while keeping A/V synced, suggest B-roll from my local library on V2, add karaoke subtitles and render a contact sheet for review."',
    'feat.eyebrow': 'What it does',
    'feat.title': 'Built for real editing workflows',
    'feat.sub': '130 MCP tools, 8 resources (+ 3 templates), 10 prompts, 5 modular skills and a native SEP-1865 app—filterable via --profile to keep context lean.',
    'feat.f1.t': 'Timeline & Non-Destructive Safety',
    'feat.f1.p': 'Auto-match source resolution/FPS, frame-exact cuts, trims, splits, linked A/V tracks, nested sequences, atomic batch edits with dry-run & conflict guards, plus full snapshot undo/redo.',
    'feat.f2.t': 'Speech, Audio & Smart Cuts',
    'feat.f2.p': 'Local Whisper/Vosk STT, cut by transcript & filler words, highlight detection, silence auto-cut, multicam audio sync & VAD auto-switch, beat assembly, J/L-cuts, EBU R128 loudness & voice cleanup.',
    'feat.f3.t': 'Color, Subtitles & Social 9:16',
    'feat.f3.p': 'Color grading, LUTs, color match, RGB scopes, MLT spotlight/vignette masks, animated word-pop & bilingual ASS/SRT captions, subject-tracking smart reframe, speed ramps, Lottie & Brand Kits.',
    'feat.f4.t': 'Timeline Studio (Native MCP App)',
    'feat.f4.p': 'Interactive visual timeline embedded directly inside supported MCP hosts. Scrub exact melt frames, compare before/after splits, check RGB scopes and trigger quick actions with zero prompt tokens.',
    'feat.f5.t': 'GPU Export & Multi-Format Queue',
    'feat.f5.p': 'Auto-detects NVENC, QSV, AMF, VAAPI and VideoToolbox. Export lossless cuts or run a 1-call batch queue for 16:9 master, 9:16 Reels, 1:1 social, podcast audio, thumbnails, chapters & OTIO/EDL/FCPXML.',
    'feat.f6.t': 'Motion Graphics & CraftSuite',
    'feat.f6.p': '12 built-in EffectCraft templates with fast draft previews and 1-click promotion to ProRes 4444 master. Optional VFX round-trips (Roto, tracking, .aep) and ArtCraft/CraftSuite companion apps.',
    'req.eyebrow': 'Prerequisites',
    'req.title': 'What you need installed',
    'req.sub': 'Only Kdenlive and an MCP client are required. Advanced AI speech, motion rendering and stock providers are strictly optional.',
    'req.reqBadge': 'Required · Core workflow',
    'req.reqTitle': 'Everything needed to start',
    'req.r1': '<strong>Kdenlive</strong> (includes <code>melt</code>, <code>ffmpeg</code> and <code>ffprobe</code>). On Windows: <code>winget install KDE.Kdenlive</code>. Also available on Linux and macOS.',
    'req.r2': '<strong>CutPilot binary (<code>kdenlive-mcp</code>)</strong> from <a href="https://github.com/Lucas-Pizzutti/Kdenlive-MCP/releases" target="_blank" rel="noopener">GitHub Releases</a> (Windows, Linux x86_64, macOS arm64/x86_64) — keep <code>bin/</code> and <code>assets/</code> together.',
    'req.r3': '<strong>An MCP client</strong> such as Antigravity, Claude Desktop, Claude Code, Cursor, VS Code or Codex CLI.',
    'req.optBadge': 'Optional · Extra workflows',
    'req.optTitle': 'Add only what you use',
    'req.o1': '<strong>Local STT (Transcription):</strong> <code>whisper.cpp</code>, <code>faster-whisper</code>, <code>whisper</code> or <code>vosk</code> for speech-to-text, filler removal and karaoke captions.',
    'req.o2': '<strong>EffectCraft CLI (<code>EFFECTCRAFT_CLI</code>):</strong> Only required for rendering <code>.ecproj</code>/<code>.ectemplate</code> motion graphics and VFX round-trips.',
    'req.o3': '<strong>ArtCraft / CraftSuite apps:</strong> SoundCraft, PhotoCraft, FilmCraft, DesignCraft, VectorCraft, AniCraft and DeckCraft for companion studio renders.',
    'req.o4': '<strong>Stock API Keys (BYOK):</strong> <code>PEXELS_API_KEY</code>, <code>PIXABAY_API_KEY</code> or <code>FREESOUND_API_KEY</code> if you opt into Wave 2 stock providers.',
    'lib.eyebrow': 'Assets & Media',
    'lib.title': 'Libraries: local-first, opt-in online',
    'lib.sub': 'CutPilot organizes media in three clear tiers so your footage stays private and external providers only run when you explicitly enable them.',
    'lib.t1.tag': 'Tier 1 · Built-in',
    'lib.t1.t': 'Bundled offline assets',
    'lib.t1.p': 'Ships ready inside assets/ with zero setup or internet connection required:',
    'lib.t1.l1': '16 color, visual & audio effect presets',
    'lib.t1.l2': '6 cinema LUTs, 5 luma masks, 3 overlays & 5 SFX',
    'lib.t1.l3': '12 editable EffectCraft motion templates',
    'lib.t2.tag': 'Tier 2 · Personal',
    'lib.t2.t': 'Your local media libraries',
    'lib.t2.p': 'Register folders on your disk with kdenlive_add_library. CutPilot scans and indexes clips locally without copying or uploading anything:',
    'lib.t2.l1': 'Search footage, music, SFX, LUTs & fonts via kdenlive_search_library',
    'lib.t2.l2': 'Match transcript keywords to silent V2 B-roll via kdenlive_suggest_broll',
    'lib.t2.l3': 'Save reusable Brand Kits (fonts, colors, logos) locally',
    'lib.t3.tag': 'Tier 3 · Opt-in',
    'lib.t3.t': 'External stock providers',
    'lib.t3.p': 'Disabled by default. Enable only the providers you trust, with automatic attribution export via kdenlive_export_credits:',
    'lib.t3.l1': '<strong>Wave 1 (zero-auth):</strong> KDE Store, Poly Haven, ambientCG, Fontsource, Openverse, Noto Lottie',
    'lib.t3.l2': '<strong>Wave 2 (BYOK):</strong> Pexels, Pixabay &amp; Freesound via env vars',
    'lib.t3.l3': 'HTTPS allowlist, SSRF guard & file magic-byte validation',
    'lib.safeLabel': 'Privacy & safety by design:',
    'lib.safeText': 'CutPilot never overwrites original media, never phones home, and keeps external providers disabled until you opt in.',
    'cat.eyebrow': 'Interactive reference',
    'cat.title': 'Explore the full catalog',
    'cat.refLink': 'Full Markdown reference ↗',
    'cat.more': 'Show more',
    'cat.allDomains': 'All',
    'conn.eyebrow': 'Local stdio server',
    'conn.title': 'Connect your MCP client',
    'conn.lead': 'Download a release for Windows, Linux or macOS, keep <code>bin/</code> and <code>assets/</code> together, and paste the generated config into your client.',
    'conn.s1': 'Install <a href="https://kdenlive.org/download/" target="_blank" rel="noopener">Kdenlive</a> so <code>melt</code>, <code>ffmpeg</code> and <code>ffprobe</code> are available.',
    'conn.s2': 'Pick a <code>--profile</code> below: use <code>creator</code> for lean context tokens in daily editing, or <code>full</code> for all 130 tools.',
    'conn.s3': 'Restart your client and ask it to run <code>kdenlive_check_environment</code>.',
    'conn.guideLink': 'Read full setup guide (paths & CLI commands) ↗',
    'conn.clientLabel': 'MCP Client',
    'conn.profileLabel': 'Toolset profile',
    'conn.pathLabel': 'Executable path (or command on PATH)',
    'conn.copy': 'Copy config',
    'dlg.copyId': 'Copy ID',
    'foot.setup': 'Setup guide',
    'foot.tools': 'Tool reference',
    'foot.inspector': 'Offline inspector',
    'foot.top': 'Back to top ↑',
    'profile.creator': 'Recommended for everyday editing — core timeline, audio/voice, color/LUTs, subtitles, motion graphics & Timeline Studio UI.',
    'profile.full': 'Exposes all 130 MCP tools (default when --profile is omitted).',
    'profile.studio': 'Adds EffectCraft VFX round-trips, ArtCraft/CraftSuite, local libraries and Wave 4/5 AI workflows.',
    'profile.minimal': 'Smallest context footprint — core timeline editing, project inspection, preview and export only.',
    'copy.ok': 'Copied!',
    'copy.manual': 'Copy manually: ',
    'cat.showing': '{shown} of {total} · {tab}',
    'cat.empty': 'No matches in {tab}. Try another query or category.',
    'cat.searchPlaceholder': 'Search {tab}…',
    'cat.required': 'Required: ',
    'cat.allArgs': 'All arguments: ',
    'cat.none': 'none',
  },
  pt: {
    'brand.sub': 'para Kdenlive',
    'nav.how': 'Como funciona',
    'nav.features': 'Recursos',
    'nav.requirements': 'Requisitos',
    'nav.libraries': 'Bibliotecas',
    'nav.catalog': 'Catálogo',
    'nav.inspector': 'Inspetor',
    'hero.badge': 'CutPilot · para Kdenlive',
    'hero.title': 'Edite timelines do Kdenlive com<br><em>linguagem natural.</em>',
    'hero.lead': 'O CutPilot é um servidor MCP nativo em Rust + Timeline Studio SEP-1865 de código aberto. Sua IA corta clipes, remove silêncios, transcreve falas, faz cor e exporta localmente — salvando projetos .kdenlive reais para você continuar editando no Kdenlive quando quiser.',
    'hero.cta1': 'Conectar cliente MCP <b>↓</b>',
    'hero.cta2': 'Explorar 130 ferramentas',
    'hero.cta3': 'Inspetor offline ↗',
    'stat.tools': 'ferramentas MCP',
    'stat.app': 'App Timeline',
    'stat.rust': 'stdio local',
    'stat.local': '100% local',
    'shot.tab1': 'Timeline Studio (MCP App)',
    'shot.tab2': 'Inspetor Offline',
    'shot.desc1': 'MCP App nativo embutido no Antigravity, Claude, Cursor e VS Code — scrubbing ao vivo no melt, split Antes/Depois e Scopes RGB.',
    'shot.desc2': 'Visualizador offline no navegador para projetos .kdenlive — inspecione faixas, cortes, tiers EffectCraft e validação sem fazer upload.',
    'shot.link': 'Abrir inspetor no navegador ↗',
    'how.eyebrow': 'Arquitetura',
    'how.title': 'Como o CutPilot funciona',
    'how.sub': 'Sem editor preso na nuvem e sem formato proprietário. Tudo roda localmente na sua máquina usando o formato nativo MLT XML do Kdenlive.',
    'how.s1.t': 'Descreva a edição',
    'how.s1.p': 'Peça ao seu cliente MCP (Antigravity, Claude, Cursor, VS Code, Codex CLI) para analisar o vídeo, cortar pausas, legendar ou montar um corte vertical.',
    'how.s2.t': 'Motor Rust roda local',
    'how.s2.p': 'O binário nativo kdenlive-mcp analisa mídia via stdio, aplica edições atômicas com snapshots automáticos (undo/redo) e nunca sobrescreve seus arquivos originais.',
    'how.s3.t': '.kdenlive real e melt',
    'how.s3.p': 'Os projetos são salvos no padrão MLT XML do Kdenlive 24/25/26. Prévias, folhas de contato, scopes e exportações com GPU rodam via melt e ffmpeg locais.',
    'how.s4.t': 'Revise e refine onde quiser',
    'how.s4.p': 'Faça scrubbing de frames no Timeline Studio embutido no chat, abra o inspetor no navegador ou abra o projeto no Kdenlive Desktop para ajustar manualmente.',
    'how.promptLabel': 'Exemplo de prompt',
    'how.promptText': '"Analise entrevista.mp4 e crie um projeto com a mesma resolução e FPS. Transcreva localmente, remova pausas > 2s e vícios de linguagem mantendo A/V sincronizado, sugira B-roll da minha biblioteca local em V2, crie legendas estilo karaoke e gere uma folha de contato para revisão."',
    'feat.eyebrow': 'O que ele faz',
    'feat.title': 'Feito para fluxos reais de edição',
    'feat.sub': '130 ferramentas MCP, 8 resources (+ 3 templates), 10 prompts, 5 skills modulares e MCP App SEP-1865 — filtráveis com --profile para economizar contexto.',
    'feat.f1.t': 'Timeline e Segurança Não-Destrutiva',
    'feat.f1.p': 'Criação automática casando resolução/FPS, cortes exatos por frame, sincronia A/V, sequências aninhadas, edições em lote atômicas com dry-run/anti-conflito e undo/redo por snapshots.',
    'feat.f2.t': 'Fala, Áudio e Cortes Inteligentes',
    'feat.f2.p': 'STT local (Whisper/Vosk), corte por transcrição e filler words, detecção de destaques, auto-corte de silêncios, sync e auto-switch multicâmera, cortes na batida, J/L-cuts, loudness EBU R128 e tratamento de voz.',
    'feat.f3.t': 'Cor, Legendas e Vertical 9:16',
    'feat.f3.p': 'Color grading, LUTs, color match, scopes RGB, máscaras MLT (spotlight/vinheta), legendas ASS/SRT bilíngues com destaque por palavra, reenquadramento 9:16 com rastreamento, speed ramp, Lottie e Brand Kits.',
    'feat.f4.t': 'Timeline Studio (MCP App Nativo)',
    'feat.f4.p': 'Timeline visual interativa embutida nos clientes MCP compatíveis. Navegue frames reais no melt, compare Antes/Depois, confira Scopes RGB e execute ações rápidas sem gastar tokens do chat.',
    'feat.f5.t': 'Exportação GPU e Fila Multi-Formato',
    'feat.f5.p': 'Detecta automaticamente NVENC, QSV, AMF, VAAPI e VideoToolbox. Faz corte lossless ou exporta em lote (master 16:9, Reels 9:16, 1:1, áudio podcast, capas, capítulos e OTIO/EDL/FCPXML).',
    'feat.f6.t': 'Motion Graphics e CraftSuite',
    'feat.f6.p': '12 templates EffectCraft embutidos com prévia rápida (draft) e promoção em 1 clique para ProRes 4444 master. VFX opcionais (Roto, tracking, .aep) e integração com apps ArtCraft/CraftSuite.',
    'req.eyebrow': 'Pré-requisitos',
    'req.title': 'O que é necessário ter instalado',
    'req.sub': 'Apenas o Kdenlive e um cliente MCP são obrigatórios. Transcrição local, motion graphics e bancos online são 100% opcionais.',
    'req.reqBadge': 'Obrigatório · Uso principal',
    'req.reqTitle': 'Tudo que você precisa para começar',
    'req.r1': '<strong>Kdenlive</strong> (já inclui <code>melt</code>, <code>ffmpeg</code> e <code>ffprobe</code>). No Windows: <code>winget install KDE.Kdenlive</code>. Também disponível para Linux e macOS.',
    'req.r2': '<strong>Binário do CutPilot (<code>kdenlive-mcp</code>)</strong> nos <a href="https://github.com/Lucas-Pizzutti/Kdenlive-MCP/releases" target="_blank" rel="noopener">GitHub Releases</a> (Windows, Linux x86_64, macOS arm64/x86_64) — mantenha <code>bin/</code> e <code>assets/</code> juntos.',
    'req.r3': '<strong>Um cliente MCP</strong> como Antigravity, Claude Desktop, Claude Code, Cursor, VS Code ou Codex CLI.',
    'req.optBadge': 'Opcional · Fluxos extras',
    'req.optTitle': 'Instale apenas o que for usar',
    'req.o1': '<strong>STT Local (Transcrição):</strong> <code>whisper.cpp</code>, <code>faster-whisper</code>, <code>whisper</code> ou <code>vosk</code> para transcrever, remover vícios de fala e gerar legendas karaoke.',
    'req.o2': '<strong>EffectCraft CLI (<code>EFFECTCRAFT_CLI</code>):</strong> Necessário apenas se quiser renderizar motion graphics <code>.ecproj</code>/<code>.ectemplate</code> e VFX.',
    'req.o3': '<strong>Apps ArtCraft / CraftSuite:</strong> SoundCraft, PhotoCraft, FilmCraft, DesignCraft, VectorCraft, AniCraft e DeckCraft para fluxos de estúdio.',
    'req.o4': '<strong>Chaves de API (BYOK):</strong> <code>PEXELS_API_KEY</code>, <code>PIXABAY_API_KEY</code> ou <code>FREESOUND_API_KEY</code> caso ative provedores externos Onda 2.',
    'lib.eyebrow': 'Assets e Mídia',
    'lib.title': 'Bibliotecas: local primeiro, online só se você ativar',
    'lib.sub': 'O CutPilot divide os recursos em três camadas claras para manter seus vídeos privados e nunca acessar a internet sem sua permissão.',
    'lib.t1.tag': 'Camada 1 · Embutido',
    'lib.t1.t': 'Assets offline inclusos',
    'lib.t1.p': 'Já vem pronto na pasta assets/ sem precisar configurar nada nem ter internet:',
    'lib.t1.l1': '16 presets de cor, efeitos visuais e áudio',
    'lib.t1.l2': '6 LUTs de cinema, 5 máscaras luma, 3 overlays e 5 SFX',
    'lib.t1.l3': '12 templates de motion editáveis do EffectCraft',
    'lib.t2.tag': 'Camada 2 · Pessoal',
    'lib.t2.t': 'Suas bibliotecas locais',
    'lib.t2.p': 'Cadastre pastas do seu computador com kdenlive_add_library. O CutPilot indexa localmente sem copiar nem enviar seus arquivos:',
    'lib.t2.l1': 'Busque vídeos, músicas, SFX, LUTs e fontes com kdenlive_search_library',
    'lib.t2.l2': 'Cruze palavras da transcrição com seu B-roll local mudo em V2 via kdenlive_suggest_broll',
    'lib.t2.l3': 'Salve Brand Kits reutilizáveis (fontes, cores, logos) localmente',
    'lib.t3.tag': 'Camada 3 · Opt-in',
    'lib.t3.t': 'Provedores externos de stock',
    'lib.t3.p': 'Desativados por padrão. Ative só o que quiser, com exportação automática de créditos via kdenlive_export_credits:',
    'lib.t3.l1': '<strong>Onda 1 (sem chave):</strong> KDE Store, Poly Haven, ambientCG, Fontsource, Openverse, Noto Lottie',
    'lib.t3.l2': '<strong>Onda 2 (BYOK):</strong> Pexels, Pixabay e Freesound via variáveis de ambiente',
    'lib.t3.l3': 'Allowlist HTTPS, proteção SSRF e validação de magic-bytes',
    'lib.safeLabel': 'Privacidade e segurança por padrão:',
    'lib.safeText': 'O CutPilot nunca sobrescreve seus arquivos originais, não envia telemetria e mantém provedores externos desligados até você habilitar.',
    'cat.eyebrow': 'Referência interativa',
    'cat.title': 'Explore o catálogo completo',
    'cat.refLink': 'Referência completa em Markdown ↗',
    'cat.more': 'Mostrar mais',
    'cat.allDomains': 'Todas',
    'conn.eyebrow': 'Servidor stdio local',
    'conn.title': 'Conecte seu cliente MCP',
    'conn.lead': 'Baixe o pacote para Windows, Linux ou macOS, mantenha <code>bin/</code> e <code>assets/</code> na mesma pasta e cole a configuração gerada no seu cliente.',
    'conn.s1': 'Instale o <a href="https://kdenlive.org/download/" target="_blank" rel="noopener">Kdenlive</a> para ter <code>melt</code>, <code>ffmpeg</code> e <code>ffprobe</code> disponíveis.',
    'conn.s2': 'Escolha um <code>--profile</code>: use <code>creator</code> para economizar tokens no dia a dia, ou <code>full</code> para todas as 130 ferramentas.',
    'conn.s3': 'Reinicie o cliente e peça para rodar <code>kdenlive_check_environment</code>.',
    'conn.guideLink': 'Ler guia completo de instalação (caminhos e CLI) ↗',
    'conn.clientLabel': 'Cliente MCP',
    'conn.profileLabel': 'Perfil de ferramentas',
    'conn.pathLabel': 'Caminho do executável (ou comando no PATH)',
    'conn.copy': 'Copiar configuração',
    'dlg.copyId': 'Copiar ID',
    'foot.setup': 'Guia de setup',
    'foot.tools': 'Referência de tools',
    'foot.inspector': 'Inspetor offline',
    'foot.top': 'Voltar ao topo ↑',
    'profile.creator': 'Recomendado para o dia a dia — timeline, áudio/voz, cor/LUTs, legendas, motion graphics e Timeline Studio UI.',
    'profile.full': 'Expõe todas as 130 ferramentas MCP (padrão quando --profile é omitido).',
    'profile.studio': 'Adiciona VFX EffectCraft, ArtCraft/CraftSuite, bibliotecas locais e fluxos IA Onda 4/5.',
    'profile.minimal': 'Menor uso de contexto — apenas edição básica de timeline, inspeção, prévia e exportação.',
    'copy.ok': 'Copiado!',
    'copy.manual': 'Copie manualmente: ',
    'cat.showing': '{shown} de {total} · {tab}',
    'cat.empty': 'Nenhum resultado em {tab}. Tente outro termo ou categoria.',
    'cat.searchPlaceholder': 'Buscar em {tab}…',
    'cat.required': 'Obrigatórios: ',
    'cat.allArgs': 'Todos os argumentos: ',
    'cat.none': 'nenhum',
  }
};

const urlLang = new URLSearchParams(location.search).get('lang');
let lang = urlLang || localStorage.getItem('cutpilot_lang') || 'en';
if (lang !== 'en' && lang !== 'pt') lang = 'en';
let currentShot = 'studio';
let catalogRender = null;

function t(key) {
  return (I18N[lang] && I18N[lang][key]) || I18N.en[key] || key;
}

function applyLang(next) {
  lang = next === 'pt' ? 'pt' : 'en';
  localStorage.setItem('cutpilot_lang', lang);
  document.documentElement.lang = lang === 'pt' ? 'pt-BR' : 'en';
  $('#lang-en').setAttribute('aria-pressed', String(lang === 'en'));
  $('#lang-pt').setAttribute('aria-pressed', String(lang === 'pt'));
  for (const el of $$('[data-i18n]')) {
    el.textContent = t(el.dataset.i18n);
  }
  for (const el of $$('[data-i18n-html]')) {
    el.innerHTML = t(el.dataset.i18nHtml);
  }
  updateShot(currentShot);
  configure();
  if (catalogRender) catalogRender();
}

$('#lang-en').onclick = () => applyLang('en');
$('#lang-pt').onclick = () => applyLang('pt');

function updateShot(which) {
  currentShot = which === 'inspector' ? 'inspector' : 'studio';
  const isStudio = currentShot === 'studio';
  $('#shot-studio').setAttribute('aria-pressed', String(isStudio));
  $('#shot-inspector').setAttribute('aria-pressed', String(!isStudio));
  const img = $('#shot-img');
  if (isStudio) {
    img.src = './media/timeline-studio.png';
    img.alt = 'CutPilot Timeline Studio MCP App showing multi-track timeline, live melt monitor, Undo/Redo, and project validation';
    $('#shot-desc').textContent = t('shot.desc1');
  } else {
    img.src = './media/timeline-inspector.png';
    img.alt = 'CutPilot Offline Timeline Inspector showing tracks, clips, EffectCraft draft/master badges, and project validation in the browser';
    $('#shot-desc').textContent = t('shot.desc2');
  }
}

$('#shot-studio').onclick = () => updateShot('studio');
$('#shot-inspector').onclick = () => updateShot('inspector');

function domain(name) {
  if (/craft_suite|soundcraft|thumbnail|vector|2d_animation|photo_sequence|deck|film_emulation|design_overlay/.test(name)) return 'CraftSuite';
  if (/vfx_|roto|aep|lottie|motion|effectcraft|stinger/.test(name)) return 'Motion / VFX';
  if (/suggest_broll|library|libraries|stage_asset|fetch_asset|credits/.test(name)) return 'Libraries';
  if (/audio|silence|sfx|beat|voice|transcribe|multicam|jl_cut/.test(name)) return 'Audio';
  if (/render|export|filmstrip|lossless|scopes/.test(name)) return 'Output';
  if (/detect_highlights|media|probe|proxy|scene|stabilize|archive|relink|interchange/.test(name)) return 'Media';
  if (/color_grade|match_color|censor|reframe|effect|filter|lut|overlay|key|fade|transform|burns|mask/.test(name)) return 'Effects';
  if (/open_timeline_ui|edit_by_transcript|clip|gap|track|marker|transition|title|subtitle|speed|freeze|sequence|close_gaps|copy_attributes/.test(name)) return 'Timeline';
  return 'Project';
}

function catalog({tools, templates, presets, assets}) {
  const groups = {
    'MCP tools': tools.map(item => {
      const name = item.name.replace(/^kdenlive_/, '');
      return {
        id: item.name,
        title: human(name),
        category: domain(name),
        info: item.name,
        description: item.description,
        required: list(item.required),
        params: list(item.params),
        isTool: true,
      };
    }),
    EffectCraft: templates.map(item => ({
      ...item,
      title: human(item.id),
      category: 'Motion / ' + human(item.category),
      info: item.aspect_ratios.join(', ') + ' · ' + item.default_duration_s + 's · ' + item.fps + ' fps',
      meta: item.file + '\nEditable layers: ' + item.editable_layers.join(', '),
    })),
    Presets: Object.entries(presets).map(([id, p]) => ({
      id,
      title: human(id),
      category: p.category,
      description: p.description,
      info: p.filters.map(f => f.mlt_service.split('.').pop()).join(' → '),
      meta: JSON.stringify(p.filters, null, 2),
    })),
    Assets: assets.map(a => ({
      ...a,
      title: human(a.id),
      info: a.file,
      meta: 'assets/' + a.category + '/' + a.file,
    })),
  };

  let active = 'MCP tools';
  let activeDomain = 'ALL';
  let limit = 12;
  const tabs = $('#tabs');
  const domainBar = $('#domains');

  const toolDomains = ['ALL', ...new Set(groups['MCP tools'].map(x => x.category))];

  for (const [name, items] of Object.entries(groups)) {
    const tab = document.createElement('button');
    tab.type = 'button';
    tab.textContent = name;
    const count = document.createElement('span');
    count.textContent = items.length;
    tab.append(count);
    tab.onclick = () => {
      active = name;
      activeDomain = 'ALL';
      limit = 12;
      $('#search').value = '';
      render();
    };
    tabs.append(tab);
  }

  function renderDomains() {
    if (active !== 'MCP tools') {
      domainBar.hidden = true;
      return;
    }
    domainBar.hidden = false;
    domainBar.replaceChildren(...toolDomains.map(d => {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.textContent = d === 'ALL' ? t('cat.allDomains') : d;
      btn.setAttribute('aria-pressed', String(activeDomain === d));
      btn.onclick = () => {
        activeDomain = d;
        limit = 12;
        render();
      };
      return btn;
    }));
  }

  function render() {
    for (const [i, tab] of [...tabs.children].entries()) {
      tab.setAttribute('aria-pressed', String(Object.keys(groups)[i] === active));
    }
    renderDomains();
    const words = $('#search').value.trim().toLowerCase().split(/\s+/).filter(Boolean);
    const results = groups[active].filter(item => {
      if (active === 'MCP tools' && activeDomain !== 'ALL' && item.category !== activeDomain) return false;
      if (!words.length) return true;
      const haystack = [item.id, item.title, item.category, item.info, item.description].join(' ').toLowerCase();
      return words.every(word => haystack.includes(word));
    });
    $('#search').placeholder = t('cat.searchPlaceholder').replace('{tab}', active);
    $('#summary').textContent = results.length
      ? t('cat.showing').replace('{shown}', Math.min(limit, results.length)).replace('{total}', results.length).replace('{tab}', active)
      : t('cat.empty').replace('{tab}', active);

    $('#grid').replaceChildren(...results.slice(0, limit).map(item => {
      const card = document.createElement('button');
      card.type = 'button';
      card.className = 'card';
      card.innerHTML = '<span class="tag"></span><strong></strong><small></small>';
      card.children[0].textContent = item.category;
      card.children[1].textContent = item.title;
      card.children[2].textContent = item.info;
      card.onclick = () => {
        $('#title').textContent = item.title;
        $('#kind').textContent = active + ' / ' + item.category;
        $('#detail').textContent = item.description || '';
        $('#metadata').textContent = item.isTool
          ? t('cat.required') + (item.required.join(', ') || t('cat.none')) + '\n' +
            t('cat.allArgs') + (item.params.join(', ') || t('cat.none'))
          : item.meta;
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
  catalogRender = render;
  render();
}

fetch(repoData).then(response => response.json()).then(catalog).catch(() => {
  $('#summary').textContent = 'Catalog unavailable over file://. Serve docs/ over local HTTP or open the full Markdown reference.';
});

async function copy(value, feedback) {
  try {
    await navigator.clipboard.writeText(value);
    feedback.textContent = t('copy.ok');
  } catch {
    feedback.textContent = t('copy.manual') + value;
  }
}

function configure() {
  const command = $('#path').value.trim() || 'kdenlive-mcp';
  const client = $('#client').value;
  const profile = $('#profile').value;
  const args = profile === 'full' ? [] : ['--profile', profile];

  $('#profile-hint').textContent = t('profile.' + profile);

  if (client === 'Codex CLI') {
    $('#config').textContent =
      '[mcp_servers.kdenlive]\ncommand = ' + JSON.stringify(command) + '\nargs = ' + JSON.stringify(args);
  } else if (client === 'Claude Code') {
    const argStr = args.length ? ' ' + args.join(' ') : '';
    $('#config').textContent =
      'claude mcp add --transport stdio kdenlive -- "' + command + '"' + argStr;
  } else if (client === 'VS Code') {
    $('#config').textContent = JSON.stringify({
      servers: { kdenlive: { type: 'stdio', command, args } }
    }, null, 2);
  } else {
    $('#config').textContent = JSON.stringify({
      mcpServers: { kdenlive: { command, args } }
    }, null, 2);
  }
  $('#feedback').textContent = '';
}

$('#path').oninput = $('#client').onchange = $('#profile').onchange = configure;
$('#copy').onclick = () => copy($('#config').textContent, $('#feedback'));

applyLang(lang);
