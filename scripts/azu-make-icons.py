"""阿梓喵截圖示：照阿梓系列做法，大尺寸中間清楚、四周模糊原圖補滿；16～48 像素只裁右邊紅眼。

用法：python scripts/azu-make-icons.py <角色圖 1024x1024> [預覽輸出資料夾]
輸出到 src-tauri/icons：app-icon-source.png、32x32.png、128x128.png、128x128@2x.png、
icon.ico、tray-azu.png。icon.icns 用 `npm run icons:generate` 從 app-icon-source.png 產生後再跑本程式。
上游 scripts/app-icons.mjs 規定圓角方形、四角透明、可見寬度 78～84%（小尺寸放寬），這裡照它做。
"""
import os
import sys

from PIL import Image, ImageDraw, ImageEnhance, ImageFilter, ImageFont

SRC = sys.argv[1]
PREVIEW = sys.argv[2] if len(sys.argv) > 2 else None
ICONS = os.path.join(os.path.dirname(__file__), "..", "src-tauri", "icons")

im = Image.open(SRC).convert("RGB")
IW, IH = im.size

BIG_CENTER = (440, 470)   # 兩隻眼睛、臉上紅字和嘴角都在中間
BIG_SHARP = 700           # 中間清楚部分在原圖取多大
EYE = (652, 418, 270)     # 右邊紅眼：中心 x、y 和裁切邊長


def box(cx, cy, size):
    half = min(size / 2, IW / 2, IH / 2)
    x0 = min(max(cx - half, 0), IW - 2 * half)
    y0 = min(max(cy - half, 0), IH - 2 * half)
    return tuple(int(round(v)) for v in (x0, y0, x0 + 2 * half, y0 + 2 * half))


def big_content(side):
    inner = round(side * 2 / 3)
    outer = BIG_SHARP * side / inner
    bg = im.crop(box(*BIG_CENTER, outer)).resize((side, side), Image.LANCZOS)
    bg = ImageEnhance.Brightness(bg.filter(ImageFilter.GaussianBlur(max(1, side / 36)))).enhance(0.85)
    sharp = im.crop(box(*BIG_CENTER, BIG_SHARP)).resize((inner, inner), Image.LANCZOS)
    o = (side - inner) // 2
    bg.paste(sharp, (o, o))
    return bg


def eye_content(side):
    cx, cy, s = EYE
    r = im.crop(box(cx, cy, s)).resize((side, side), Image.LANCZOS)
    r = ImageEnhance.Contrast(r).enhance(1.15)
    return r.filter(ImageFilter.UnsharpMask(radius=0.8, percent=70, threshold=0))


def rounded_mask(size, side):
    k = 8
    m = Image.new("L", (size * k, size * k), 0)
    o = (size - side) / 2 * k
    ImageDraw.Draw(m).rounded_rectangle(
        (o, o, o + side * k - 1, o + side * k - 1), radius=side * k * 0.2, fill=255)
    return m.resize((size, size), Image.BOX)


def icon(size, small=None):
    small = size <= 48 if small is None else small
    # 母圖照上游用 80%，給 Tauri 縮小成 icns 各尺寸時邊緣外溢也還在範圍內。
    ratio = 0.80 if size >= 1024 else 0.875 if size < 32 else 0.8125
    side = round(size * ratio)
    if (size - side) % 2:
        side -= 1
    # 上游檢查邊長 3% 那一格要透明（20 像素時就是第 2 格），不夠就再縮一圈。
    while (size - side) // 2 <= round((size - 1) * 0.03):
        side -= 2
    content = eye_content(side) if small else big_content(side)
    canvas = Image.new("RGB", (size, size), (0, 0, 0))
    o = (size - side) // 2
    canvas.paste(content, (o, o))
    out = canvas.convert("RGBA")
    out.putalpha(rounded_mask(size, side))
    return out


os.makedirs(ICONS, exist_ok=True)
icon(1024).save(os.path.join(ICONS, "app-icon-source.png"))
icon(32).save(os.path.join(ICONS, "32x32.png"))
icon(128).save(os.path.join(ICONS, "128x128.png"))
icon(256).save(os.path.join(ICONS, "128x128@2x.png"))
# Windows 系統匣只有 16～24 像素，用眼睛版；給 64 像素讓高 DPI 縮放也清楚。
icon(64, small=True).save(os.path.join(ICONS, "tray-azu.png"))

sizes = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]
frames = {s: icon(s) for s in sizes}
frames[256].save(os.path.join(ICONS, "icon.ico"), format="ICO",
                 sizes=[(s, s) for s in sizes],
                 append_images=[frames[s] for s in sizes if s != 256])

if PREVIEW:
    os.makedirs(PREVIEW, exist_ok=True)
    for s in (16, 32, 48, 256):
        frames[s].save(os.path.join(PREVIEW, f"阿梓喵截圖示-{s}px.png"))
    font = ImageFont.truetype("C:/Windows/Fonts/msjh.ttc", 15)
    pad = 20

    def sheet(bgc, fg):
        w = pad + 256 + pad + 48 + pad + 32 + pad + 16 + pad * 2 + 128 + pad + 64 + pad
        c = Image.new("RGB", (w, pad + 26 + 256 + 30), bgc)
        d = ImageDraw.Draw(c)
        d.text((pad, pad), "阿梓喵截圖示：256 / 48 / 32 / 16，右邊兩格是 32、16 放大 4 倍", fill=fg, font=font)
        x, base = pad, pad + 26 + 256
        for s in (256, 48, 32, 16):
            c.paste(frames[s], (x, base - s), frames[s])
            d.text((x, base + 4), f"{s}", fill=fg, font=font)
            x += s + pad
        x += pad
        for s in (32, 16):
            z = frames[s].resize((s * 4, s * 4), Image.NEAREST)
            c.paste(z, (x, base - s * 4), z)
            d.text((x, base + 4), f"{s}px ×4", fill=fg, font=font)
            x += s * 4 + pad
        return c

    a, k = sheet((240, 240, 240), (0, 0, 0)), sheet((32, 32, 32), (255, 255, 255))
    both = Image.new("RGB", (a.width, a.height * 2 + 10), (128, 128, 128))
    both.paste(a, (0, 0))
    both.paste(k, (0, a.height + 10))
    both.save(os.path.join(PREVIEW, "阿梓喵截圖示-各尺寸預覽.png"))
print("ok")
