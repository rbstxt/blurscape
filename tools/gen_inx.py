#!/usr/bin/env python3
"""Generate the 8 Blurscape .inx frontends from one spec (consistency)."""

import os

HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

OUTPUT_PAGE = """    <page name="output" gui-text="Output">
      <param name="dpi" type="optiongroup" appearance="radio" gui-text="Raster quality (DPI):">
        <option value="96">96 (draft)</option>
        <option value="150">150</option>
        <option value="192">192 (default)</option>
        <option value="300">300 (fine)</option>
      </param>
      <param name="dither" type="float" min="0" max="3" gui-text="Dithering (anti-banding)">0.5</param>
      <param name="lang" type="optiongroup" appearance="combo" gui-text="Language:">
        <option value="auto">System default</option>
        <option value="en">English</option>
        <option value="ja">Japanese</option>
      </param>
    </page>"""

PROFILE = """      <param name="profile" type="optiongroup" appearance="combo" gui-text="Falloff:">
        <option value="smooth">Smooth</option>
        <option value="linear">Linear</option>
      </param>"""

CENTER = """      <param name="centerx" type="float" min="0" max="100" gui-text="Center X (%)">50.0</param>
      <param name="centery" type="float" min="0" max="100" gui-text="Center Y (%)">50.0</param>"""

SAMPLES = """      <param name="samples" type="int" min="2" max="500" gui-text="Samples (more = smoother)">50</param>"""

