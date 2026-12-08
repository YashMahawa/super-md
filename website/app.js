(() => {
  const root = document.documentElement;
  const reduce = matchMedia('(prefers-reduced-motion: reduce)');
  const $ = (s, el = document) => el.querySelector(s);
  const $$ = (s, el = document) => [...el.querySelectorAll(s)];

  /* Theme */
  const toggle = $('[data-theme-toggle]');
  const isDark = () => root.dataset.theme ? root.dataset.theme === 'dark' : !matchMedia('(prefers-color-scheme: light)').matches;
  const label = () => toggle.setAttribute('aria-label', isDark() ? 'Switch to light theme' : 'Switch to dark theme');
  label();
  toggle.addEventListener('click', () => {
    root.dataset.theme = isDark() ? 'light' : 'dark';
    localStorage.setItem('smd-theme', root.dataset.theme);
    label();
  });

  /* Section entrances: parts rise in turn, once. */
  const riseTargets = 'h1, h2, .lead, .hero-note, .actions, .hero-stage, .statement, .bench-controls, .bench-figure, .bench-table-wrap, .agents-scroller, .agents-foot > *, .steps-copy > *, .deck, .band, .exchange, .tabs, .install-body, .faq-list > details, .tile';
  $$('main > section, footer').forEach(section => {
    $$(riseTargets, section).forEach((el, i) => { el.dataset.rise = ''; el.style.setProperty('--i', Math.min(i, 6)); });
  });
  const seen = new IntersectionObserver(entries => {
    for (const e of entries) if (e.isIntersecting) { e.target.classList.add('is-in'); seen.unobserve(e.target); }
  }, { rootMargin: '0px 0px -10% 0px' });
  $$('[data-rise]').forEach(el => seen.observe(el));

  /* Hero: the mode bar switches real captures; it cycles slowly until touched. */
  const bar = $('.mode-bar');
  const pill = $('.mode-pill', bar);
  const modeButtons = $$('button', bar);
  const shots = $$('.shot');
  let modeIndex = modeButtons.findIndex(b => b.getAttribute('aria-selected') === 'true');
  const placePill = () => {
    const b = modeButtons[modeIndex];
    pill.style.setProperty('--pill-x', b.offsetLeft + 'px');
    pill.style.setProperty('--pill-s', (b.offsetWidth / 80).toFixed(3));
  };
  const setMode = i => {
    modeIndex = i;
    const mode = modeButtons[i].dataset.mode;
    modeButtons.forEach((b, j) => b.setAttribute('aria-selected', String(j === i)));
    shots.forEach(s => {
      const on = s.dataset.shot === mode;
      if (on && s.loading === 'lazy') s.loading = 'eager';
      s.classList.toggle('is-on', on);
    });
    placePill();
  };
  placePill();
  addEventListener('resize', placePill, { passive: true });
  let heroTimer = null, heroTouched = false, heroVisible = false;
  const heroCycle = () => {
    clearTimeout(heroTimer);
    if (heroTouched || reduce.matches || !heroVisible || document.hidden) return;
    heroTimer = setTimeout(() => { setMode((modeIndex + 1) % modeButtons.length); heroCycle(); }, 5600);
  };
  modeButtons.forEach((b, i) => b.addEventListener('click', () => { heroTouched = true; clearTimeout(heroTimer); setMode(i); }));
  bar.addEventListener('keydown', e => {
    if (e.key !== 'ArrowRight' && e.key !== 'ArrowLeft') return;
    heroTouched = true;
    const next = (modeIndex + (e.key === 'ArrowRight' ? 1 : modeButtons.length - 1)) % modeButtons.length;
    setMode(next); modeButtons[next].focus();
  });
  new IntersectionObserver(([e]) => { heroVisible = e.isIntersecting; heroCycle(); }).observe($('.hero-stage'));
  document.addEventListener('visibilitychange', heroCycle);
  // Warm the other captures once the page is idle, so the first switch is instant.
  (window.requestIdleCallback || setTimeout)(() => shots.forEach(s => { s.loading = 'eager'; }), { timeout: 3000 });

  /* Benchmarks, from the results file. */
  const metricButtons = $$('[data-metric]');
  const noteButtons = $$('[data-note]');
  let bench = null, metricId = 'pss_mb', noteId = 'large';
  const fmt = (v, d) => v.toLocaleString('en', { minimumFractionDigits: d, maximumFractionDigits: d });
  const showMetric = () => {
    if (!bench) return;
    const m = bench.metrics.find(x => x.id === metricId);
    const v = m.values[noteId];
    metricButtons.forEach(b => b.setAttribute('aria-checked', String(b.dataset.metric === metricId)));
    noteButtons.forEach(b => b.setAttribute('aria-checked', String(b.dataset.note === noteId)));
    $('[data-bench-question]').textContent = m.question;
    $('[data-bench-value]').textContent = fmt(v.supermd, m.decimals);
    $('[data-bench-unit]').textContent = m.unit;
    $('[data-bench-explain]').textContent = m.explain;
    const max = Math.max(v.supermd, v.obsidian) || 1;
    for (const app of ['supermd', 'obsidian']) {
      $(`[data-bench-bar="${app}"]`).style.setProperty('--w', (v[app] / max).toFixed(4));
      $(`[data-bench-val="${app}"]`).textContent = `${fmt(v[app], m.decimals)} ${m.unit}`;
    }
  };
  fetch('/data/benchmarks.json').then(r => r.json()).then(data => {
    if (data.status !== 'results') return;
    bench = data; showMetric();
  }).catch(() => {});
  metricButtons.forEach(b => b.addEventListener('click', () => { metricId = b.dataset.metric; showMetric(); }));
  noteButtons.forEach(b => b.addEventListener('click', () => { noteId = b.dataset.note; showMetric(); }));

  /* Agents: each beat that reaches the middle of the screen drives the stage. */
  const stage = $('.agents-stage');
  const beats = $$('[data-beat]');
  const loadStage = () => $$('img', stage).forEach(img => { img.loading = 'eager'; });
  const beatObserver = new IntersectionObserver(entries => {
    for (const e of entries) {
      if (!e.isIntersecting) continue;
      beats.forEach(b => b.classList.toggle('is-current', b === e.target));
      stage.dataset.step = e.target.dataset.beat;
    }
  }, { rootMargin: matchMedia('(max-width: 1000px)').matches ? '-78% 0px -20% 0px' : '-45% 0px -45% 0px' });
  beats.forEach(b => beatObserver.observe(b));
  new IntersectionObserver(([e], o) => { if (e.isIntersecting) { loadStage(); o.disconnect(); } }, { rootMargin: '600px 0px' }).observe(stage);

  /* Step deck. */
  const deck = $('[data-deck]');
  const frames = $$('.deck-frame', deck);
  const listButtons = $$('[data-goto]');
  const count = $('[data-deck-count]');
  let step = 0, deckTimer = null, deckVisible = false, deckHeld = false;
  const goTo = i => {
    step = (i + frames.length) % frames.length;
    frames.forEach((f, j) => { f.classList.toggle('is-on', j === step); f.classList.toggle('is-past', j < step); });
    listButtons.forEach(b => b.removeAttribute('aria-current'));
    listButtons[step].setAttribute('aria-current', 'step');
    count.textContent = `${step + 1} / ${frames.length}`;
    $$('.deck-dots i', deck).forEach((d, j) => d.classList.toggle('is-on', j === step));
  };
  const deckCycle = () => {
    clearTimeout(deckTimer);
    if (deckHeld || reduce.matches || !deckVisible || document.hidden) return;
    deckTimer = setTimeout(() => { goTo(step + 1); deckCycle(); }, 3400);
  };
  const hold = () => { deckHeld = true; clearTimeout(deckTimer); };
  $('[data-deck-prev]').addEventListener('click', () => { hold(); goTo(step - 1); });
  $('[data-deck-next]').addEventListener('click', () => { hold(); goTo(step + 1); });
  listButtons.forEach((b, i) => b.addEventListener('click', () => { hold(); goTo(i); }));
  deck.addEventListener('pointerenter', () => { deckHeld = true; clearTimeout(deckTimer); });
  deck.addEventListener('pointerleave', () => { deckHeld = false; deckCycle(); });
  deck.addEventListener('keydown', e => {
    if (e.key === 'ArrowRight') { hold(); goTo(step + 1); }
    if (e.key === 'ArrowLeft') { hold(); goTo(step - 1); }
  });
  new IntersectionObserver(([e]) => {
    deckVisible = e.isIntersecting;
    if (deckVisible) frames.forEach(f => { f.loading = 'eager'; });
    deckCycle();
  }, { threshold: 0.4 }).observe(deck);
  document.addEventListener('visibilitychange', deckCycle);

  /* Feature bands. Videos play only while their band is on and on screen. */
  const videoObserver = new IntersectionObserver(entries => {
    for (const e of entries) {
      const v = e.target;
      if (e.isIntersecting && !reduce.matches && v.closest('.band').classList.contains('is-on')) v.play().catch(() => {});
      else v.pause();
    }
  }, { threshold: 0.3 });
  $$('[data-band]').forEach(band => {
    const sw = $('.switch', band);
    const v = $('video', band);
    if (v) videoObserver.observe(v);
    sw.addEventListener('click', () => {
      const on = sw.getAttribute('aria-checked') !== 'true';
      sw.setAttribute('aria-checked', String(on));
      band.classList.toggle('is-on', on);
      if (v) { if (on && !reduce.matches) v.play().catch(() => {}); else v.pause(); }
    });
  });

  /* Copy buttons */
  $$('.copy').forEach(btn => btn.addEventListener('click', async () => {
    const text = btn.dataset.copy ?? btn.parentElement.querySelector('pre').innerText;
    try { await navigator.clipboard.writeText(text); } catch { return; }
    btn.classList.add('done'); btn.textContent = 'Copied';
    setTimeout(() => { btn.classList.remove('done'); btn.textContent = 'Copy'; }, 1800);
  }));

  /* Platform tabs */
  const tabs = $$('[role="tab"]', $('[data-tabs]'));
  const selectTab = t => {
    tabs.forEach(x => {
      const on = x === t;
      x.setAttribute('aria-selected', String(on));
      x.tabIndex = on ? 0 : -1;
      document.getElementById(x.getAttribute('aria-controls')).hidden = !on;
    });
  };
  tabs.forEach((t, i) => {
    t.addEventListener('click', () => selectTab(t));
    t.addEventListener('keydown', e => {
      const d = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[e.key];
      if (!d) return;
      e.preventDefault();
      const n = tabs[(i + d + tabs.length) % tabs.length];
      selectTab(n); n.focus();
    });
  });

  /* Install: pick the visitor's system. */
  const pick = $('[data-os-pick]');
  const panels = $$('[data-os]');
  const names = { linux: 'Linux', arch: 'Arch', debian: 'Debian', fedora: 'Fedora', android: 'Android', mac: 'macOS', windows: 'Windows' };
  const showOs = os => { pick.value = os; panels.forEach(p => { p.hidden = p.dataset.os !== os; }); };
  const ua = navigator.userAgent;
  const platform = (navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || '';
  let os = 'linux';
  if (/Android/i.test(ua)) os = 'android';
  else if (/Mac|iPhone|iPad/i.test(platform) || /Macintosh/.test(ua)) os = 'mac';
  else if (/Win/i.test(platform)) os = 'windows';
  showOs(os);
  const cta = $('[data-install-cta]');
  if (cta) cta.textContent = `Install for ${names[os]}`;
  pick.addEventListener('change', () => showOs(pick.value));
})();
