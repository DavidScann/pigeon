"""Write every version of the Pigeon mark from one set of shapes. Run it after changing a shape.

Android's launcher icon and its one-color layer, PigeonView's table, SVGs, and an Icon Composer folder for iOS.
"""
import json
from pathlib import Path
import shutil

ROOT = Path(__file__).resolve().parents[2]
GROUND = "#22314A"
SCALE, CENTER, AT = 0.9, (53, 46.5), 54  # drawn space -> the middle of the 108 unit icon
RING, PUPIL = (76, 39.6, 2.3), (76, 39.6, 1.1)

# Back to front. A part is a layer of its own on iOS.
PARTS = {
    "far-wing": [("#A9C3DB", (55, 46), (66, 44), (70, 20), (61, 27)), ("#94B2CE", (55, 46), (61, 27), (56, 33))],
    "body": [
        ("#C9DAEA", (37, 57), (17, 58), (19, 66)), ("#E6EEF6", (37, 57), (19, 66), (25, 73)),
        ("#B5CCE0", (37, 57), (25, 73), (42, 68)), ("#F4F8FB", (37, 57), (50, 46), (60, 60), (42, 68)),
        ("#C9DAEA", (42, 68), (60, 60), (58, 75)), ("#DCE7F1", (60, 60), (75, 65), (58, 75)),
        ("#DCE7F1", (50, 46), (65, 42), (60, 60)), ("#FFFFFF", (65, 42), (68, 35), (75, 33), (78, 47)),
        ("#E6EEF6", (75, 33), (81, 37), (82, 43), (78, 47))],
    "neck": [
        ("#5FB9A2", (65, 42), (60, 60), (71, 53)), ("#A78BC9", (60, 60), (71, 53), (79, 55), (75, 65)),
        ("#8AD0BD", (65, 42), (71, 53), (79, 55), (78, 47)), ("#F2A65A", (82, 40), (88, 45), (80.5, 45.5)),
        ("#FFFFFF", (81.4, 38.6), (84.4, 42), (81, 43))],
    "near-wing": [
        ("#FFFFFF", (42, 56), (61, 51), (53, 33), (35, 37)), ("#E6EEF6", (35, 37), (53, 33), (47, 22), (33, 13)),
        ("#C9DAEA", (35, 37), (33, 13), (23, 28)), ("#D5E2EE", (42, 56), (35, 37), (23, 28), (28, 43)),
        ("#5B82A8", (37.4, 41.5), (54.6, 38.4), (56, 41.4), (38.4, 45)),
        ("#5B82A8", (39.4, 48.2), (57.6, 44.8), (58.8, 47.6), (40.4, 51.6))],
}
# Open and closed lines, for one color.
LINES = [
    (True, (42, 56), (61, 51), (53, 33), (47, 22), (33, 13), (23, 28), (28, 43)),
    (False, (38, 52.4), (37, 57), (17, 58), (19, 66), (25, 73), (42, 68), (58, 75), (75, 65), (79, 55), (78, 47),
     (82, 43), (81, 37), (75, 33), (68, 35), (65, 42), (58.2, 44.6)),
    (False, (55.8, 39), (57.5, 32), (62, 27), (70, 20), (66.4, 39)),
    (False, (81.8, 39.8), (88, 45), (80.6, 45)),
    (False, (65, 42), (71, 52), (78.8, 53)),
    (False, (39.5, 42.4), (50.5, 40.2)),
    (False, (41.8, 49.2), (53, 46.9)),
]
WIDTH = 1.9


def place(point, size=108):
    return tuple(round((AT + (v - c) * SCALE) * size / 108, 2) for v, c in zip(point, CENTER))


def d(points, closed=True, size=108):
    return "M" + " L".join("%g,%g" % place(p, size) for p in points) + (" Z" if closed else "")


def dot(circle, size=108):
    x, y = place(circle[:2], size)
    r = round(circle[2] * SCALE * size / 108, 2)
    return f"M{x - r:g},{y:g} a{r:g},{r:g} 0 1 0 {2 * r:g},0 a{r:g},{r:g} 0 1 0 {-2 * r:g},0 Z"


def fills(name, size=108):
    out = [(color, d(points, size=size)) for color, *points in PARTS[name]]
    return out + ([("#F27B35", dot(RING, size)), ("#1D232C", dot(PUPIL, size))] if name == "neck" else [])


def vector(note, body):
    return f'''<?xml version="1.0" encoding="utf-8"?>
<!-- {note} Written by tools/brand/pigeon.py. -->
<vector xmlns:android="http://schemas.android.com/apk/res/android"
    android:width="108dp" android:height="108dp" android:viewportWidth="108" android:viewportHeight="108">
{body}
</vector>
'''


def svg(body, size=108, ground=""):
    return f'<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" viewBox="0 0 {size} {size}">{ground}{body}</svg>\n'


def outline(color, size=108):
    lines = "".join(f'<path d="{d(p, c, size)}"/>' for c, *p in LINES)
    return (f'<g fill="none" stroke="{color}" stroke-width="{WIDTH * SCALE * size / 108:g}" stroke-linejoin="round" '
            f'stroke-linecap="round">{lines}</g><path fill="{color}" d="{dot((76, 39.6, 1.7), size)}"/>')


