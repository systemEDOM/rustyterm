#!/usr/bin/env python3
"""Build the RustyTerm promo assets consumed by the Bloodshot film `rustyterm_promo`.

Outputs (PNG) into the target directory (normally <bloodshot>/repo/assets/rustyterm):
  backdrop.png      1920x1080  navy field + 7% grid + azure/sky glows + loop-ring echoes + vignette,
                               reproducing the branding/brand-cover.svg recipe at 1.6x (see brand-guide.md §4.3)
  glow.png          1024x1024  soft azure bloom with alpha (drawn drifting in the film)
  card_hostkey.png / card_workspace.png / card_filesdock.png / card_light.png
                               1064x697 rounded screenshot cards (1000x625 image, 26 px radius,
                               sky hairline border, soft navy shadow) from docs/assets/
  logo_vertical.png / logo_horizontal.png   (only with --logo-v / --logo-h)
                               trimmed transparent renders of the official dark lockups. The raw inputs
                               are rasterised first from branding/logo-lockup-vertical-dark.svg (1354x796)
                               and branding/logo-dark.svg (1600x480) with headless Chromium at 2x and a
                               transparent background; this script only trims them to ink + 8 px.

Copy the outputs (with the Pre-built logo PNGs when not regenerating them) to
<bloodshot>/repo/assets/rustyterm/ and follow branding/video/README.md to render.

Usage:
  python make_assets.py --repo C:/path/to/rustyterm --out C:/path/to/assets/rustyterm \
      [--logo-v raw/logo_v_raw.png --logo-h raw/logo_h_raw.png]
Requires Python 3 with Pillow and NumPy.
"""
import argparse
import os
import numpy as np
from PIL import Image, ImageFilter, ImageDraw


def srgb_to_linear(c):
    c = c / 255.0
    return np.where(c <= 0.04045, c / 12.92, ((c + 0.055) / 1.055) ** 2.4)


def linear_to_srgb(c):
    c = np.clip(c, 0.0, 1.0)
    return np.where(c <= 0.0031308, c * 12.92, 1.055 * (c ** (1.0 / 2.4)) - 0.055) * 255.0


def hex_rgb(h):
    h = h.lstrip('#')
    return np.array([int(h[i:i + 2], 16) for i in (0, 2, 4)], dtype=np.float32)


def smoothstep(e0, e1, x):
    t = np.clip((x - e0) / (e1 - e0), 0.0, 1.0)
    return t * t * (3.0 - 2.0 * t)


def mix(a, b, t):
    t = t[..., None] if isinstance(t, np.ndarray) and t.ndim == 2 else t
    return a * (1.0 - t) + b * t


