# Notices

CellBlit (`cellblit`) is a Tempext Corporation Rust terminal rendering engine. Required third-party and upstream MIT notices are preserved below and under `third-party-notices/`.

Copyright (c) 2026 Tempext Corporation (`no-reply@tempext.com`).

This repository preserves required MIT attribution and verbatim upstream license texts under `third-party-notices/`. Tempext Corporation's additions and derivative work (core renderer architecture, terminal capabilities, Unicode/grapheme engine, streaming Markdown, in-tree Kitty/Sixel graphics, and retained UI) are governed by root `LICENSE` (`Apache-2.0`); upstream and vendored third-party components retain their own licenses below.

| Upstream / Vendored Project | Source | Verbatim Notice |
| --- | --- | --- |
| OpenCode / `opentui_rust` lineage | `https://github.com/Dicklesworthstone/opentui_rust` | `third-party-notices/opencode-opentui-rust-MIT.txt` |
| `anomalyco/opentui` (acceptance demos & parity reference, `v0.9.19` / `56d37916`) | `https://github.com/anomalyco/opentui` | `third-party-notices/opentui-MIT.txt` |
| `@xterm/xterm` `6.0.0` (`web/vendor/xterm/`) | `https://github.com/xtermjs/xterm.js` | `third-party-notices/xterm-MIT.txt` (`web/vendor/xterm/LICENSE`) |

## OpenCode / `opentui_rust` lineage

OpenCode-derived portions retain the applicable MIT license notice below (verbatim copy in `third-party-notices/opencode-opentui-rust-MIT.txt`):

MIT License

Copyright (c) OpenCode / opentui_rust contributors and derived-work contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## Technique references

The following are original Tempext implementations whose design was informed by reading `aymanbagabas/uncurses` (MIT). No code was copied.

- Scroll detection in the diff renderer (`src/renderer/scroll.rs`): hash-matched unique rows grown into hunks, applied as a DECSTBM-bracketed `SU`/`SD` with a repaint fallback.
- Byte-cost cursor planning in `AnsiWriter::move_cursor` (`src/ansi/output.rs`).
- The chunk-boundary-invariant input decoder harness (`tests/input_chunk_invariance.rs`).

The following is an original Tempext implementation whose design was informed by reading the `shot/mosaic` package of `Gaurav-Gosain/tuios` at commit `e852024` (MIT, Copyright (c) 2025 Gaurav Gosain). No code was copied.

- Least-error block drawing in `OptimizedBuffer::draw_block_buffer` (`src/buffer/pixel_block.rs`): each cell's sub-pixel split is chosen by the least OKLab colour error, over half, quadrant, sextant and octant grids.

## Acceptance demonstration source

MIT License

Copyright (c) 2025 opentui

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## Vendored browser terminal (`web/vendor/xterm/`)

The playable browser demo in `web/` vendors `@xterm/xterm` version `6.0.0`
(`https://github.com/xtermjs/xterm.js`, MIT License; full text also stored in
`web/vendor/xterm/LICENSE`):

MIT License

Copyright (c) 2017-2019, The xterm.js authors (https://github.com/xtermjs/xterm.js)
Copyright (c) 2014-2016, SourceLair Private Company (https://www.sourcelair.com)
Copyright (c) 2012-2013, Christopher Jeffrey (https://github.com/chjj/)

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.

