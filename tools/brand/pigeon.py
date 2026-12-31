"""Write every version of the Pigeon mark from one set of shapes. Run it after changing a shape.

Android's launcher icons, PigeonView, the lettering in PigeonName, SVGs, and Icon Composer folders for iOS. Needs shapely
(pip install shapely) to round the corners and cut the gaps; what it writes is checked in, so a build does not.

Every edge is straight or at 45 degrees on a 48 unit grid, in the middle of Android's 108 unit icon. The bird is 43 units
wide, 60% of the 72 that show: the launcher's own Phone, Messages and Chrome measured 56 to 63%.
"""
import json
from pathlib import Path
import shutil

from shapely.geometry import MultiPolygon, Polygon, box
from shapely.ops import unary_union

ROOT = Path(__file__).resolve().parents[2]
GROUND = "#22314A"
SCALE, CENTER, AT = 0.96, (24.4, 23.5), 54  # drawn space -> the middle of the 108 unit icon
ROUND, GAP = 1.2, 3.2  # corner radius; how far the wing pushes the body back
EYE = (35.5, 19.5, 2.2)
WIDTH = 4  # of the outline, in the icon's units

BODY = Polygon([(27, 19), (33, 13), (36, 13), (42, 19), (42, 30), (30, 42), (18, 42), (5, 29), (9, 25), (27, 25)])
WING = Polygon([(10, 4), (18, 4), (28, 14), (28, 32), (22, 32), (10, 20)])
BEAK = Polygon([(41, 18), (47, 24), (41, 24)])
TAIL = Polygon([(3, 29.6), (9, 23.6), (28.4, 43), (28, 44), (17.4, 44)])
GREEN = Polygon([(26, 24), (42, 24), (26, 40)])
PURPLE = Polygon([(42, 24), (44, 24), (44, 36), (30, 36)])
LIGHT = Polygon([(8, 2), (20, 2), (30, 12), (30, 24)])  # the wing above its fold
STRIPES = [Polygon([(9, a - 9), (a / 2, a / 2), ((a + 4) / 2, (a + 4) / 2), (9, a - 5)]) for a in (33, 41)]


# Facets too pale to see on a white page, and what the login screen uses there instead.
ON_WHITE = {"#FFFFFF": "#DCE7F1", "#F4F8FB": "#C9D8E6", "#DCE7F1": "#B5CCE0", "#CFDDEA": "#A9C2D8", "#B5CCE0": "#8FAECB"}


def cut():
    """Name -> what is seen of it. No two overlap, so that see-through tones do not add up."""
    rounded = lambda shape: shape.buffer(ROUND, quad_segs=6)
    wing = rounded(WING)
    body = rounded(BODY).difference(WING.buffer(GAP, quad_segs=6))
    parts = {"stripes": wing.difference(LIGHT).intersection(unary_union(STRIPES)), "light": wing.intersection(LIGHT)}
    parts["shade"] = wing.difference(LIGHT).difference(parts["stripes"])
    parts["head"] = body.intersection(box(24, 0, 60, 24))
    rest = body.difference(parts["head"])
    for name, shape in (("tail", TAIL), ("green", GREEN), ("purple", PURPLE)):
        parts[name] = rest.intersection(shape)
        rest = rest.difference(shape)
    parts["belly"] = rest
    parts["beak"] = rounded(BEAK).difference(body)
    return {name: [one for one in (shape.geoms if isinstance(shape, MultiPolygon) else [shape]) if one.area > .05]
            for name, shape in parts.items()}


CUT = cut()
COLORS = {"beak": "#F2A65A", "belly": "#DCE7F1", "tail": "#B5CCE0", "green": "#5FB9A2", "purple": "#A78BC9",
          "head": "#F4F8FB", "shade": "#CFDDEA", "stripes": "#5B82A8", "light": "#FFFFFF"}
# How solid each part is in one color; the stripes go, as they turn to noise at icon size.
TONES = [(1, ("beak", "belly", "green", "head")), (.8, ("tail",)), (.8, ("purple",)), (.4, ("shade", "stripes")), (.62, ("light",))]
LAYERS = {"beak": ["beak"], "body": ["belly", "tail"], "neck": ["green", "purple"], "head": ["head"],
          "wing": ["shade", "stripes", "light"]}  # back to front
LINES = [
    (True, (10, 4), (18, 4), (28, 14), (28, 32), (22, 32), (10, 20)),
    (False, (29, 16.5), (32.5, 13), (36, 13), (47, 24), (42, 24), (42, 30), (30, 42), (18, 42), (5, 29), (9, 25), (14, 25)),
]


