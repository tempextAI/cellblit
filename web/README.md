# Playable Browser Demo (`web/`)

This directory contains a self-contained browser demonstration of `cellblit` compiled to WebAssembly (`wasm32-unknown-unknown`) and rendered inside a vendored copy of `@xterm/xterm` `6.0.0`. No runtime asset is loaded from an external CDN.

## What Runs in the Browser

The Rust crate in [`wasm-demo/`](wasm-demo/Cargo.toml) drives the actual `cellblit` rendering pipeline (`OptimizedBuffer` -> `BufferDiff` -> `AnsiWriter`) and input parser (`InputParser`) directly inside WebAssembly linear memory:

1. **3D Phong Scene:** CPU ray-traced sphere and checkered ground plane rendered as truecolor half-block (`▀`) cells with a movable key light and orbiting fill light.
2. **SurfaceStack Alpha Compositor:** Multi-layer Porter-Duff alpha blending over an animated wave backdrop with two draggable translucent glass panels.
3. **Markdown and Syntax Workbench:** Live CommonMark and GFM rendering (`MarkdownRenderer`) with quote bars, bordered tables, task glyphs, and highlighted Rust code blocks.
4. **Telemetry and Waveform:** Animated harmonic bars, pulse track, truecolor gradient strip, and live `BufferDiff` cell and byte counts.

## Controls

- `1`–`4` or `Tab`: switch scenes
- `WASD` or arrow keys: move the 3D key light, move compositor panels, scroll Markdown, or tune waveform gain and speed
- Mouse click, drag, and wheel: move the 3D key light or compositor panel, or scroll Markdown
- `t`: cycle palettes (`Dark Ink`, `Light Paper`, `Synthwave`, `High Contrast`)
- `v`: toggle live diff-cell highlight overlay
- `p`: toggle auto-play slideshow cycling all four live scenes every 6 seconds
- `Space`: pause or resume animation
- `r`: reset scene state

## Run Locally

Serve `web/` over HTTP so `fetch('./demo.wasm')` succeeds:

```bash
python3 -m http.server -d web 8080
```

Open `http://127.0.0.1:8080/` in a browser.

## Host on GitHub Pages

All asset URLs in `index.html` and `app.js` are relative (`./demo.wasm`, `./style.css`, `./app.js`, `./vendor/xterm/`), and `.nojekyll` prevents Jekyll from altering the WebAssembly or vendor files.

1. Place the static files (`index.html`, `style.css`, `app.js`, `demo.wasm`, `vendor/xterm/`, `.nojekyll`) at the root of an orphan `gh-pages` branch.
2. In GitHub **Settings -> Pages**, choose **Deploy from a branch**, select **`gh-pages`**, and select **`/ (root)`**.
3. GitHub Pages serves the interactive demo directly with zero build workflow and zero external CDNs.

## Rebuild `demo.wasm`

Requires the `wasm32-unknown-unknown` Rust target (`rustup target add wasm32-unknown-unknown`):

```bash
cargo build --manifest-path web/wasm-demo/Cargo.toml --target wasm32-unknown-unknown --release --target-dir target
cp target/wasm32-unknown-unknown/release/cellblit_web_demo.wasm web/demo.wasm
```

## Third-Party Attribution

`web/vendor/xterm/` contains `@xterm/xterm` `6.0.0` (MIT License). The license text is stored in [`vendor/xterm/LICENSE`](vendor/xterm/LICENSE) and recorded in [`NOTICE.md`](../NOTICE.md).
