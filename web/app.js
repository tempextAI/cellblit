'use strict';

(function () {
  const THEME_NAMES = ['Dark Ink', 'Light Paper', 'Synthwave', 'High Contrast'];
  const XTERM_THEMES = [
    { background: '#100f0f', foreground: '#ecebe4', cursor: '#3aa99f' },
    { background: '#f7f6f2', foreground: '#181817', cursor: '#2a8f86' },
    { background: '#120d21', foreground: '#f1eaff', cursor: '#36f9f6' },
    { background: '#000000', foreground: '#ffffff', cursor: '#00ffff' },
  ];

  const host = document.getElementById('terminal');
  const banner = document.getElementById('status-banner');
  const statFrame = document.getElementById('stat-frame');
  const statDiff = document.getElementById('stat-diff');
  const statBytes = document.getElementById('stat-bytes');
  const statFps = document.getElementById('stat-fps');
  const sceneButtons = Array.from(document.querySelectorAll('.scene-btn'));
  const btnTheme = document.getElementById('btn-theme');
  const btnDiff = document.getElementById('btn-diff');
  const btnSlideshow = document.getElementById('btn-slideshow');
  const btnPause = document.getElementById('btn-pause');
  const btnReset = document.getElementById('btn-reset');
  const SLIDESHOW_INTERVAL_MS = 6000;
  let slideshowEnabled = false;
  let slideshowElapsedMs = 0;

  function showError(message) {
    banner.textContent = message;
    banner.hidden = false;
  }

  async function loadWasmModule(url) {
    const response = await fetch(url);
    if (!response.ok) {
      throw new Error('HTTP ' + response.status + ' while loading ' + url);
    }
    const contentType = response.headers.get('content-type') || '';
    const mimeType = contentType.split(';')[0].trim().toLowerCase();
    if (typeof WebAssembly.instantiateStreaming === 'function' && mimeType === 'application/wasm') {
      const streamed = await WebAssembly.instantiateStreaming(response, {});
      return streamed.instance;
    }
    if (typeof WebAssembly.instantiateStreaming === 'function' && mimeType !== 'application/wasm') {
      console.warn(
        'loadWasmModule: streaming instantiation skipped for ' +
          url +
          ' (Content-Type: ' +
          (contentType || 'missing') +
          '); using ArrayBuffer instantiation.',
      );
    }
    const bytes = await response.arrayBuffer();
    const result = await WebAssembly.instantiate(bytes, {});
    return result.instance;
  }

  function computeGridSize(container, cellW, cellH) {
    const rect = container.getBoundingClientRect();
    const cols = Math.max(40, Math.min(200, Math.floor((rect.width - 8) / cellW)));
    const rows = Math.max(16, Math.min(72, Math.floor((rect.height - 8) / cellH)));
    return { cols, rows };
  }

  async function start() {
    if (typeof window.Terminal !== 'function') {
      showError('Vendored xterm.js did not load. Serve web/ over HTTP (python3 -m http.server -d web 8080).');
      return;
    }

    let instance;
    try {
      instance = await loadWasmModule('./demo.wasm');
    } catch (err) {
      showError('Could not load ./demo.wasm (' + err.message + '). Serve this directory over HTTP (for example: python3 -m http.server 8080) or rebuild demo.wasm for wasm32-unknown-unknown.');
      return;
    }

    const wasm = instance.exports;
    const encoder = new TextEncoder();
    const decoder = new TextDecoder('utf-8');

    const term = new window.Terminal({
      cols: 100,
      rows: 30,
      fontFamily: 'ui-monospace, "SF Mono", Menlo, Consolas, monospace',
      fontSize: 13,
      lineHeight: 1.0,
      convertEol: false,
      cursorBlink: false,
      scrollback: 0,
      allowProposedApi: false,
      theme: XTERM_THEMES[0],
    });
    term.open(host);

    // Enable SGR mouse reporting (press, drag, wheel) inside xterm.js.
    term.write('\x1b[?1000h\x1b[?1002h\x1b[?1006h\x1b[?25l');

    let cellWidth = 8;
    let cellHeight = 16;
    function measureCell() {
      const dims = term._core && term._core._renderService && term._core._renderService.dimensions;
      if (dims && dims.css && dims.css.cell && dims.css.cell.width > 0 && dims.css.cell.height > 0) {
        cellWidth = dims.css.cell.width;
        cellHeight = dims.css.cell.height;
      }
    }

    function flushAnsi() {
      const len = wasm.demo_ansi_len();
      if (len === 0) {
        return;
      }
      const ptr = wasm.demo_ansi_ptr();
      const view = new Uint8Array(wasm.memory.buffer, ptr, len);
      term.write(decoder.decode(view));
    }

    function syncControls() {
      const activeScene = wasm.demo_scene();
      for (const btn of sceneButtons) {
        btn.classList.toggle('active', Number(btn.dataset.scene) === activeScene);
      }
      const themeIdx = wasm.demo_theme() % THEME_NAMES.length;
      btnTheme.textContent = 'Theme: ' + THEME_NAMES[themeIdx];
      term.options.theme = XTERM_THEMES[themeIdx];

      const diffOn = wasm.demo_diff_overlay() !== 0;
      btnDiff.textContent = 'Diff Highlight: ' + (diffOn ? 'On' : 'Off');
      btnDiff.classList.toggle('active', diffOn);

      if (btnSlideshow) {
        btnSlideshow.textContent = 'Slideshow: ' + (slideshowEnabled ? 'On' : 'Off');
        btnSlideshow.classList.toggle('active', slideshowEnabled);
        btnSlideshow.setAttribute('aria-pressed', slideshowEnabled ? 'true' : 'false');
      }

      const paused = wasm.demo_is_paused() !== 0;
      btnPause.textContent = paused ? 'Resume' : 'Pause';
      btnPause.classList.toggle('active', paused);

      statFrame.textContent = String(wasm.demo_frame());
      statDiff.textContent = String(wasm.demo_diff_cells());
      statBytes.textContent = wasm.demo_ansi_bytes() + ' B';
    }

    function sendInputString(data) {
      const encoded = encoder.encode(data);
      const cap = wasm.demo_input_cap();
      const count = Math.min(encoded.length, cap);
      if (count === 0) {
        return;
      }
      const ptr = wasm.demo_input_ptr();
      const target = new Uint8Array(wasm.memory.buffer, ptr, count);
      target.set(encoded.subarray(0, count));
      wasm.demo_submit_input(count);
      flushAnsi();
      syncControls();
    }

    measureCell();
    const initial = computeGridSize(host, cellWidth, cellHeight);
    term.resize(initial.cols, initial.rows);
    wasm.demo_init(initial.cols, initial.rows);
    flushAnsi();
    syncControls();
    term.focus();

    term.onData(function (data) {
      if (data === 'p' || data === 'P') {
        slideshowEnabled = !slideshowEnabled;
        slideshowElapsedMs = 0;
        syncControls();
        return;
      }
      sendInputString(data);
    });

    for (const btn of sceneButtons) {
      btn.addEventListener('click', function () {
        slideshowEnabled = false;
        slideshowElapsedMs = 0;
        wasm.demo_set_scene(Number(btn.dataset.scene));
        flushAnsi();
        syncControls();
        term.focus();
      });
    }

    if (btnSlideshow) {
      btnSlideshow.addEventListener('click', function () {
        slideshowEnabled = !slideshowEnabled;
        slideshowElapsedMs = 0;
        syncControls();
        term.focus();
      });
    }

    btnTheme.addEventListener('click', function () {
      wasm.demo_cycle_theme();
      flushAnsi();
      syncControls();
      term.focus();
    });

    btnDiff.addEventListener('click', function () {
      wasm.demo_toggle_diff_overlay();
      flushAnsi();
      syncControls();
      term.focus();
    });

    btnPause.addEventListener('click', function () {
      wasm.demo_toggle_pause();
      flushAnsi();
      syncControls();
      term.focus();
    });

    btnReset.addEventListener('click', function () {
      slideshowElapsedMs = 0;
      wasm.demo_reset();
      flushAnsi();
      syncControls();
      term.focus();
    });

    if (typeof ResizeObserver === 'function') {
      const observer = new ResizeObserver(function () {
        measureCell();
        const next = computeGridSize(host, cellWidth, cellHeight);
        if (next.cols !== term.cols || next.rows !== term.rows) {
          term.resize(next.cols, next.rows);
          wasm.demo_resize(next.cols, next.rows);
          flushAnsi();
          syncControls();
        }
      });
      observer.observe(host);
    }

    let lastTime = performance.now();
    let fpsFrames = 0;
    let fpsClock = lastTime;

    function frameLoop(now) {
      const dt = now - lastTime;
      if (dt >= 33.0) {
        lastTime = now;
        if (slideshowEnabled && wasm.demo_is_paused() === 0) {
          slideshowElapsedMs += dt;
          if (slideshowElapsedMs >= SLIDESHOW_INTERVAL_MS) {
            slideshowElapsedMs = 0;
            const nextScene = (wasm.demo_scene() + 1) % sceneButtons.length;
            wasm.demo_set_scene(nextScene);
            flushAnsi();
            syncControls();
          }
        }
        wasm.demo_tick(dt);
        flushAnsi();
        statFrame.textContent = String(wasm.demo_frame());
        statDiff.textContent = String(wasm.demo_diff_cells());
        statBytes.textContent = wasm.demo_ansi_bytes() + ' B';
        fpsFrames += 1;
        if (now - fpsClock >= 500) {
          const fps = Math.round((fpsFrames * 1000) / (now - fpsClock));
          statFps.textContent = String(fps);
          fpsFrames = 0;
          fpsClock = now;
        }
      }
      window.requestAnimationFrame(frameLoop);
    }

    window.requestAnimationFrame(frameLoop);
  }

  start();
})();
