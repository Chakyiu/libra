/* Libra — shared shell behaviour: theme, sidebar, citation↔rail linking */

(function () {
  'use strict';

  var THEME_KEY = 'libra:theme';
  var PALETTE_KEY = 'libra:palette';
  var SIDEBAR_KEY = 'libra:sidebar';
  var DARK = '(prefers-color-scheme: dark)';

  /* ── theme ─────────────────────────────────────────────── */

  function readTheme() {
    try {
      var raw = localStorage.getItem(THEME_KEY) || 'light';
      return raw === 'dark' || raw === 'system' ? raw : 'light';
    } catch (e) { return 'light'; }
  }

  function readPalette() {
    try { return localStorage.getItem(PALETTE_KEY) === 'github' ? 'github' : 'paper'; } catch (e) { return 'paper'; }
  }

  function resolvedTheme(mode) {
    if (mode === 'system') return window.matchMedia(DARK).matches ? 'dark' : 'light';
    return mode === 'dark' ? 'dark' : 'light';
  }

  function themeLabel(resolved, palette) {
    var appearance = resolved === 'dark' ? 'Dark' : 'Light';
    return palette === 'github' ? 'GitHub · ' + appearance : appearance;
  }

  function applyTheme(mode, palette) {
    var pref = mode || readTheme();
    var pal = palette || readPalette();
    var resolved = resolvedTheme(pref);
    document.documentElement.dataset.theme = resolved;
    document.documentElement.dataset.themePref = pref;
    document.documentElement.dataset.palette = pal;
    document.querySelectorAll('[data-theme-label]').forEach(function (el) {
      el.textContent = themeLabel(resolved, pal);
    });
    document.querySelectorAll('[data-theme-icon]').forEach(function (el) {
      el.hidden = el.dataset.themeIcon !== resolved;
    });
    document.querySelectorAll('[data-theme-menu]').forEach(function (wrap) {
      wrap.querySelectorAll('[data-theme-set]').forEach(function (btn) {
        var on = btn.dataset.themeSet === pref;
        btn.setAttribute('aria-checked', String(on));
        btn.setAttribute('aria-pressed', String(on));
        var mark = btn.querySelector('[data-theme-check]');
        if (mark) mark.hidden = !on;
      });
      wrap.querySelectorAll('[data-palette-set]').forEach(function (btn) {
        var on = btn.dataset.paletteSet === pal;
        btn.setAttribute('aria-checked', String(on));
        btn.setAttribute('aria-pressed', String(on));
        var mark = btn.querySelector('[data-theme-check]');
        if (mark) mark.hidden = !on;
      });
      var trigger = wrap.querySelector('[data-theme-menu-btn]');
      if (trigger) trigger.setAttribute('aria-label', 'Theme: ' + themeLabel(resolved, pal));
    });
    var themeSeg = document.getElementById('themeSeg');
    if (themeSeg) {
      themeSeg.querySelectorAll('button').forEach(function (b) {
        b.setAttribute('aria-pressed', String(b.dataset.mode === pref));
      });
    }
    var paletteSeg = document.getElementById('paletteSeg');
    if (paletteSeg) {
      paletteSeg.querySelectorAll('button').forEach(function (b) {
        b.setAttribute('aria-pressed', String(b.dataset.palette === pal));
      });
    }
  }

  function writeTheme(mode) {
    try { localStorage.setItem(THEME_KEY, mode); } catch (e) { /* private mode */ }
    applyTheme(mode, readPalette());
  }

  function writePalette(palette) {
    var pal = palette === 'github' ? 'github' : 'paper';
    try { localStorage.setItem(PALETTE_KEY, pal); } catch (e) { /* private mode */ }
    applyTheme(readTheme(), pal);
  }

  window.LibraTheme = { set: writeTheme, get: readTheme, setPalette: writePalette, getPalette: readPalette, apply: applyTheme };

  function closeMenus(except) {
    document.querySelectorAll('[data-theme-menu]').forEach(function (wrap) {
      if (wrap === except) return;
      var btn = wrap.querySelector('[data-theme-menu-btn]');
      var menu = wrap.querySelector('[role="menu"]');
      if (btn) btn.setAttribute('aria-expanded', 'false');
      if (menu) menu.hidden = true;
    });
  }

  function bindThemeMenus() {
    document.querySelectorAll('[data-theme-menu]').forEach(function (wrap) {
      var btn = wrap.querySelector('[data-theme-menu-btn]');
      var menu = wrap.querySelector('[role="menu"]');
      if (!btn || !menu) return;
      btn.addEventListener('click', function (e) {
        e.stopPropagation();
        var open = btn.getAttribute('aria-expanded') !== 'true';
        closeMenus(open ? wrap : null);
        btn.setAttribute('aria-expanded', String(open));
        menu.hidden = !open;
      });
      menu.addEventListener('click', function (e) {
        var themeBtn = e.target.closest('[data-theme-set]');
        var paletteBtn = e.target.closest('[data-palette-set]');
        if (themeBtn) writeTheme(themeBtn.dataset.themeSet);
        if (paletteBtn) writePalette(paletteBtn.dataset.paletteSet);
        if (themeBtn || paletteBtn) {
          btn.setAttribute('aria-expanded', 'false');
          menu.hidden = true;
        }
      });
    });
    document.addEventListener('click', function () { closeMenus(); });
    document.addEventListener('keydown', function (e) {
      if (e.key === 'Escape') closeMenus();
    });
  }

  /* ── sidebar ───────────────────────────────────────────── */

  function setSidebar(state) {
    var app = document.querySelector('.app');
    if (!app) return;
    app.dataset.sidebar = state;
    try { localStorage.setItem(SIDEBAR_KEY, state); } catch (e) { /* ignore */ }
    document.querySelectorAll('[data-sidebar-toggle]').forEach(function (btn) {
      btn.setAttribute('aria-expanded', String(state !== 'collapsed'));
      btn.title = state === 'collapsed' ? 'Show threads  [' : 'Hide threads  [';
    });
  }

  /* ── citation ↔ rail ───────────────────────────────────── */

  function railFor(ref) {
    return document.querySelector('.source[data-ref="' + ref + '"]');
  }

  function light(ref, on) {
    var card = railFor(ref);
    if (card) card.classList.toggle('is-lit', on);
    document.querySelectorAll('.cite[data-ref="' + ref + '"]').forEach(function (c) {
      c.classList.toggle('is-lit', on);
    });
  }

  /* scroll the rail by hand — scrollIntoView breaks the embedded preview */
  function revealInRail(ref) {
    var card = railFor(ref);
    var scroller = document.querySelector('.rail__scroll');
    if (!card || !scroller) return;
    var top = card.offsetTop - scroller.clientHeight / 2 + card.offsetHeight / 2;
    var max = scroller.scrollHeight - scroller.clientHeight;
    scroller.scrollTo({ top: Math.max(0, Math.min(top, max)), behavior: 'smooth' });
  }

  function bindCitations(root) {
    (root || document).querySelectorAll('.cite').forEach(function (cite) {
      if (cite.dataset.bound) return;
      cite.dataset.bound = '1';
      var ref = cite.dataset.ref;
      cite.addEventListener('mouseenter', function () { light(ref, true); });
      cite.addEventListener('mouseleave', function () { light(ref, false); });
      cite.addEventListener('focus', function () { light(ref, true); });
      cite.addEventListener('blur', function () { light(ref, false); });
      cite.addEventListener('click', function (e) {
        e.preventDefault();
        revealInRail(ref);
        light(ref, true);
        window.setTimeout(function () { light(ref, false); }, 1600);
      });
    });
  }

  window.LibraCitations = { bind: bindCitations, reveal: revealInRail };

  /* ── rail filters ──────────────────────────────────────── */

  function bindRailFilters() {
    var group = document.querySelector('[data-rail-filters]');
    if (!group) return;
    var count = document.querySelector('[data-rail-count]');
    group.addEventListener('click', function (e) {
      var chip = e.target.closest('.chip');
      if (!chip) return;
      group.querySelectorAll('.chip').forEach(function (c) {
        c.setAttribute('aria-pressed', String(c === chip));
      });
      var kind = chip.dataset.kind;
      var shown = 0;
      document.querySelectorAll('.source').forEach(function (card) {
        var match = kind === 'all' || card.dataset.kind === kind;
        card.hidden = !match;
        if (match) shown++;
      });
      if (count) count.textContent = shown + (shown === 1 ? ' source' : ' sources');
    });
  }

  /* ── composer ──────────────────────────────────────────── */

  function bindComposer() {
    document.querySelectorAll('.composer textarea').forEach(function (ta) {
      function grow() {
        ta.style.height = 'auto';
        ta.style.height = Math.min(ta.scrollHeight, 140) + 'px';
      }
      ta.addEventListener('input', grow);
      grow();
    });
  }

  /* ── boot ──────────────────────────────────────────────── */

  document.addEventListener('DOMContentLoaded', function () {
    applyTheme(readTheme(), readPalette());
    window.matchMedia(DARK).addEventListener('change', function () {
      if (readTheme() === 'system') applyTheme('system', readPalette());
    });

    var saved = 'expanded';
    try { saved = localStorage.getItem(SIDEBAR_KEY) || 'expanded'; } catch (e) { /* ignore */ }
    if (document.querySelector('.app')) setSidebar(saved);

    bindThemeMenus();

    var paletteSeg = document.getElementById('paletteSeg');
    if (paletteSeg) {
      paletteSeg.addEventListener('click', function (e) {
        var b = e.target.closest('button');
        if (!b) return;
        writePalette(b.dataset.palette);
      });
    }

    document.querySelectorAll('[data-sidebar-toggle]').forEach(function (btn) {
      btn.addEventListener('click', function () {
        var app = document.querySelector('.app');
        setSidebar(app.dataset.sidebar === 'collapsed' ? 'expanded' : 'collapsed');
      });
    });

    bindCitations();
    bindRailFilters();
    bindComposer();

    document.addEventListener('keydown', function (e) {
      var typing = /^(INPUT|TEXTAREA|SELECT)$/.test(document.activeElement.tagName);
      if (e.key === '/' && !typing) {
        var box = document.querySelector('.composer textarea, [data-ask-input]');
        if (box) { e.preventDefault(); box.focus(); }
      }
      if (e.key === '[' && !typing && document.querySelector('.app')) {
        var app = document.querySelector('.app');
        setSidebar(app.dataset.sidebar === 'collapsed' ? 'expanded' : 'collapsed');
      }
    });
  });
})();
