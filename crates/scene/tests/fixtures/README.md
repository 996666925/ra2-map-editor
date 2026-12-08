# Native translucent blitter controls

`translucent_blitter.json` is a data-only subset of VERA20k's
`tools/procedural_drawing_oracle/translucent_blitter_a.json` at `1e8139d3c58bd43dedc072427c89d86930ff559c`.
The JSON records the full source URL and SHA-256 for provenance. Upstream
copyright and GPL-3.0-only with additional GPLv3 Section 7 terms apply; see
[1e8139d3c58bd43dedc072427c89d86930ff559c legal notice](https://github.com/YuriPlanet/vera20k/blob/1e8139d3c58bd43dedc072427c89d86930ff559c/LEGAL.md) and
[license](https://github.com/YuriPlanet/vera20k/blob/1e8139d3c58bd43dedc072427c89d86930ff559c/LICENSE-GPL).

All 600 rows consumed by the editor regression are retained: `plain1`, `shp`,
zero displacement, nonzero index, `prior_depths[0] > 4096`, selector 2/4/6.
Only the fields used by the assertion are copied: selector, input RGB, raw
background word, and expected `colors[0]`. No rasterizer implementation is copied.

When upgrading the engine, compare these controls with the new upstream corpus
and update their provenance deliberately. Tests use this local fixture and do
not depend on Cargo's cache layout or an engine submodule.