MODES = [
    {
        "file": "blurscape-gaussian.inx",
        "id": "org.blurscape.gaussian",
        "name": "Gaussian Blur",
        "tip": "Replace the selection with a Gaussian-blurred raster image",
        "mode": "gaussian",
        "help": "Renders the selection to a transparent PNG, applies a Gaussian blur, then replaces the selection with the result. The original objects are deleted.",
        "page": """      <param name="radius" type="float" min="0" max="200" gui-text="Radius (doc. units)">5.0</param>""",
    },
    {
        "file": "blurscape-directional.inx",
        "id": "org.blurscape.directional",
        "name": "Directional Blur",
        "tip": "Replace the selection with a directionally blurred raster image",
        "mode": "motion",
        "help": "Renders the selection to a transparent PNG, applies a directional (motion) blur, then replaces the selection with the result. The original objects are deleted.",
        "page": """      <param name="length" type="float" min="0" max="500" gui-text="Length (doc. units)">20.0</param>
      <param name="angle" type="float" min="-360" max="360" gui-text="Angle (deg, 0 = horizontal)">0.0</param>
""" + PROFILE,
    },
    {
        "file": "blurscape-zoom.inx",
        "id": "org.blurscape.zoom",
        "name": "Zoom Blur",
        "tip": "Replace the selection with a zoom-blurred raster image",
        "mode": "zoom",
        "help": "Renders the selection to a transparent PNG, applies a radial zoom blur, then replaces the selection with the result. The original objects are deleted.",
        "page": """      <param name="zoom" type="float" min="0" max="150" gui-text="Strength (%)">25.0</param>
""" + SAMPLES + "\n" + CENTER + "\n" + PROFILE,
    },
    {
        "file": "blurscape-spin.inx",
        "id": "org.blurscape.spin",
        "name": "Spin Blur",
        "tip": "Replace the selection with a spin-blurred raster image",
        "mode": "spin",
        "help": "Renders the selection to a transparent PNG, applies a radial spin blur, then replaces the selection with the result. The original objects are deleted.",
        "page": """      <param name="spin" type="float" min="0" max="360" gui-text="Sweep (deg)">30.0</param>
""" + SAMPLES + "\n" + CENTER + "\n" + PROFILE,
    },
    {
        "file": "blurscape-cross.inx",
        "id": "org.blurscape.cross",
        "name": "Cross Blur",
        "tip": "Replace the selection with a cross/star-blurred raster image",
        "mode": "cross",
        "help": "Renders the selection to a transparent PNG, applies averaged motion blurs fanning out (cross/star streaks), then replaces the selection with the result. The original objects are deleted.",
        "page": """      <param name="length" type="float" min="0" max="500" gui-text="Length (doc. units)">20.0</param>
      <param name="angle" type="float" min="-360" max="360" gui-text="Angle (deg)">0.0</param>
      <param name="arms" type="int" min="1" max="6" gui-text="Streak axes (2 = cross, 4 = star)">2</param>
""" + PROFILE,
    },
    {
        "file": "blurscape-vector.inx",
        "id": "org.blurscape.vector",
        "name": "Vector Blur",
        "tip": "Replace the selection with a vector-field-blurred raster image",
        "mode": "vector",
        "help": "Renders the selection to a transparent PNG, blurs along a vector field (uniform, radial, tangential, swirl, wave), then replaces the selection with the result. The original objects are deleted.",
        "page": """      <param name="pattern" type="optiongroup" appearance="combo" gui-text="Field pattern:">
        <option value="uniform">Uniform</option>
        <option value="radial">Radial</option>
        <option value="tangential">Tangential</option>
        <option value="swirl">Swirl</option>
        <option value="wave">Wave</option>
      </param>
      <param name="length" type="float" min="0" max="500" gui-text="Length (doc. units)">20.0</param>
      <param name="angle" type="float" min="-360" max="360" gui-text="Angle (deg, uniform/wave)">0.0</param>
""" + SAMPLES + "\n" + CENTER + "\n" + PROFILE,
    },
    {
        "file": "blurscape-lens.inx",
        "id": "org.blurscape.lens",
        "name": "Lens Blur",
        "tip": "Replace the selection with a defocused (lens) raster image",
        "mode": "lens",
        "help": "Renders the selection to a transparent PNG, applies a photographic defocus blur (soft-edged disk), then replaces the selection with the result. The original objects are deleted.",
        "page": """      <param name="diameter" type="float" min="0" max="300" gui-text="Disk diameter (doc. units)">30.0</param>
      <param name="softness" type="float" min="0" max="100" gui-text="Edge softness (%)">50.0</param>""",
    },
    {
        "file": "blurscape-bokeh.inx",
        "id": "org.blurscape.bokeh",
        "name": "Bokeh Blur",
        "tip": "Replace the selection with an aperture-bokeh raster image",
        "mode": "bokeh",
        "help": "Renders the selection to a transparent PNG, applies an aperture bokeh blur (shaped highlights), then replaces the selection with the result. The original objects are deleted.",
        "page": """      <param name="diameter" type="float" min="0" max="300" gui-text="Aperture size (doc. units)">30.0</param>
      <param name="blades" type="int" min="0" max="9" gui-text="Aperture blades (0 = round)">0</param>
      <param name="highlights" type="float" min="0" max="200" gui-text="Highlight boost (%)">80.0</param>""",
    },
]

TEMPLATE = """<?xml version="1.0" encoding="UTF-8"?>
<inkscape-extension xmlns="http://www.inkscape.org/namespace/inkscape/extension" translationdomain="blurscape">
  <name>{name}</name>
  <id>{id}</id>

  <param name="mode" type="string" gui-hidden="true">{mode}</param>
  <param name="tab" type="notebook">
    <page name="blur" gui-text="Blur">
{page}
    </page>
{output}
    <page name="help" gui-text="Help">
      <label>{help}</label>
    </page>
  </param>

  <effect needs-live-preview="true">
    <object-type>all</object-type>
    <effects-menu>
      <submenu name="Blurscape"/>
    </effects-menu>
    <menu-tip>{tip}</menu-tip>
  </effect>

  <script>
    <command location="inx">blurscape</command>
  </script>
</inkscape-extension>
"""


def main():
    for spec in MODES:
        text = TEMPLATE.format(
            name=spec["name"],
            id=spec["id"],
            mode=spec["mode"],
            page=spec["page"],
            output=OUTPUT_PAGE,
            help=spec["help"],
            tip=spec["tip"],
        )
        path = os.path.join(HERE, "inx", spec["file"])
        with open(path, "w", encoding="utf-8") as fh:
            fh.write(text)
        print("wrote", spec["file"])


if __name__ == "__main__":
    main()
