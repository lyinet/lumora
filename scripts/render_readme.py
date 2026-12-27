#!/usr/bin/env python3
"""Rebuild the README covers, interface illustrations and proof sheet, offline.

Run `python3 scripts/render_readme.py` from a checkout. Tested with Python 3.12,
Pillow 10.2.0, NumPy 1.26.4 and the Ubuntu packages fonts-noto-core,
fonts-noto-extra and fonts-noto-cjk. On other hosts, put the three files
NotoSansDisplay-{Medium,SemiBold,Bold}.ttf
and NotoSansCJK-{Regular,Bold}.ttc in a directory and pass --fonts DIR.
The SC face is index 2 in each Noto CJK collection. Use the same fonts,
FreeType and JPEG libraries for byte-identical output.
"""
import argparse
from functools import lru_cache
from pathlib import Path

import numpy as np
from PIL import Image, ImageChops, ImageColor, ImageDraw, ImageFilter, ImageFont

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "assets/readme"
S = 2  # Draw UI at 2x, then filter only once.
BLUE = "#0A84FF"
WHITE = "#FAFBFF"
FONT_DIR = None


def scaled(*coords):
    return tuple(round(v * S) for v in coords)


@lru_cache(None)
def font(size, weight="Medium", zh=False):
    if zh:
        name = "NotoSansCJK-" + ("Bold" if weight == "Bold" else "Regular") + ".ttc"
    else:
        name = f"NotoSansDisplay-{weight}.ttf"
    path = FONT_DIR / name if FONT_DIR else name
    try:
        return ImageFont.truetype(str(path), round(size * S), index=2 if zh else 0)
    except OSError as exc:
        raise SystemExit(f"Cannot load {path}. See --help for font packages and --fonts DIR.") from exc


def rgb(hex_color):
    return np.array(ImageColor.getrgb(hex_color), dtype=np.float32)


def raster(colors):
    return Image.fromarray(np.clip(colors + 0.5, 0, 255).astype("uint8"))


def ramp(t, stops):
    pos, colors = zip(*stops)
    colors = np.stack([rgb(color) for color in colors])
    return np.stack([np.interp(t, pos, c).astype("f") for c in colors.T], axis=-1)


def mix(a, b, amount):
    return a + (b - a) * amount[..., None]