def main():
    res = ROOT / "apps/android-native/res"
    # The hairline stroke closes the seams between neighboring facets.
    (res / "drawable/ic_launcher_foreground.xml").write_text(vector("The folded-paper pigeon, an original drawing.", "\n".join(
        f'    <path android:fillColor="{c}" android:strokeColor="{c}" android:strokeWidth="0.2" android:pathData="{p}" />'
        for name in PARTS for c, p in fills(name))))
    (res / "drawable/ic_launcher_outline.xml").write_text(vector("Outline only, for launchers that color icons themselves.", "\n".join(
        ['    <group android:pivotX="54" android:pivotY="54" android:scaleX="0.82" android:scaleY="0.82">']
        + [f'    <path android:strokeColor="#FFFFFFFF" android:strokeWidth="{WIDTH * 1.3:g}" android:strokeLineJoin="round" '
         f'android:strokeLineCap="round" android:pathData="{d(p, c)}" />' for c, *p in LINES]
        + [f'    <path android:fillColor="#FFFFFFFF" android:pathData="{dot((76, 39.6, 2.1))}" />', '    </group>'])))
    rows = "\n".join('        {0x%s, %s},' % ("FF" + c[1:], ", ".join("%gf" % v for p in points for v in place(p)))
                     for name in PARTS for c, *points in PARTS[name]).replace("{0xFF", "{0x")
    java = ROOT / "apps/android-native/src/org/messengpui/nativeapp/PigeonView.java"
    java.write_text(f'''package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.view.View;

/** The app's own mark on its round ground. Written by tools/brand/pigeon.py. */
final class PigeonView extends View {{
    /** A color without its alpha, then the corners of one facet; back to front. */
    private static final float[][] FACETS = {{
{rows}
    }};
    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Path[] facets = new Path[FACETS.length];

    PigeonView(Context context) {{
        super(context);
        paint.setStyle(Paint.Style.FILL_AND_STROKE);
        paint.setStrokeWidth(.2f);
        for (int i = 0; i < facets.length; i++) {{
            Path path = facets[i] = new Path();
            path.moveTo(FACETS[i][1], FACETS[i][2]);
            for (int at = 3; at < FACETS[i].length; at += 2) path.lineTo(FACETS[i][at], FACETS[i][at + 1]);
            path.close();
        }}
    }}

    @Override protected void onDraw(Canvas canvas) {{
        float size = Math.min(getWidth(), getHeight());
        canvas.save();
        canvas.translate((getWidth() - size) / 2, (getHeight() - size) / 2);
        // The icon keeps a margin that a launcher cuts away; 72 of its 108 units are what is seen.
        canvas.scale(size / 72f, size / 72f);
        canvas.translate(-18, -18);
        circle(canvas, 0x{GROUND[1:]}, 54, 54, 35.9f);
        for (int i = 0; i < facets.length; i++) {{
            paint.setColor(0xFF000000 | (int) FACETS[i][0]);
            canvas.drawPath(facets[i], paint);
        }}
        circle(canvas, 0xF27B35, {place(RING[:2])[0]:g}f, {place(RING[:2])[1]:g}f, {RING[2] * SCALE:.2f}f);
        circle(canvas, 0x1D232C, {place(PUPIL[:2])[0]:g}f, {place(PUPIL[:2])[1]:g}f, {PUPIL[2] * SCALE:.2f}f);
        canvas.restore();
    }}

    private void circle(Canvas canvas, int color, float x, float y, float radius) {{
        paint.setColor(0xFF000000 | color);
        canvas.drawCircle(x, y, radius, paint);
    }}
}}
''')
    brand = ROOT / "assets/brand"
    if brand.exists():
        shutil.rmtree(brand)
    icon = brand / "Pigeon.icon"
    (icon / "Assets").mkdir(parents=True)
    mark = lambda size: "".join(f'<path fill="{c}" stroke="{c}" stroke-width="{.2 * size / 108:g}" d="{p}"/>' for n in PARTS for c, p in fills(n, size))
    (brand / "pigeon.svg").write_text(svg(mark(108), ground=f'<rect width="108" height="108" fill="{GROUND}"/>'))
    (brand / "pigeon-outline-black.svg").write_text(svg(outline("#000000")))
    (brand / "pigeon-outline-white.svg").write_text(svg(outline("#FFFFFF")))
    # iOS shows the whole square, where Android cuts to the middle 72 of 108: hence the larger canvas, moved back.
    side, off = 1536, -256
    for name in PARTS:
        body = "".join(f'<path fill="{c}" stroke="{c}" stroke-width="2.8" d="{p}"/>' for c, p in fills(name, side))
        (icon / f"Assets/{name}.svg").write_text(svg(f'<g transform="translate({off} {off})">{body}</g>', 1024))
    rgb = ",".join(f"{int(GROUND[i:i + 2], 16) / 255:.5f}" for i in (1, 3, 5))
    group = lambda *names: {"layers": [{"image-name": f"{n}.svg", "name": n} for n in names],
                            "shadow": {"kind": "neutral", "opacity": 0.5}, "translucency": {"enabled": True, "value": 0.3}}
    (icon / "icon.json").write_text(json.dumps({
        "fill": {"solid": f"srgb:{rgb},1.00000"},
        "groups": [group("near-wing"), group("neck", "body"), group("far-wing")],
        "supported-platforms": {"circles": ["watchOS"], "squares": "shared"}}, indent=2) + "\n")


if __name__ == "__main__":
    main()