def make_backdrop(out_path, W=1920, H=1080, seed=20261226):
    yy, xx = np.mgrid[0:H, 0:W].astype(np.float32)
    # Colours are blended in sRGB space (matching CSS/SVG gradient interpolation of the cover).
    # Linear gradient equivalent to brand-cover.svg: (0,0) -> (0.85W, H).
    dx, dy = 0.85 * W, 1.0 * H
    t = np.clip((xx * dx + yy * dy) / (dx * dx + dy * dy), 0.0, 1.0)
    c0, c1, c2 = hex_rgb('#001B3F'), hex_rgb('#00214D'), hex_rgb('#003473')
    field = np.where((t < 0.56)[..., None],
                     mix(c0, c1, np.clip(t / 0.56, 0.0, 1.0)),
                     mix(c1, c2, np.clip((t - 0.56) / 0.44, 0.0, 1.0)))

    img = field.astype(np.float32)

    # Soft glows (same recipe and placement as the 1200x630 cover, scaled 1.6x).
    glows = [
        # (cx, cy, r, rgb, up_to_half, up_to_one)   (two-stop radial, alpha profile)
        (1010 * 1.6, 30 * 1.6, 430 * 1.6, hex_rgb('#0061FF'), 0.50, 0.16),
        (70 * 1.6, 640 * 1.6, 420 * 1.6, hex_rgb('#004FA5'), 0.55, 0.0),
        (1100 * 1.6, 560 * 1.6, 300 * 1.6, hex_rgb('#8FBCFF'), 0.22, 0.0),
    ]
    for cx, cy, r, rgb, a0, a_mid in glows:
        d = np.sqrt((xx - cx) ** 2 + (yy - cy) ** 2) / r
        if a_mid > 0.0:
            a = np.where(d < 0.55, a0 + (a_mid - a0) * (d / 0.55), a_mid * (1.0 - np.clip((d - 0.55) / 0.45, 0.0, 1.0)))
        else:
            a = a0 * (1.0 - np.clip(d, 0.0, 1.0))
        a = np.where(d >= 1.0, 0.0, a)
        img = img * (1.0 - a[..., None]) + rgb * a[..., None]

    # Oversized ring echoes of the loop mark, cropped by the frame edge (6-10% opacity in tokens).
    rings = [
        (-40.0, -60.0, 470.0, 2.4, hex_rgb('#FFFFFF'), 0.055),
        (1950.0, 1110.0, 640.0, 2.6, hex_rgb('#FFFFFF'), 0.060),
        (1945.0, 95.0, 240.0, 2.2, hex_rgb('#8FBCFF'), 0.070),
    ]
    for cx, cy, R, w, rgb, a in rings:
        d = np.abs(np.sqrt((xx - cx) ** 2 + (yy - cy) ** 2) - R)
        cov = np.clip((w * 0.5 - d) / 1.2 + 0.5, 0.0, 1.0) * a
        img = img * (1.0 - cov[..., None]) + rgb * cov[..., None]

    # Faint grid: 92.8 px cells (58 px on the 1200x630 cover x 1.6), white 7%, radial fade mask.
    cell = 58.0 * 1.6
    lw = 1.7
    gx = np.abs(((xx + cell * 0.5) % cell) - cell * 0.5)
    gy = np.abs(((yy + cell * 0.5) % cell) - cell * 0.5)
    cov = np.maximum(np.clip((lw * 0.5 - gx) / 0.9 + 0.5, 0.0, 1.0),
                     np.clip((lw * 0.5 - gy) / 0.9 + 0.5, 0.0, 1.0))
    rr = np.sqrt(((xx / W - 0.5) / 0.62) ** 2 + ((yy / H - 0.44) / 0.62) ** 2)
    fade = np.where(rr < 0.60, 1.0 - (1.0 - 0.55) * (rr / 0.60),
                    0.55 * np.clip(1.0 - (rr - 0.60) / 0.40, 0.0, 1.0))
    ga = cov * fade * 0.070
    img = img * (1.0 - ga[..., None]) + 255.0 * ga[..., None]

    # Gentle vignette for depth and card contrast.
    rc = np.sqrt((xx - W * 0.5) ** 2 + (yy - H * 0.5) ** 2) / np.sqrt((W * 0.5) ** 2 + (H * 0.5) ** 2)
    img = img * (1.0 - 0.22 * smoothstep(0.62, 1.02, rc))[..., None]

    # Fine dither so 8-bit gradients do not band.
    rng = np.random.default_rng(seed)
    img = img + rng.uniform(-0.5, 0.5, size=(H, W, 1)).astype(np.float32)
    out = np.clip(np.rint(img), 0, 255).astype(np.uint8)
    Image.fromarray(out, 'RGB').save(out_path, optimize=True)
    print('backdrop', out_path, out.shape)


def make_glow(out_path, size=1024):
    yy, xx = np.mgrid[0:size, 0:size].astype(np.float32)
    c = (size - 1) * 0.5
    d = np.sqrt((xx - c) ** 2 + (yy - c) ** 2) / c
    a = np.clip(1.0 - d, 0.0, 1.0) ** 2.3 * 0.55
    rgba = np.zeros((size, size, 4), dtype=np.uint8)
    rgba[..., 0] = 90
    rgba[..., 1] = 162
    rgba[..., 2] = 255
    rgba[..., 3] = np.clip(np.rint(a * 255.0), 0, 255).astype(np.uint8)
    Image.fromarray(rgba, 'RGBA').save(out_path, optimize=True)
    print('glow', out_path)


def rounded_mask(w, h, radius, ss=4):
    """Anti-aliased rounded rectangle mask (L) at w x h, supersampled."""
    big = Image.new('L', (w * ss, h * ss), 0)
    d = ImageDraw.Draw(big)
    d.rounded_rectangle([0, 0, w * ss - 1, h * ss - 1], radius=radius * ss, fill=255)
    return big.resize((w, h), Image.LANCZOS)