class Canvas:
    """Logical pixel coordinates. All type positions use the visible ink box."""

    def __init__(self, image):
        self.im = image
        self.d = ImageDraw.Draw(image, "RGBA")

    def box(self, bounds, radius, color, edge=None, width=1):
        self.d.rounded_rectangle(scaled(*bounds), radius * S, color, edge, round(width * S))

    def dot(self, x, y, r, color, edge=None, width=1):
        self.d.ellipse(scaled(x-r, y-r, x+r, y+r), color, edge, round(width * S))

    def line(self, points, color, width=2):
        self.d.line(scaled(*points), color, round(width * S), joint="curve")

    def text(self, x, y, text, face, color=WHITE, center=False):
        l, t, r, b = face.getbbox(text)
        px = round(x*S - ((l+r)/2 if center else l))
        py = round(y*S - (t+b)/2)
        self.d.text((px, py), text, font=face, fill=color)

    def shadow(self, bounds, radius, blur=16, dy=8, alpha=105):
        mask = Image.new("L", self.im.size)
        x0, y0, x1, y1 = bounds
        ImageDraw.Draw(mask).rounded_rectangle(scaled(x0, y0+dy, x1, y1+dy), radius*S, alpha)
        self.im.paste("black", (0, 0, *self.im.size), mask.filter(ImageFilter.GaussianBlur(blur*S)))

    def paste(self, image, x, y, radius):
        mask = Image.new("L", image.size)
        ImageDraw.Draw(mask).rounded_rectangle((0, 0, image.width-1, image.height-1), radius*S, 255)
        self.im.paste(image, scaled(x, y), mask)

    def save(self, name):
        size = (self.im.width//S, self.im.height//S)
        self.im.resize(size, Image.Resampling.LANCZOS).save(OUT / name, quality=94, subsampling=0, optimize=True)


def backdrop():
    # Indigo and violet folds from the packaged app icon, with a quiet title area.
    rng = np.random.default_rng(31)
    y, x = np.ogrid[:900, :1600]
    x, y = x.astype("f")/1600, y.astype("f")/900
    colors = rgb("#0A0C1C") + (0.6*x + 0.4*y)[..., None]*rgb("#09052A")
    for cx, cy, dx, dy, color in [
        (.10, .28, .29, .46, "#0C1631"), (.61, -.10, .31, .51, "#373491"),
        (1.04, .70, .30, .73, "#842B94"), (.45, 1.12, .34, .42, "#17266D")
    ]:
        glow = np.exp(-((x-cx)/dx)**2 - ((y-cy)/dy)**2)
        colors += glow[..., None]*rgb(color)
    for i, tint in enumerate(["#0A84FF", "#5E5CE6", "#BF5AF2"]):
        dist = y - (1.17 - 1.08*x + .20*np.sin(6*x-1.1) + i*.13)
        strength = np.exp(-((x-.75)/.37)**2)
        band = np.exp(-np.abs(dist)*np.where(dist > 0, 6, 36)) * strength
        colors = mix(colors, rgb(tint), band*.63)
        colors += (strength*np.exp(-np.abs(dist)*170))[..., None]*27
    colors += rng.normal(0, .75, (900, 1600, 1))
    return raster(colors).resize(scaled(1600, 900), Image.Resampling.BICUBIC)


def landscape():
    """An original desktop wallpaper. Generate the water from the sky and ridges."""
    rng = np.random.default_rng(17)
    w, h = scaled(806, 628)
    horizon = 351
    x = np.arange(w, dtype="f") / S
    y = np.arange(horizon*S, dtype="f")[:, None] / S
    sun_x, sun_y = 354, 253
    distance = np.hypot(x-sun_x, y-sun_y)
    sky = ramp(y, [(0, "#1B206A"), (125, "#5856D9"), (216, "#C77ADA"),
                   (278, "#FF999B"), (340, "#FFCC98")])
    sky = mix(sky, rgb("#FFBB86"), .76 * np.exp(-(distance/128)**2))
    sky = mix(sky, rgb("#FFF6CE"), .77 * np.exp(-(distance/64)**2))
    sky[distance < 39] = rgb("#FFF9DC")
    # Layers of receding ridgelines. Interpolate noise at several scales.
    for i, (line, high, low) in enumerate([
        ([246, 189, 250, 204, 272, 297, 262, 211, 249, 172, 203], "#7553CB", "#FFAFB7"),
        ([252, 224, 286, 260, 298, 321, 275, 253, 218, 259, 211], "#4B42BF", "#DD86D6"),
        ([222, 271, 256, 299, 323, 334, 315, 267, 290, 228, 198], "#322897", "#9B64CF"),
        ([270, 292, 310, 336, 355, 342, 334, 315, 266, 243, 252], "#211867", "#5948B5"),
        ([290, 316, 331, 357, 372, 364, 352, 342, 316, 283, 275], "#141440", "#242576")
    ]):
        crest = np.interp(x, np.linspace(0, 806, len(line)), line)
        for count, amplitude in [(34, 9), (89, 4), (231, 1.8), (623, 1)]:
            crest += np.interp(
                x, np.linspace(0, 806, count), rng.uniform(-amplitude, amplitude, count))
        if i == 4:
            crest -= rng.exponential(1.3, w)
        slope = np.clip((y-crest.min())/(horizon-crest.min()), 0, 1).astype("f")
        rock = mix(rgb(high), rgb(low), slope)
        rock = mix(rock, rgb("#FFAE92"), np.exp(-(distance/135)**2)*(.65-i*.13))
        sky = np.where((y >= crest)[..., None], rock, sky)
    depth = np.arange(h-horizon*S, dtype="f")[:, None]/S
    waves = rng.normal(0, 1, (len(depth), 1))
    for n in (26, 84):
        noise = rng.normal(0, 1, (len(depth), n))
        waves = waves + np.array([np.interp(x, np.linspace(0, 806, n), row) for row in noise])
    mirror = (depth + waves*(1+depth*.044)) * S
    water = sky[np.clip((len(sky)-1-mirror).astype(int), 0, len(sky)-1), np.arange(w)]
    water = mix(water, rgb("#22298E"), .29 + .61*depth/280)
    water += (np.exp(-((x-sun_x)/(14+depth*.35))**2) * np.clip(waves, 0, 2))[..., None]*rgb("#6B4122")
    colors = np.concatenate((sky, water))
    colors += rng.normal(0, 1.45, (h, w, 1))
    art = Canvas(raster(colors))
    for _ in range(130):
        art.dot(rng.uniform(0, 806), rng.uniform(0, 171), rng.uniform(.25, .9), (255, 255, 250, 155))
    # A small boat and its reflection give the scene a sense of scale.
    for points, tint in [
        ((442, 388, 442, 342, 412, 388), "#FFF4DC"),
        ((446, 388, 446, 354, 462, 388), "#FFCABA"),
        ((411, 392, 465, 392, 455, 398, 419, 398), "#261A63")
    ]:
        art.d.polygon(scaled(*points), tint)
    for j in range(24):
        start = 419 + j*.72 + rng.uniform(-4, 5)
        art.line((start, 401+j*2, 457-j*.65, 401+j*2), (255, 222, 208, 100-j*4), .7)
    return art.im


def capture(wallpaper, lang):
    """Overlay in Phase::Resizing, matching overlay/mod.rs and core/layout.rs."""
    ui = Canvas(wallpaper.copy())
    ui.box((0, 0, 806, 34), 0, (9, 10, 27, 185))
    zh = lang == "zh"
    titles = ("访达", "文件", "编辑", "显示", "前往") if zh else ("Finder", "File", "Edit", "View", "Go")
    for left, title in zip((23, 94, 143, 194, 251), titles):
        ui.text(left, 17, title, font(15, "Bold" if left == 23 else "Medium", zh))
    icon(ui, "area", 590, 17, WHITE, .67)
    for r in (5, 10, 15):
        ui.d.arc(scaled(632-r, 24-r, 632+r, 24+r), 225, 315, WHITE, 4)
    ui.dot(632, 23, 1.45, WHITE)
    ui.box((659, 11, 684, 23), 3, None, WHITE, 1.2)
    ui.box((662, 14, 679, 20), 1, WHITE)
    ui.line((686, 15, 686, 19), WHITE, 1.7)
    ui.text(698, 17, "周五  9:41" if zh else "Fri  9:41 AM", font(15, "SemiBold", zh))
    # The frozen image, a clear cutout, eight handles and the size pill.
    x0, y0, x1, y1 = bounds = (48, 122, 608, 472)
    ui.box((0, 0, 806, 628), 0, (0, 0, 0, 107))
    ui.im.paste(wallpaper.crop(scaled(*bounds)), scaled(x0, y0))
    ui.box(bounds, 0, None, (255, 255, 255, 242), 2)
    cx, cy = (x0+x1)/2, (y0+y1)/2
    for x in (x0, cx, x1):
        for y in (y0, cy, y1):
            if (x, y) != (cx, cy):
                ui.dot(x, y, 7.5, WHITE, BLUE, 2.5)
    ui.box((cx-88, y1+17, cx+88, y1+63), 12, (18, 18, 20, 209), "#686784")
    ui.text(cx, y1+40, f"{(x1-x0)*S} × {(y1-y0)*S}", font(24, "SemiBold"), center=True)
    # At the lower-right handle, only the vertical axis flips. Use real pixels
    # from the source, before compositing any dimming, handles or the cursor.
    px, py = scaled(x1, y1)
    sample = wallpaper.crop((px-7, py-7, px+8, py+8))
    label = "#{:02X}{:02X}{:02X}   {}, {}".format(*sample.getpixel((7, 7)), px, py)
    left, top = x1+28, y1-28-185
    ui.shadow((left, top, left+150, top+150), 17)
    ui.paste(sample.resize(scaled(150, 150), Image.Resampling.NEAREST), left, top, 17)
    for i in range(1, 15):
        dx = i*10
        ui.line((left+dx, top+2, left+dx, top+148), (0, 0, 0, 46), .75)
        ui.line((left+2, top+dx, left+148, top+dx), (0, 0, 0, 46), .75)
    ui.box((left+70, top+70, left+80, top+80), 0, None, WHITE, 2)
    ui.box((left, top, left+150, top+150), 17, None, (255, 255, 255, 92))
    ui.box((left, top+158, left+150, top+185), 8, (18, 18, 20, 209))
    ui.text(left+75, top+171, label, font(14), center=True)
    # Crosshair cursor for a diagonal resize (no full-screen guides).
    for color, weight in [("#131523", 5), (WHITE, 2)]:
        ui.line((x1-17, y1, x1+17, y1), color, weight)
        ui.line((x1, y1-17, x1, y1+17), color, weight)
    return ui.im


def icon(ui, kind, x, y, color, scale=1):
    """Small line icons, drawn independently of platform symbol fonts."""
    def line(*coords):
        ui.line([v*scale + (x if i%2 == 0 else y) for i, v in enumerate(coords)], color, 2.4*scale)

    if kind == "area":
        for a in (1, -1):
            for b in (1, -1):
                line(a*4, b*11, a*11, b*11, a*11, b*4)
        ui.dot(x, y, 4*scale, color)
    elif kind == "cards":
        ui.box((x-12, y-6, x+12, y+11), 4, None, color, 2.5)
        line(-9, -10, 9, -10)
        line(-5, -14, 5, -14)
    elif kind == "pin":
        line(-2, -8, 2, -12, 12, -2, 8, 2, 7, 1, 2, 6, 2, 11, -11, -2, -6, -2, -1, -7, -2, -8)
        line(-4, 4, -12, 12)
    elif kind == "record":
        ui.dot(x, y, 12.5, None, color, 2.5)
        ui.dot(x, y, 6.5, color)
    elif kind == "ocr":
        for j in range(4):
            for i in range(4):
                if (i+j)%2 or i > 1:
                    size = 5
                    u, v = x-11+i*6, y-11+j*6
                    ui.box((u, v, u+size, v+size), 1, color)
    elif kind == "local":
        line(0, -13, 11, -8, 10, 3, 7, 8, 0, 13, -7, 8, -10, 3, -11, -8, 0, -13)
        line(-5, 0, -1, 4, 5, -4)


def headline(ui, x, y, title, face, tracking, fill):
    # Trim side bearings so the wordmark and the copy line share a left edge.
    mask = Image.new("L", scaled(800, 250))
    draw = ImageDraw.Draw(mask)
    for i, letter in enumerate(title):
        start = face.getlength(title[:i+1]) - face.getlength(letter)
        draw.text((start+i*tracking*S, 0), letter, font=face, fill=255)
    mask = mask.crop(mask.getbbox())
    if fill:
        ink = Image.new("RGB", mask.size, fill)
    else:
        ink = raster(ramp(np.linspace(0, 1, mask.width)[None, :],
                          [(0, "#77D9FF"), (.56, "#ADA9FF"), (1, "#F4AAFF")])).resize(mask.size)
    ui.im.paste(ink, scaled(x, y), mask)
    return mask.width/S


def cover(background, desktop, lang):
    zh = lang == "zh"
    ui = Canvas(background.copy())
    # Use the actual packaged icon, including its own translucent highlights.
    with Image.open(ROOT / "packaging/AppIcon.icns") as source:
        mark = source.convert("RGBA").resize(scaled(118, 118), Image.Resampling.LANCZOS)
    ui.im.paste(mark, scaled(69, 106), mark)
    ui.text(202, 165, "macOS 14+", font(27, "SemiBold"), "#E4E8FD")
    ui.box((367, 143, 539, 187), 22, (255, 191, 112, 19), (255, 193, 120, 91))
    ui.dot(389, 165, 5, "#FFBD77")
    ui.text(460, 165, "早期 Alpha" if zh else "EARLY ALPHA", font(19, "Bold", zh), "#FFD09D", True)
    headline(ui, 80, 264, "Lumora", font(179, "Bold"), -7, WHITE)
    if zh:
        headline(ui, 80, 427, "让每次捕捉都出彩", font(66, "Bold", True), 2, None)
    else:
        headline(ui, 80, 425, "Capture beautifully", font(68, "SemiBold"), -1.5, None)
    chips = [
        ("area", "Area capture", "区域截图", "#78DCFF"),
        ("cards", "Quick Access", "快速访问", "#81B6FF"),
        ("pin", "Pin", "钉图", "#B09BFF"),
        ("record", "Recording + subtitles", "录屏与字幕", "#FF8DAB"),
        ("ocr", "OCR & smart redact", "OCR 与智能打码", "#E6A1FF"),
        ("local", "Local-first", "本地优先", "#75E9D0"),
    ]
    face = font(28, "Medium", zh)
    for i, (kind, english, chinese, tint) in enumerate(chips):
        if i%2 == 0:
            left = 80
        cy = 588 + (i//2)*82
        label = chinese if zh else english
        right = left + 87 + face.getlength(label)/S
        if right > 710:
            raise ValueError(f"Chip exceeds title area: {label}")
        ui.box((left, cy-32, right, cy+32), 32, (180, 193, 255, 21), (211, 220, 255, 54))
        icon(ui, kind, left+35, cy, tint)
        ui.text(left+62, cy, label, face)
        left = right+14

    bounds = (727, 129, 1545, 769)
    ui.shadow(bounds, 39, 38, 23, 155)
    ui.box(bounds, 39, (182, 190, 255, 68), (228, 232, 255, 156), 1.5)
    ui.paste(desktop, 733, 135, 33)
    ui.box((733, 135, 1539, 763), 33, None, (255, 255, 255, 78))
    ui.save(f"cover-{lang}.jpg")


def gallery_panel():
    """Match the inset desktop and 800 × 500 viewport in feature-*.svg."""
    ui = Canvas(Image.new("RGB", scaled(800, 500), "#0B0C13"))
    ui.box((0, 0, 800, 500), 28, "#17182A")
    return ui


def slider(ui, left, right, y, value):
    thumb = left + value * (right-left)
    ui.box((left, y-3, right, y+3), 3, "#61616A")
    ui.box((left, y-3, thumb, y+3), 3, BLUE)
    ui.dot(thumb, y+1, 10, (0, 0, 0, 90))
    ui.dot(thumb, y, 9, WHITE)


def editor(lang):
    # A detail of the wide toolbar, starting at the palette. A rectangle
    # offers Fill + Line, whereas an arrow would offer Arrowheads + Line.
    zh = lang == "zh"
    ui = gallery_panel()
    ui.box((40, 40, 760, 460), 16, "#1C1C1F", "#41404B")
    ui.box((41, 41, 759, 114), 15, "#313137")
    ui.box((41, 87, 759, 114), 0, "#313137")
    for i, color in enumerate(["#FF3B30", "#FFCC00", "#34C759", BLUE, "#1C1C1E", "#FFFFFF"]):
        x = 72 + i*33
        ui.dot(x, 77, 12, color, (255, 255, 255, 80))
        if color == BLUE:
            ui.dot(x, 77, 16, None, WHITE, 2)
    ui.dot(274, 77, 12, None, WHITE, 2)
    for x, y in [(267, 76), (272, 71), (279, 72), (281, 79)]:
        ui.dot(x, y, 1.7, WHITE)
    ui.dot(271, 86, 4, "#313137", WHITE, 1.5)
    ui.box((307, 61, 426, 93), 8, "#45454D")
    ui.box((346, 61, 386, 93), 7, "#777781")
    for x, radius in [(327, 3), (366, 5), (406, 8)]:
        ui.dot(x, 77, radius, WHITE)
    slider(ui, 447, 527, 77, .72)
    ui.box((547, 56, 589, 98), 9, "#53535C")
    for x, y in [(562, 68), (574, 77), (565, 86)]:
        ui.line((556, y, 580, y), WHITE, 2)
        ui.dot(x, y, 3.4, "#53535C", WHITE, 2)
    ui.box((615, 68, 633, 86), 4, "#585860", "#777781")
    ui.text(645, 77, "圆角" if zh else "Rounded", font(19, "Medium", zh))

    # Example capture on the canvas, with multiply ink, an open arrow and
    # a translucent dashed rectangle. No editor controls inside the capture.
    ui.box((74, 142, 726, 435), 9, "#F4F4FC")
    ui.text(108, 188, "日落拍摄计划" if zh else "Sunset shoot", font(32, "Bold", zh), "#161629")
    ui.line((108, 222, 480, 222), "#D2D4E2", 2)
    ui.text(108, 262, "日落前一小时集合" if zh else "Meet before sunset",
            font(26, "SemiBold", zh), "#202034")
    stripe = ui.im.crop(scaled(103, 250, 335 if zh else 348, 278))
    ink = Image.new("RGB", stripe.size, "#FFCC00")
    stripe = Image.blend(stripe, ImageChops.multiply(stripe, ink), .55)
    ui.paste(stripe, 103, 250, 13)
    ui.text(132, 357, "东码头  18:40" if zh else "East pier   18:40",
            font(25, "SemiBold", zh), "#182754")
    ui.box((109, 324, 352, 390), 0, (10, 132, 255, 57))
    for y in (324, 390):
        for x in range(109, 350, 21):
            ui.line((x, y, x+12, y), (10, 132, 255, 191), 4)
    for x in (109, 352):
        for y in (324, 351, 378):
            ui.line((x, y, x, y+12), (10, 132, 255, 191), 4)
    ui.line((464, 276, 373, 341), "#FF3B30", 6)
    ui.line((381, 312, 373, 341, 403, 343), "#FF3B30", 6)

    menu = (516, 104, 739, 445)
    ui.shadow(menu, 15, 14, 8, 130)
    ui.box(menu, 15, "#313137", "#76767C")
    labels = (["填充", "无填充", "实心", "半透明", "线条", "实线", "虚线", "点线"] if zh else
              ["Fill", "No Fill", "Solid", "Translucent", "Line", "Solid Line", "Dashed", "Dotted"])
    for i, label in enumerate(labels):
        cy = 131 + i*39 + (12 if i >= 4 else 0)
        if i in (0, 4):
            ui.text(540, cy, label, font(18, "Bold", zh), "#B9B9C2")
        else:
            if i in (3, 6):
                ui.line((533, cy, 539, cy+6, 549, cy-7), WHITE, 3)
            ui.text(561, cy, label, font(22, "Medium", zh))
    ui.line((530, 274, 725, 274), "#64646B", 1)
    ui.save(f"feature-editor-{lang}.jpg")


def subtitles(wallpaper, lang):
    # Top of transcript_window.rs, including the stage and scrubber.
    zh = lang == "zh"
    ui = gallery_panel()
    ui.box((40, 40, 760, 460), 16, "#27272B", "#52525B")
    for i, color in enumerate(["#FF5F57", "#FEBC2E", "#28C840"]):
        ui.dot(66+22*i, 60, 7, color)
    ui.text(400, 60, "字幕 — Lake.mp4" if zh else "Subtitles — Lake.mp4",
            font(18, "Bold", zh), center=True)
    ui.line((41, 80, 759, 80), "#111116", 1)
    ui.text(63, 109, "6 段" if zh else "6 segments", font(17, "Medium", zh), "#CACAD1")
    for x, label in [(465, "导出 SRT…" if zh else "Export SRT…"), (651, "导出 VTT…" if zh else "Export VTT…")]:
        ui.box((x-88, 92, x+88, 126), 8, "#5B5B61", "#77777D")
        ui.text(x, 109, label, font(18, "Medium", zh), center=True)
    ui.box((60, 143, 740, 413), 6, "#141414")
    frame = wallpaper.crop(scaled(0, 94, 806, 548)).resize(scaled(480, 270), Image.Resampling.LANCZOS)
    ui.im.paste(frame, scaled(160, 143))
    ui.box((270, 364, 530, 397), 8, (0, 0, 0, 153))
    ui.text(400, 380, "最后一艘船驶向东岸。" if zh else "The last boat heads east.",
            font(17, "Bold", zh), center=True)
    slider(ui, 67, 585, 435, .4)
    ui.text(675, 435, "00:08 / 00:20", font(18), "#C9C9D1", True)
    ui.save(f"feature-subtitles-{lang}.jpg")


def preview():
    # Read back the actual JPEGs so the proof includes compression and downscaling.
    sheet = Image.new("RGB", (1968, 572), "#070915")
    for i, lang in enumerate(("en", "zh")):
        with Image.open(OUT / f"cover-{lang}.jpg") as im:
            sheet.paste(im.resize((960, 540), Image.Resampling.LANCZOS), (16+976*i, 16))
    sheet.save(OUT / "cover-preview.jpg", quality=93, subsampling=0, optimize=True)


def main():
    global FONT_DIR
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fonts", type=Path, help="Directory of Noto TTF/TTC files")
    FONT_DIR = parser.parse_args().fonts
    background = backdrop()
    wallpaper = landscape()
    for lang in ("en", "zh"):
        cover(background, capture(wallpaper, lang), lang)
        editor(lang)
        subtitles(wallpaper, lang)
    preview()


if __name__ == "__main__":
    main()