def place(point, size=108):
    return tuple(round((AT + (v - c) * SCALE) * size / 108, 2) for v, c in zip(point, CENTER))


def d(points, closed=True, size=108):
    return "M" + " L".join("%g,%g" % place(p, size) for p in points) + (" Z" if closed else "")


def corners(shape):
    return list(shape.simplify(.01).exterior.coords)[:-1]


def dot(circle, size=108):
    x, y = place(circle[:2], size)
    r = round(circle[2] * SCALE * size / 108, 2)
    return f"M{x - r:g},{y:g} a{r:g},{r:g} 0 1 0 {2 * r:g},0 a{r:g},{r:g} 0 1 0 {-2 * r:g},0 Z"


def tones():
    """Opacity and path. Parts of one tone are joined first, or the seams between them would show."""
    joined = lambda names: unary_union([one.buffer(.02, join_style="mitre") for n in names for one in CUT[n]])
    pieces = lambda shape: shape.geoms if isinstance(shape, MultiPolygon) else [shape]
    return [(a, " ".join(d(corners(one)) for one in pieces(joined(names))) + (" " + dot(EYE) if "head" in names else "")) for a, names in TONES]


def paths(name, size=108):
    """The outlines of a part. The eye is a hole in the head, by the even-odd rule."""
    return " ".join([d(corners(one), size=size) for one in CUT[name]] + ([dot(EYE, size)] if name == "head" else []))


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
    return (f'<g fill="none" stroke="{color}" stroke-width="{WIDTH * size / 108:g}" stroke-linejoin="round" '
            f'stroke-linecap="round">{lines}</g><path fill="{color}" d="{dot((35, 20.4, 2.1), size)}"/>')

# The name, folded as the bird is: every outline straight or at 45 degrees, one baseline, y up. A letter is 5 wide and 5 high,
# its strokes 1.6. Each face is a shade, 0 the lightest, and its corners; the dot on the i is the beak.
LEFT = (1, [(0, 2), (0, 5), (1.6, 3.4), (1.6, 2.66), (2.66, 1.6), (2, 0)])
TOP = (0, [(0, 5), (3, 5), (5, 3), (3.4, 2.34), (2.34, 3.4), (1.6, 3.4)])
NAME = [
    (5, [(1, [(0, 0), (0, 7.4), (1.6, 5.8), (1.6, 0)]), (0, [(0, 7.4), (3, 7.4), (5, 5.4), (3.4, 4.74), (2.34, 5.8), (1.6, 5.8)]),
         (2, [(5, 5.4), (5, 4.4), (3, 2.4), (1.6, 2.4), (1.6, 4), (2.66, 4), (3.4, 4.74)])]),
    (1.6, [(2, [(0, 0), (0, 5), (1.6, 3.4), (1.6, 0)]), (0, [(0, 5), (1.6, 5), (1.6, 3.4)]), (3, [(0, 7.9), (1.7, 6.2), (0, 6.2)])]),
    (5, [LEFT, TOP, (2, [(5, 3), (3.4, 2.34), (3.4, 1.6), (2.66, 1.6), (2, 0), (3.4, 0), (3.4, -1), (5, -1)]),
         (1, [(5, -1), (3.4, -2.6), (.9, -2.6), (2.5, -1)])]),
    (5, [(1, [(0, 2), (0, 5), (1.5, 3.5), (1.5, 1.85), (2.1, 1.25), (2, 0)]),
         (0, [(0, 5), (3, 5), (5, 3), (5, 2.75), (3.35, 2.75), (2.6, 3.5), (1.5, 3.5)]),
         (2, [(1.5, 2.75), (5, 2.75), (5, 1.85), (1.5, 1.85)]), (2, [(2, 0), (2.1, 1.25), (4.9, 1.25), (3.65, 0)])]),
    (5, [(1, [(.75, 4.25), (0, 3.5), (0, 1.5), (1.5, 0), (2.16, 1.6), (1.6, 2.16), (1.6, 2.84), (1.88, 3.12)]),
         (0, [(.75, 4.25), (1.5, 5), (3.5, 5), (5, 3.5), (3.4, 2.84), (2.84, 3.4), (2.16, 3.4), (1.88, 3.12)]),
         (2, [(5, 3.5), (5, 1.5), (3.5, 0), (1.5, 0), (2.16, 1.6), (2.84, 1.6), (3.4, 2.16), (3.4, 2.84)])]),
    (5, [(1, [(0, 0), (0, 5), (1.6, 3.4), (1.6, 0)]), TOP, (2, [(5, 3), (5, 0), (3.4, 0), (3.4, 2.34)])]),
]
APART, NAME_ROUND = .75, .1  # between letters; the corners' radius
NAME_TOP, NAME_HIGH = 9.5, 12.2  # its box reaches as far over the middle of the letters as under it
NAME_ON_BLACK, NAME_ON_WHITE = ("#FFFFFF", "#DCE7F1", "#B5CCE0", "#F2A65A"), ("#8FB0CE", "#6A90B5", "#48709A", "#EC9A45")


