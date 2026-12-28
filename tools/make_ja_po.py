#!/usr/bin/env python3
"""Build locale/ja.po from blurscape.pot + embedded Japanese translations."""

import os

HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

JA = {
    "Gaussian Blur": "ガウスぼかし",
    "Directional Blur": "方向ぼかし",
    "Zoom Blur": "拡大ぼかし",
    "Spin Blur": "回転ぼかし",
    "Cross Blur": "クロスぼかし",
    "Vector Blur": "ベクターぼかし",
    "Lens Blur": "レンズぼかし",
    "Bokeh Blur": "ボケぼかし",
    "Blur": "ぼかし",
    "Output": "出力",
    "Help": "ヘルプ",
    "Raster quality (DPI):": "ラスター品質 (DPI):",
    "96 (draft)": "96 (下書き)",
    "150": "150",
    "192 (default)": "192 (標準)",
    "300 (fine)": "300 (高画質)",
    "Dithering (anti-banding)": "ディザリング (バンディング防止)",
    "Language:": "言語:",
    "System default": "システム既定",
    "English": "英語",
    "Japanese": "日本語",
    "Radius (doc. units)": "半径 (ドキュメント単位)",
    "Length (doc. units)": "長さ (ドキュメント単位)",
    "Angle (deg)": "角度 (度)",
    "Angle (deg, 0 = horizontal)": "角度 (度、0 = 水平)",
    "Angle (deg, uniform/wave)": "角度 (度、均一/ウェーブ用)",
    "Falloff:": "減衰:",
    "Smooth": "滑らか",
    "Linear": "リニア",
    "Strength (%)": "強さ (%)",
    "Sweep (deg)": "回転角 (度)",
    "Samples (more = smoother)": "サンプル数 (多いほど滑らか)",
    "Center X (%)": "中心 X (%)",
    "Center Y (%)": "中心 Y (%)",
    "Streak axes (2 = cross, 4 = star)": "条数 (2 = 十字、4 = 星形)",
    "Field pattern:": "ベクトル場:",
    "Uniform": "均一",
    "Radial": "放射",
    "Tangential": "接線",
    "Swirl": "渦巻",
    "Wave": "ウェーブ",
    "Disk diameter (doc. units)": "ぼけ径 (ドキュメント単位)",
    "Edge softness (%)": "縁の柔らかさ (%)",
    "Aperture size (doc. units)": "絞り径 (ドキュメント単位)",
    "Aperture blades (0 = round)": "絞り羽根 (0 = 円形)",
    "Highlight boost (%)": "ハイライト強調 (%)",
    "Replace the selection with an aperture-bokeh raster image": "選択範囲をボケ味ラスター画像に置換",
    "Replace the selection with a cross/star-blurred raster image": "選択範囲をクロス/スターぼかしラスター画像に置換",
    "Replace the selection with a directionally blurred raster image": "選択範囲を方向ぼかしラスター画像に置換",
    "Replace the selection with a Gaussian-blurred raster image": "選択範囲をガウスぼかしラスター画像に置換",
    "Replace the selection with a defocused (lens) raster image": "選択範囲をデフォーカス(レンズ)ラスター画像に置換",
    "Replace the selection with a spin-blurred raster image": "選択範囲を回転ぼかしラスター画像に置換",
    "Replace the selection with a vector-field-blurred raster image": "選択範囲をベクターぼかしラスター画像に置換",
    "Replace the selection with a zoom-blurred raster image": "選択範囲を拡大ぼかしラスター画像に置換",
    "Renders the selection to a transparent PNG, applies an aperture bokeh blur (shaped highlights), then replaces the selection with the result. The original objects are deleted.": "選択範囲を透過PNGにレンダーし、ボケ味ぼかし(整形ハイライト)を適用して置換します。元オブジェクトは削除されます。",
    "Renders the selection to a transparent PNG, applies averaged motion blurs fanning out (cross/star streaks), then replaces the selection with the result. The original objects are deleted.": "選択範囲を透過PNGにレンダーし、放射状モーションぼかし(クロス/スター条痕)を適用して置換します。元オブジェクトは削除されます。",
    "Renders the selection to a transparent PNG, applies a directional (motion) blur, then replaces the selection with the result. The original objects are deleted.": "選択範囲を透過PNGにレンダーし、方向(モーション)ぼかしを適用して置換します。元オブジェクトは削除されます。",
    "Renders the selection to a transparent PNG, applies a Gaussian blur, then replaces the selection with the result. The original objects are deleted.": "選択範囲を透過PNGにレンダーし、ガウスぼかしを適用して置換します。元オブジェクトは削除されます。",
    "Renders the selection to a transparent PNG, applies a photographic defocus blur (soft-edged disk), then replaces the selection with the result. The original objects are deleted.": "選択範囲を透過PNGにレンダーし、写真デフォーカスぼかし(柔縁ディスク)を適用して置換します。元オブジェクトは削除されます。",
    "Renders the selection to a transparent PNG, applies a radial spin blur, then replaces the selection with the result. The original objects are deleted.": "選択範囲を透過PNGにレンダーし、放射スピンぼかしを適用して置換します。元オブジェクトは削除されます。",
    "Renders the selection to a transparent PNG, blurs along a vector field (uniform, radial, tangential, swirl, wave), then replaces the selection with the result. The original objects are deleted.": "選択範囲を透過PNGにレンダーし、ベクトル場(均一・放射・接線・渦巻・ウェーブ)に沿うぼかしを適用して置換します。元オブジェクトは削除されます。",
    "Renders the selection to a transparent PNG, applies a radial zoom blur, then replaces the selection with the result. The original objects are deleted.": "選択範囲を透過PNGにレンダーし、放射ズームぼかしを適用して置換します。元オブジェクトは削除されます。",
}


def esc(s):
    return s.replace("\\", "\\\\").replace('"', '\\"')


def main():
    pot = open(os.path.join(HERE, "locale", "blurscape.pot"),
               encoding="utf-8").read()
    msgids = []
    for chunk in pot.split("\n\n"):
        m = [ln for ln in chunk.splitlines() if ln.startswith('msgid "')]
        if m and m[0] != 'msgid ""':
            raw = m[0][7:-1]
            msgids.append(raw.encode().decode("unicode_escape"))
    missing = [m for m in msgids if m not in JA]
    # long help/tip sentences: prefix-match them
    out = [
        'msgid ""',
        'msgstr ""',
        '"Project-Id-Version: blurscape 1.0\\n"',
        '"Language: ja\\n"',
        '"Content-Type: text/plain; charset=UTF-8\\n"',
        '',
    ]
    for m in msgids:
        t = JA.get(m)
        if t is None:
            for prefix, trans in sorted(JA.items(), key=lambda kv: -len(kv[0])):
                if m.startswith(prefix) and len(prefix) > 20:
                    t = trans + m[len(prefix):]
                    break
        out.append(f'msgid "{esc(m)}"')
        out.append(f'msgstr "{esc(t or "")}"')
        out.append('')
    with open(os.path.join(HERE, "locale", "ja.po"), "w",
              encoding="utf-8") as fh:
        fh.write("\n".join(out))
    print(f"{len(msgids)} entries, exact: {sum(1 for m in msgids if m in JA)}, "
          f"missing: {len(missing)}")
    for m in missing:
        print("  MISSING:", m[:80])


if __name__ == "__main__":
    main()