def make_card(src_path, out_path, w=1000, h=625, margin=(32, 28, 32, 44), radius=26,
              border_px=3, border_rgba=(154, 198, 255, 96), shadow_blur=13, shadow_dy=9,
              shadow_rgba=(0, 6, 20, 140)):
    ml, mt, mr, mb = margin
    W, H = w + ml + mr, h + mt + mb
    canvas = Image.new('RGBA', (W, H), (0, 0, 0, 0))

    # Soft shadow from the rounded silhouette.
    mask = rounded_mask(w, h, radius)
    sh = Image.new('L', (W, H), 0)
    sh.paste(mask, (ml, mt + shadow_dy))
    sh = sh.filter(ImageFilter.GaussianBlur(shadow_blur))
    sha = (np.asarray(sh, dtype=np.float32) * (shadow_rgba[3] / 255.0))
    shadow = np.zeros((H, W, 4), dtype=np.uint8)
    shadow[..., 0], shadow[..., 1], shadow[..., 2] = shadow_rgba[0], shadow_rgba[1], shadow_rgba[2]
    shadow[..., 3] = np.clip(np.rint(sha), 0, 255).astype(np.uint8)
    canvas.alpha_composite(Image.fromarray(shadow, 'RGBA'))

    # Screenshot clipped to its rounded card (supersampled mask for clean corners).
    shot = Image.open(src_path).convert('RGB').resize((w, h), Image.LANCZOS).convert('RGBA')
    hi = rounded_mask(w, h, radius, ss=4)
    shot.putalpha(hi)
    layer = Image.new('RGBA', (W, H), (0, 0, 0, 0))
    layer.paste(shot, (ml, mt))
    canvas.alpha_composite(layer)

    # Hairline sky border, drawn inside the edge (matches the app's dark hairline token).
    ss = 4
    bw, bh = W * ss, H * ss
    border = Image.new('RGBA', (bw, bh), (0, 0, 0, 0))
    bd = ImageDraw.Draw(border)
    x0, y0 = ml * ss, mt * ss
    x1, y1 = (ml + w) * ss - 1, (mt + h) * ss - 1
    bd.rounded_rectangle([x0, y0, x1, y1], radius=radius * ss, outline=border_rgba, width=border_px * ss)
    # Inner top highlight: a faint 1 px light line just inside the border for a glassy edge.
    bd.line([(x0 + (radius + 6) * ss, y0 + (border_px + 1) * ss), (x1 - (radius + 6) * ss, y0 + (border_px + 1) * ss)],
            fill=(210, 230, 255, 34), width=ss)
    border = border.resize((W, H), Image.LANCZOS)
    canvas.alpha_composite(border)

    canvas.save(out_path, optimize=True)
    print('card', out_path, canvas.size)


def trim_logo(src_path, out_path, pad=8):
    im = Image.open(src_path).convert('RGBA')
    a = np.asarray(im)[..., 3]
    ys, xs = np.where(a > 8)
    box = (max(0, xs.min() - pad), max(0, ys.min() - pad), min(im.width, xs.max() + 1 + pad), min(im.height, ys.max() + 1 + pad))
    out = im.crop(box)
    out.save(out_path, optimize=True)
    print('logo', out_path, out.size, 'ink bbox', (xs.min() - box[0], ys.min() - box[1], xs.max() - box[0] + 1, ys.max() - box[1] + 1))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--repo', required=True)
    ap.add_argument('--out', required=True)
    ap.add_argument('--logo-v', default=None)
    ap.add_argument('--logo-h', default=None)
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    make_backdrop(os.path.join(args.out, 'backdrop.png'))
    make_glow(os.path.join(args.out, 'glow.png'))
    shots = {
        'card_hostkey.png': 'host-key.png',
        'card_workspace.png': 'workspace.png',
        'card_filesdock.png': 'files-dock.png',
        'card_light.png': 'light.png',
    }
    for dst, src in shots.items():
        make_card(os.path.join(args.repo, 'docs', 'assets', src), os.path.join(args.out, dst))
    if args.logo_v:
        trim_logo(args.logo_v, os.path.join(args.out, 'logo_vertical.png'))
    if args.logo_h:
        trim_logo(args.logo_h, os.path.join(args.out, 'logo_horizontal.png'))


if __name__ == '__main__':
    main()