def lettering():
    """The width of the name, and each face's shade and corners in its box, y down. Drawn with a line that rounds the corners."""
    x, faces = 0, []
    for width, letter in NAME:
        for shade, points in letter:
            inner = list(Polygon(points).buffer(-NAME_ROUND, join_style="mitre").exterior.coords)[:-1]
            faces.append((shade, [(round(a + x, 2), round(NAME_TOP - b, 2)) for a, b in inner]))
        x += width + APART
    return round(x - APART, 2), faces



def main():
    res = ROOT / "apps/android-native/res"
    # A hairline of its own color closes the seams between neighboring facets.
    (res / "drawable/ic_launcher_foreground.xml").write_text(vector("The folded-paper pigeon, an original drawing.", "\n".join(
        f'    <path android:fillColor="{c}" android:fillType="evenOdd" android:strokeColor="{c}" android:strokeWidth="0.15" '
        f'android:pathData="{paths(name)}" />' for name, c in COLORS.items())))
    (res / "drawable/ic_launcher_outline.xml").write_text(vector("Outline only, for launchers that color icons themselves.", "\n".join(
        [f'    <path android:strokeColor="#FFFFFFFF" android:strokeWidth="{WIDTH:g}" android:strokeLineJoin="round" '
         f'android:strokeLineCap="round" android:pathData="{d(p, c)}" />' for c, *p in LINES]
        + [f'    <path android:fillColor="#FFFFFFFF" android:pathData="{dot((35, 20.4, 2.1))}" />'])))
    (res / "drawable/ic_launcher_solid.xml").write_text(vector("One color, shaded, for Android's themed icons.", "\n".join(
        f'    <path android:fillColor="#{round(a * 255):02X}FFFFFF" android:fillType="evenOdd" android:pathData="{path}" />'
        for a, path in tones())))
    rows = "\n".join("        {0x%s, 0x%s, %s}," % (c[1:], ON_WHITE.get(c, c)[1:], ", ".join("%gf" % v for p in corners(one) for v in place(p)))
                     for name, c in COLORS.items() for one in CUT[name])
    wing = sum(len(CUT[name]) for name in COLORS if name not in LAYERS["wing"])
    java = ROOT / "apps/android-native/src/org/messengpui/nativeapp/PigeonView.java"
    java.write_text(f'''package org.messengpui.nativeapp;

import android.animation.ValueAnimator;
import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.view.View;
import android.view.animation.LinearInterpolator;

/** The app's own mark, without a ground. Written by tools/brand/pigeon.py. */
final class PigeonView extends View {{
    /** The colors on black and on white, without alpha, then the corners of one facet; back to front. */
    private static final float[][] FACETS = {{
{rows}
    }};
    /** The wing's facets are the last ones. */
    private static final int WING = {wing};
    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Path[] facets = new Path[FACETS.length];

    private final int shade;
    private ValueAnimator flapping;
    /** How far the wing is folded down, 0 to 1. */
    private float beat;

    PigeonView(Context context, boolean dark) {{
        super(context);
        shade = dark ? 0 : 1;
        paint.setStyle(Paint.Style.FILL_AND_STROKE);
        paint.setStrokeWidth(.15f);
        for (int i = 0; i < facets.length; i++) {{
            Path path = facets[i] = new Path();
            path.moveTo(FACETS[i][2], FACETS[i][3]);
            for (int at = 4; at < FACETS[i].length; at += 2) path.lineTo(FACETS[i][at], FACETS[i][at + 1]);
            path.close();
        }}
    }}

    /** Three wing beats, each smaller than the last. */
    void flap() {{
        if (flapping != null || !ValueAnimator.areAnimatorsEnabled()) return;
        flapping = ValueAnimator.ofFloat(0, 1).setDuration(780);
        flapping.setInterpolator(new LinearInterpolator());
        flapping.addUpdateListener(animation -> {{
            float at = animation.getAnimatedFraction();
            if (at >= 1) flapping = null;
            beat = at >= 1 ? 0 : (float) ((1 - Math.cos(at * 6 * Math.PI)) / 2) * (1 - .4f * at);
            invalidate();
        }});
        flapping.start();
    }}

    @Override protected void onDetachedFromWindow() {{
        if (flapping != null) flapping.cancel();
        flapping = null;
        beat = 0;
        super.onDetachedFromWindow();
    }}

    @Override protected void onDraw(Canvas canvas) {{
        float size = Math.min(getWidth(), getHeight());
        canvas.save();
        canvas.translate((getWidth() - size) / 2, (getHeight() - size) / 2);
        // The icon's units; the 46 around the pigeon itself.
        canvas.scale(size / 46f, size / 46f);
        canvas.translate(-32.5f, -30.5f - 2.5f * beat);
        draw(canvas, 0, WING);
        circle(canvas, 0x{GROUND[1:]}, {place(EYE[:2])[0]:g}f, {place(EYE[:2])[1]:g}f, {EYE[2] * SCALE:.2f}f);
        // The wing folds down over its lower edge.
        canvas.scale(1, 1 - .7f * beat, 0, 62);
        canvas.rotate(-8 * beat, 57, 62);
        draw(canvas, WING, facets.length);
        canvas.restore();
    }}

    private void draw(Canvas canvas, int from, int to) {{
        for (int i = from; i < to; i++) {{
            paint.setColor(0xFF000000 | (int) FACETS[i][shade]);
            canvas.drawPath(facets[i], paint);
        }}
    }}

    private void circle(Canvas canvas, int color, float x, float y, float radius) {{
        paint.setColor(0xFF000000 | color);
        canvas.drawCircle(x, y, radius, paint);
    }}
}}
''')
    wide, faces = lettering()
    table = lambda colors: ", ".join(f"0xFF{c[1:]}" for c in colors)
    rows = "\n".join("        {%d, %s}," % (shade, ", ".join("%gf" % v for p in points for v in p)) for shade, points in faces)
    java.with_name("PigeonName.java").write_text(f'''package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.view.View;

/** The app's name in the folded paper of its mark. Written by tools/brand/pigeon.py. */
final class PigeonName extends View {{
    /** Its box, in the units of the faces. The letters' middle is the box's middle. */
    static final float WIDE = {wide:g}f, HIGH = {NAME_HIGH:g}f;
    private static final int[] ON_BLACK = {{{table(NAME_ON_BLACK)}}};
    private static final int[] ON_WHITE = {{{table(NAME_ON_WHITE)}}};
    /** The shade, then the corners of one face. */
    private static final float[][] FACES = {{
{rows}
    }};
    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Path[] faces = new Path[FACES.length];
    private final int[] shades;

    PigeonName(Context context, boolean dark) {{
        super(context);
        shades = dark ? ON_BLACK : ON_WHITE;
        paint.setStyle(Paint.Style.FILL_AND_STROKE);
        paint.setStrokeWidth({NAME_ROUND * 2:g}f);
        paint.setStrokeJoin(Paint.Join.ROUND);
        for (int i = 0; i < faces.length; i++) {{
            Path path = faces[i] = new Path();
            path.moveTo(FACES[i][1], FACES[i][2]);
            for (int at = 3; at < FACES[i].length; at += 2) path.lineTo(FACES[i][at], FACES[i][at + 1]);
            path.close();
        }}
        setContentDescription("Pigeon");
    }}

    @Override protected void onDraw(Canvas canvas) {{
        float scale = Math.min(getWidth() / WIDE, getHeight() / HIGH);
        canvas.save();
        canvas.translate((getWidth() - WIDE * scale) / 2, (getHeight() - HIGH * scale) / 2);
        canvas.scale(scale, scale);
        for (int i = 0; i < faces.length; i++) {{
            paint.setColor(shades[(int) FACES[i][0]]);
            canvas.drawPath(faces[i], paint);
        }}
        canvas.restore();
    }}
}}
''')
    # The same bird for the iOS login screen, in two layers so that the wing can move.
    catalog = ROOT / "apps/ios/Pigeon/Assets.xcassets"
    catalog.mkdir(parents=True, exist_ok=True)
    about = {"info": {"author": "xcode", "version": 1}}
    (catalog / "Contents.json").write_text(json.dumps(about, indent=2) + "\n")
    eye = "".join(f'<circle cx="{x - 32.5:.2f}" cy="{y - 30.5:.2f}" r="{EYE[2] * SCALE:.2f}" fill="{GROUND}"/>' for x, y in [place(EYE[:2])])
    for title, names in {"Bird": [n for n in COLORS if n not in LAYERS["wing"]], "Wing": LAYERS["wing"]}.items():
        folder = catalog / f"{title}.imageset"
        folder.mkdir(exist_ok=True)
        for shade in ("light", "dark"):
            tint = lambda c: ON_WHITE.get(c, c) if shade == "light" else c
            shapes = "".join('<polygon points="%s" fill="%s" stroke="%s" stroke-width="0.15"/>' % (
                " ".join(f"{x - 32.5:.2f},{y - 30.5:.2f}" for x, y in map(place, corners(one))), tint(COLORS[n]), tint(COLORS[n]))
                for n in names for one in CUT[n])
            (folder / f"{shade}.svg").write_text('<svg xmlns="http://www.w3.org/2000/svg" width="46" height="46" viewBox="0 0 46 46">'
                                                + shapes + (eye if title == "Bird" else "") + "</svg>\n")
        (folder / "Contents.json").write_text(json.dumps({"images": [
            {"filename": "light.svg", "idiom": "universal"},
            {"appearances": [{"appearance": "luminosity", "value": "dark"}], "filename": "dark.svg", "idiom": "universal"},
        ], **about, "properties": {"preserves-vector-representation": True}}, indent=2) + "\n")
    brand = ROOT / "assets/brand"
    if brand.exists():
        shutil.rmtree(brand)
    icon = brand / "Pigeon.icon"
    (icon / "Assets").mkdir(parents=True)
    fill = lambda names, size=108: "".join(
        f'<path fill="{COLORS[n]}" fill-rule="evenodd" stroke="{COLORS[n]}" stroke-width="{.15 * size / 108:g}" d="{paths(n, size)}"/>'
        for n in names)
    (brand / "pigeon.svg").write_text(svg(fill(COLORS), ground=f'<rect width="108" height="108" fill="{GROUND}"/>'))
    (brand / "pigeon-solid.svg").write_text(svg("".join(
        f'<path fill="#FFFFFF" fill-opacity="{a}" fill-rule="evenodd" d="{path}"/>' for a, path in tones())))
    (brand / "pigeon-outline-black.svg").write_text(svg(outline("#000000")))
    (brand / "pigeon-outline-white.svg").write_text(svg(outline("#FFFFFF")))
    for title, colors in (("on-white", NAME_ON_WHITE), ("on-black", NAME_ON_BLACK)):
        (brand / f"pigeon-name-{title}.svg").write_text(
            f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {wide:g} {NAME_HIGH:g}">' + "".join(
                '<polygon points="%s" fill="%s" stroke="%s" stroke-width="%g" stroke-linejoin="round"/>' % (
                    " ".join(f"{x:g},{y:g}" for x, y in points), colors[shade], colors[shade], NAME_ROUND * 2)
                for shade, points in faces) + "</svg>\n")
    # The bird beside its name, for pages. Its parts are the ones written above.
    inside = lambda path: path.read_text().split(">", 1)[1].rsplit("</svg>", 1)[0]
    for title, shade in (("on-white", "light"), ("on-black", "dark")):
        bird = "".join(inside(catalog / f"{part}.imageset/{shade}.svg") for part in ("Bird", "Wing"))
        name = inside(brand / f"pigeon-name-{title}.svg")
        (brand / f"pigeon-logo-{title}.svg").write_text(
            '<svg xmlns="http://www.w3.org/2000/svg" width="429" height="126" viewBox="0 0 143 42">'
            f'<g transform="translate(0 -2.5)">{bird}</g>'
            f'<g transform="translate(51 3.8) scale(3)">{name}</g></svg>\n')
    # iOS shows the whole square, where Android cuts to the middle 72 of 108: hence the larger canvas, moved back.
    side, off = 1536, -256
    for name, names in LAYERS.items():
        (icon / f"Assets/{name}.svg").write_text(svg(f'<g transform="translate({off} {off})">{fill(names, side)}</g>', 1024))
    rgb = ",".join(f"{int(GROUND[i:i + 2], 16) / 255:.5f}" for i in (1, 3, 5))
    group = lambda *names: {"layers": [{"image-name": f"{n}.svg", "name": n} for n in names],
                            "shadow": {"kind": "neutral", "opacity": 0.5}, "translucency": {"enabled": True, "value": 0.3}}
    alternate = brand / "Outline.icon"
    (alternate / "Assets").mkdir(parents=True)
    mark = outline("#FFFFFF", side)
    (alternate / "Assets/outline.svg").write_text(svg(f'<g transform="translate({off} {off})">{mark}</g>', 1024))
    for folder, groups in [(icon, [group("wing"), group("head", "neck", "body", "beak")]),
                           (alternate, [group("outline")])]:
        (folder / "icon.json").write_text(json.dumps({
            "fill": {"solid": f"srgb:{rgb},1.00000"},
            "groups": groups,
            "supported-platforms": {"circles": ["watchOS"], "squares": "shared"}}, indent=2) + "\n")


if __name__ == "__main__":
    main()
