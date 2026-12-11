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
  const riseTargets = 'h1, h2, .lead, .proof, .actions, .hero-stage, .statement, .kicker-line, .gains > li, .diagram-demo > *, .theme-demo > *, .pdf-points, .agents-demo > figure, .agents-foot > *, .steps-copy > *, .deck, .band, .exchange, .tabs, .install-body, .faq-list > details, .tile';
  $$('main > section:not(.hero), footer').forEach(section => {
    $$(riseTargets, section).forEach((el, i) => { el.dataset.rise = ''; el.style.setProperty('--i', Math.min(i, 6)); });
  });
  const seen = new IntersectionObserver(entries => {
    for (const e of entries) if (e.isIntersecting) { e.target.classList.add('is-in'); seen.unobserve(e.target); }
  }, { rootMargin: '0px 0px -10% 0px' });
  $$('[data-rise]').forEach(el => seen.observe(el));

  /* Hero: the mode bar switches real captures with a circular reveal from the chosen tab. */
  const bar = $('.mode-bar');
  const pill = $('.mode-pill', bar);
  const modeButtons = $$('button', bar);
  const shotsBox = $('[data-shots]');
  const shots = $$('.shot', shotsBox);
  const says = $$('[data-say]');
  let modeIndex = modeButtons.findIndex(b => b.getAttribute('aria-selected') === 'true');
  const placePill = () => {
    const b = modeButtons[modeIndex];
    pill.style.setProperty('--pill-x', b.offsetLeft + 'px');
    pill.style.setProperty('--pill-s', (b.offsetWidth / 80).toFixed(3));
  };
  const visibleImgs = el => $$('img', el).filter(img => getComputedStyle(img).display !== 'none');
  const setMode = i => {
    if (i === modeIndex) return;
    const prev = shots.find(s => s.classList.contains('is-on'));
    modeIndex = i;
    const btn = modeButtons[i];
    const mode = btn.dataset.mode;
    modeButtons.forEach((b, j) => { b.setAttribute('aria-selected', String(j === i)); b.tabIndex = j === i ? 0 : -1; });
    const box = shotsBox.getBoundingClientRect(), r = btn.getBoundingClientRect();
    const ox = ((r.left + r.width / 2 - box.left) / box.width * 100).toFixed(1) + '%';
    shots.forEach(s => {
      s.classList.toggle('is-prev', false);
      s.classList.toggle('is-entering', false);
      const on = s.dataset.shot === mode;
      if (on) visibleImgs(s).forEach(img => { img.loading = 'eager'; });
      s.classList.toggle('is-on', on);
      if (on) { s.style.setProperty('--ox', ox); s.style.setProperty('--oy', '0%'); void s.offsetWidth; s.classList.add('is-entering'); }
    });
    if (prev && prev.dataset.shot !== mode) {
      prev.classList.add('is-prev');
      setTimeout(() => prev.classList.toggle('is-prev', false), 900);
    }
    says.forEach(x => x.classList.toggle('is-on', x.dataset.say === mode));
    placePill();
  };
  modeButtons.forEach((b, j) => { b.tabIndex = j === modeIndex ? 0 : -1; });
  placePill();
  addEventListener('resize', placePill, { passive: true });
  let heroTimer = null, heroTouched = false, heroVisible = false;
  const heroCycle = () => {
    clearTimeout(heroTimer);
    if (heroTouched || reduce.matches || !heroVisible || document.hidden) return;
    heroTimer = setTimeout(() => { setMode((modeIndex + 1) % modeButtons.length); heroCycle(); }, 4200);
  };
  modeButtons.forEach((b, i) => b.addEventListener('click', () => { heroTouched = true; clearTimeout(heroTimer); setMode(i); }));
  bar.addEventListener('keydown', e => {
    const n = modeButtons.length;
    const next = { ArrowRight: (modeIndex + 1) % n, ArrowLeft: (modeIndex + n - 1) % n, Home: 0, End: n - 1 }[e.key];
    if (next === undefined) return;
    e.preventDefault();
    heroTouched = true; clearTimeout(heroTimer);
    setMode(next); modeButtons[next].focus();
  });
  // Keyboard and screen-reader users stop the hero's auto-cycle.
  bar.addEventListener('focusin', () => { heroTouched = true; clearTimeout(heroTimer); });
  new IntersectionObserver(([e]) => { heroVisible = e.isIntersecting; heroCycle(); }).observe($('.hero-stage'));
  document.addEventListener('visibilitychange', heroCycle);
  // Warm the other captures (in the current theme) once the page is idle, so the first switch is instant.
  const warm = () => shots.forEach(s => visibleImgs(s).forEach(img => { img.loading = 'eager'; }));
  (window.requestIdleCallback || setTimeout)(warm, { timeout: 3000 });

  /* Count-up for figures. */
  const countUp = (el, to, decimals, ms = 1100) => {
    if (reduce.matches) { el.textContent = to.toFixed(decimals); return; }
    const t0 = performance.now();
    const tick = now => {
      const k = Math.min(1, (now - t0) / ms), e = 1 - Math.pow(1 - k, 4);
      el.textContent = (to * e).toFixed(decimals);
      if (k < 1) requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  };
  $$('[data-count]').forEach((el, i) => setTimeout(() => countUp(el, parseFloat(el.dataset.count), +(el.dataset.decimals || 0)), 350 + i * 140));

  /* Benchmarks: count the percentages up once, when the section arrives. */
  const speed = $('#speed');
  new IntersectionObserver(([e], o) => {
    if (!e.isIntersecting) return;
    o.disconnect(); speed.classList.add('is-live');
    if (reduce.matches) return;
    $$('.gains strong').forEach((el, i) => {
      const to = parseInt(el.textContent, 10), t0 = performance.now() + i * 90;
      el.textContent = '0%';
      const tick = now => { const k = Math.max(0, Math.min(1, (now - t0) / 900)), e = 1 - Math.pow(1 - k, 4); el.textContent = Math.round(to * e) + '%'; if (k < 1) requestAnimationFrame(tick); };
      requestAnimationFrame(tick);
    });
  }, { threshold: 0.35 }).observe(speed);

  /* Diagram theming: the file, or how Reze shows it in each theme. Follows the page theme until chosen. */
  const dButtons = $$('[data-view]'), dViews = $$('[data-dview]');
  let dChosen = false;
  const showView = v => {
    dButtons.forEach(b => { const on = b.dataset.view === v; b.setAttribute('aria-checked', String(on)); b.tabIndex = on ? 0 : -1; });
    dViews.forEach(d => d.classList.toggle('is-on', d.dataset.dview === v));
  };
  dButtons.forEach(b => b.addEventListener('click', () => { dChosen = true; showView(b.dataset.view); }));
  dButtons.forEach((b, i) => b.addEventListener('keydown', e => {
    const d = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
    if (!d) return;
    e.preventDefault();
    const n = dButtons[(i + d + dButtons.length) % dButtons.length];
    dChosen = true; showView(n.dataset.view); n.focus();
  }));
  const followTheme = () => { if (!dChosen) showView(isDark() ? 'dark' : 'light'); };
  followTheme();
  toggle.addEventListener('click', followTheme);
  matchMedia('(prefers-color-scheme: light)').addEventListener('change', followTheme);

  /* Arrivals: the PDF slides out of its dialog, the agent conversation plays once. */
  const arrive = (el, cls, threshold = 0.35) => el && new IntersectionObserver(([e], o) => { if (e.isIntersecting) { el.classList.add(cls); o.disconnect(); } }, { threshold }).observe(el);
  arrive($('[data-pdf]'), 'is-out');

  const arriveDo = (el, fn, threshold = 0.35) => el && new IntersectionObserver(([e], o) => { if (e.isIntersecting) { fn(); o.disconnect(); } }, { threshold }).observe(el);

  /* Palettes: chips swap the preview with a reveal from the pressed chip. */
  const palChips = $$('[data-pal]');
  const palFrame = $('[data-pal-frame]');
  palChips.forEach((chip) => chip.addEventListener('click', () => {
    const next = $(`[data-pal-view="${chip.dataset.pal}"]`, palFrame);
    const current = $('.pal-view.is-on', palFrame);
    if (!next || next === current) return;
    palChips.forEach((c) => c.setAttribute('aria-checked', String(c === chip)));
    const frame = palFrame.getBoundingClientRect();
    const box = chip.getBoundingClientRect();
    const x = Math.min(Math.max(((box.left + box.width / 2 - frame.left) / frame.width) * 100, 0), 100);
    const y = Math.min(Math.max(((box.top + box.height / 2 - frame.top) / frame.height) * 100, 0), 100);
    next.style.setProperty('--ox', `${x}%`);
    next.style.setProperty('--oy', `${y}%`);
    $$('img', next).forEach((img) => { img.loading = 'eager'; });
    $$('.pal-view.is-prev', palFrame).forEach((v) => v.classList.remove('is-prev'));
    if (current) { current.classList.remove('is-on'); current.classList.add('is-prev'); }
    next.classList.add('is-on');
    $$('[data-set-view]').forEach((v) => v.classList.toggle('is-on', v.dataset.setView === chip.dataset.pal));
    $$('[data-set-view] img').forEach((img) => { if (img.closest('.is-on')) img.loading = 'eager'; });
    if (chip.dataset.pal === 'lazy-sunday') { const meow = new Audio(chip.dataset.meow); meow.volume = 0.6; meow.play().catch(() => {}); }
  }));
  palChips.forEach((chip, i) => chip.addEventListener('keydown', (e) => {
    const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
    if (!step) return;
    e.preventDefault();
    const to = palChips[(i + step + palChips.length) % palChips.length];
    to.focus(); to.click();
  }));
  palChips.forEach((chip) => chip.tabIndex = chip.getAttribute('aria-checked') === 'true' ? 0 : -1);
  palChips.forEach((chip) => chip.addEventListener('click', () => palChips.forEach((c) => c.tabIndex = c === chip ? 0 : -1)));

  /* Agents: you ask, it reads your note, it answers. Speaks when it
     scrolls into view (Gemini voices); the button replays or stops it. */
  const ask = $('[data-ask]');
  if (ask) {
    const you = $('.you', ask), agent = $('.agent', ask);
    const tools = $$('.ask-tools li', ask);
    const marks = $$('.mark', ask);
    const play = $('[data-ask-play]', ask);
    const question = 'How fast do a square wave’s harmonics fade?';
    const wait = (ms) => new Promise((r) => setTimeout(r, ms));
    let run = 0;
    const clips = { ask: new Audio(play.dataset.voiceAsk), answer: new Audio(play.dataset.voiceAnswer) };
    Object.values(clips).forEach((c) => { c.preload = 'none'; });
    let blocked = false, voiced = false, inView = false;
    const say = (name) => new Promise((resolve) => {
      const clip = clips[name];
      let settled = false;
      const done = () => { if (!settled) { settled = true; resolve(); } };
      clip.currentTime = 0;
      clip.onended = done; clip.onerror = done;
      clip.play().then(() => { voiced = true; }).catch((error) => {
        if (error && error.name === 'NotAllowedError') blocked = true;
        done();
      });
      setTimeout(done, 20000);
    });
    const label = $('span', play);
    new MutationObserver(() => { label.textContent = play.getAttribute('aria-pressed') === 'true' ? 'Stop voices' : (voiced ? 'Play again' : 'Play it with voices'); }).observe(play, { attributes: true, attributeFilter: ['aria-pressed'] });
    const hush = () => { Object.values(clips).forEach((c) => { c.pause(); if (c.onended) c.onended(); }); [you, agent].forEach((el) => el.classList.remove('is-speaking')); };
    const reset = () => {
      [you, agent, ...tools, ...marks].forEach((el) => el.classList.remove('is-shown', 'is-done', 'is-busy', 'is-speaking'));
    };
    const show = (el) => el.classList.add('is-shown');
    const sequence = async (spoken) => {
      const id = ++run;
      const alive = () => id === run;
      reset();
      await wait(120);
      show(you);
      if (spoken) {
        you.classList.add('is-speaking'); await say('ask'); you.classList.remove('is-speaking');
        if (blocked) { spoken = false; play.setAttribute('aria-pressed', 'false'); ask.classList.add('is-muted'); await wait(700); }
      } else await wait(1100);
      for (const [i, li] of tools.entries()) {
        if (!alive()) return;
        show(li); li.classList.add('is-busy');
        await wait(spoken ? 520 : 420);
        li.classList.remove('is-busy'); li.classList.add('is-done');
        if (i === 1) show(marks[0]);
        if (i === 2) show(marks[1]);
      }
      if (!alive()) return;
      await wait(250);
      show(agent);
      if (spoken) { agent.classList.add('is-speaking'); await say('answer'); agent.classList.remove('is-speaking'); }
      if (alive()) { play.setAttribute('aria-pressed', 'false'); }
    };
    const finalState = () => { [you, agent, ...tools, ...marks].forEach((el) => el.classList.add('is-shown')); tools.forEach((li) => li.classList.add('is-done')); };
    if (reduce.matches) finalState();
    else {
      /* On arrival the demo plays silently. Voices play only when the
         visitor presses the play button; leaving the section stops them. */
      arriveDo(ask, () => { sequence(false); }, 0.45);
      new IntersectionObserver(([e]) => {
        inView = e.isIntersecting;
        if (!inView && play.getAttribute('aria-pressed') === 'true') { run++; hush(); finalState(); play.setAttribute('aria-pressed', 'false'); }
      }, { threshold: 0.2 }).observe(ask);
    }
    play.addEventListener('click', () => {
      if (play.getAttribute('aria-pressed') === 'true') { run++; hush(); finalState(); play.setAttribute('aria-pressed', 'false'); return; }
      blocked = false; ask.classList.remove('is-muted');
      Object.values(clips).forEach((c) => { c.pause(); c.preload = 'auto'; });
      play.setAttribute('aria-pressed', 'true');
      sequence(true);
    });
  }

  /* Step deck. */
  const deck = $('[data-deck]');
  const frames = $$('.deck-frame', deck);
  const listButtons = $$('[data-goto]');
  const count = $('[data-deck-count]');
  let step = 0, deckTimer = null, deckVisible = false, deckHeld = false;
  const goTo = i => {
    step = (i + frames.length) % frames.length;
    frames.forEach((f, j) => { f.classList.toggle('is-on', j === step); f.classList.toggle('is-past', j < step); f.setAttribute('aria-hidden', String(j !== step)); });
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
  const hold = () => { deckHeld = true; clearTimeout(deckTimer); $('.deck-frames', deck).setAttribute('aria-live', 'polite'); };
  $('[data-deck-prev]').addEventListener('click', () => { hold(); goTo(step - 1); });
  $('[data-deck-next]').addEventListener('click', () => { hold(); goTo(step + 1); });
  listButtons.forEach((b, i) => b.addEventListener('click', () => { hold(); goTo(i); }));
  deck.addEventListener('pointerenter', () => { deckHeld = true; clearTimeout(deckTimer); });
  deck.addEventListener('pointerleave', () => { deckHeld = false; deckCycle(); });
  deck.addEventListener('focusin', hold);
  deck.addEventListener('keydown', e => {
    if (e.key === 'ArrowRight') { hold(); goTo(step + 1); }
    if (e.key === 'ArrowLeft') { hold(); goTo(step - 1); }
  });
  new IntersectionObserver(([e]) => {
    deckVisible = e.isIntersecting;
    if (deckVisible) frames.forEach(f => { f.loading = 'eager'; });
    deckCycle();
  }, { threshold: 0.4 }).observe(deck);
  goTo(0);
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
