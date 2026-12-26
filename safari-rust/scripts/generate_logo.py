#!/usr/bin/env python3
import math
import os
import shutil
import struct
import subprocess
import zlib


def write_png_rgba(path, width, height, pixels):
    raw_rows = bytearray()
    stride = width * 4
    for y in range(height):
        raw_rows.append(0)
        start = y * stride
        raw_rows.extend(pixels[start : start + stride])

    def chunk(tag, data):
        return (
            struct.pack(">I", len(data))
            + tag
            + data
            + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
        )

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    idat = zlib.compress(bytes(raw_rows), 9)
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n")
        f.write(chunk(b"IHDR", ihdr))
        f.write(chunk(b"IDAT", idat))
        f.write(chunk(b"IEND", b""))


def clamp(v, lo=0.0, hi=1.0):
    return lo if v < lo else (hi if v > hi else v)


def lerp(a, b, t):
    return a + (b - a) * t


def blend(bg, fg):
    fa = fg[3] / 255.0
    ba = bg[3] / 255.0
    oa = fa + ba * (1.0 - fa)
    if oa < 1e-6:
        return (0, 0, 0, 0)
    r = (fg[0] * fa + bg[0] * ba * (1.0 - fa)) / oa
    g = (fg[1] * fa + bg[1] * ba * (1.0 - fa)) / oa
    b = (fg[2] * fa + bg[2] * ba * (1.0 - fa)) / oa
    return (int(round(r)), int(round(g)), int(round(b)), int(round(oa * 255.0)))


def point_in_tri(px, py, ax, ay, bx, by, cx, cy):
    d1 = (px - bx) * (ay - by) - (ax - bx) * (py - by)
    d2 = (px - cx) * (by - cy) - (bx - cx) * (py - cy)
    d3 = (px - ax) * (cy - ay) - (cx - ax) * (py - ay)
    has_neg = (d1 < 0) or (d2 < 0) or (d3 < 0)
    has_pos = (d1 > 0) or (d2 > 0) or (d3 > 0)
    return not (has_neg and has_pos)


def render_safari_rust_icon(size=512):
    """Render a crisp macOS squircle SafariRust compass icon as RGBA bytes."""
    buf = bytearray(size * size * 4)
    cx = cy = (size - 1) * 0.5
    pad = size * 0.088
    box_half = (size - 2.0 * pad) * 0.5
    squircle_r = box_half * 0.44
    inner_max = box_half - squircle_r

    dial_r = box_half * 0.84
    ring_r = box_half * 0.885
    tick_outer = dial_r * 0.94

    ang = -math.pi * 0.25
    ux, uy = math.cos(ang), math.sin(ang)
    vx, vy = -uy, ux

    tip_len = dial_r * 0.77
    half_w = dial_r * 0.145
    pin_r = dial_r * 0.048

    nx, ny = cx + ux * tip_len, cy + uy * tip_len
    sx, sy = cx - ux * tip_len, cy - uy * tip_len
    rx, ry = cx + vx * half_w, cy + vy * half_w
    lx, ly = cx - vx * half_w, cy - vy * half_w

    sh_off = size * 0.014
    subs = [(-0.25, -0.25), (0.25, -0.25), (-0.25, 0.25), (0.25, 0.25)]

    for py in range(size):
        for px in range(size):
            r_acc = g_acc = b_acc = a_acc = 0.0
            for ox, oy in subs:
                x = px + ox
                y = py + oy
                dx = abs(x - cx)
                dy = abs(y - cy)

                qx = max(dx - inner_max, 0.0)
                qy = max(dy - inner_max, 0.0)
                tile_dist = (
                    math.hypot(qx, qy)
                    + min(max(dx - inner_max, dy - inner_max), 0.0)
                    - squircle_r
                )

                if tile_dist > 0.0:
                    sh_dist = (
                        math.hypot(
                            max(abs(x - cx) - inner_max, 0.0),
                            max(abs(y - (cy + size * 0.014)) - inner_max, 0.0),
                        )
                        + min(
                            max(abs(x - cx) - inner_max, abs(y - (cy + size * 0.014)) - inner_max),
                            0.0,
                        )
                        - squircle_r
                    )
                    if sh_dist < size * 0.05:
                        alpha = clamp(1.0 - max(sh_dist, 0.0) / (size * 0.05)) ** 2.2 * 0.28
                        col = (0, 0, 0, int(alpha * 255.0))
                    else:
                        col = (0, 0, 0, 0)
                    r_acc += col[0]
                    g_acc += col[1]
                    b_acc += col[2]
                    a_acc += col[3]
                    continue

                ty = clamp((y - pad) / (size - 2.0 * pad))
                tile_top = (252, 253, 255)
                tile_bot = (229, 234, 242)
                base_tile = (
                    int(lerp(tile_top[0], tile_bot[0], ty)),
                    int(lerp(tile_top[1], tile_bot[1], ty)),
                    int(lerp(tile_top[2], tile_bot[2], ty)),
                    int(clamp(0.5 - tile_dist) * 255.0),
                )

                dist = math.hypot(x - cx, y - cy)
                col = base_tile

                if dist <= ring_r:
                    col = blend(col, (212, 220, 232, 255))

                if dist <= dial_r:
                    dt = clamp((y - (cy - dial_r)) / (2.0 * dial_r))
                    radial = clamp(dist / dial_r)
                    c_r = int(clamp(lerp(42.0, 9.0, dt) - radial * 10.0, 0, 255))
                    c_g = int(clamp(lerp(208.0, 104.0, dt) - radial * 14.0, 0, 255))
                    c_b = int(clamp(lerp(255.0, 242.0, dt) - radial * 8.0, 0, 255))
                    if y < cy - dial_r * 0.15 and radial > 0.15:
                        spec = clamp(1.0 - (y - (cy - dial_r)) / (dial_r * 0.85)) * 0.16
                        c_r = int(lerp(c_r, 255, spec))
                        c_g = int(lerp(c_g, 255, spec))
                        c_b = int(lerp(c_b, 255, spec))
                    col = blend(col, (c_r, c_g, c_b, 255))

                    if dist > dial_r - size * 0.015:
                        rim_a = int(((dist - (dial_r - size * 0.015)) / (size * 0.015)) * 65.0)
                        col = blend(col, (4, 34, 96, rim_a))

                    if dist >= dial_r * 0.76 and dist <= tick_outer:
                        theta = math.atan2(y - cy, x - cx)
                        deg = (math.degrees(theta) + 360.0) % 360.0
                        step = 5.0
                        nearest = round(deg / step) * step
                        ang_err = abs(deg - nearest) * (math.pi / 180.0) * dist
                        is_major = (round(deg / step) % 6) == 0
                        half_t = (size * 0.0042) if is_major else (size * 0.0022)
                        min_r = dial_r * (0.76 if is_major else 0.83)
                        if dist >= min_r and ang_err <= half_t:
                            col = blend(col, (255, 255, 255, 235 if is_major else 170))

                    spx, spy = x - sh_off * 0.35, y - sh_off
                    if point_in_tri(spx, spy, nx, ny, rx, ry, lx, ly) or point_in_tri(
                        spx, spy, sx, sy, rx, ry, lx, ly
                    ):
                        col = blend(col, (5, 22, 66, 95))

                    if point_in_tri(x, y, nx, ny, cx, cy, rx, ry):
                        col = blend(col, (255, 69, 58, 255))
                    elif point_in_tri(x, y, nx, ny, cx, cy, lx, ly):
                        col = blend(col, (214, 36, 30, 255))

                    if point_in_tri(x, y, sx, sy, cx, cy, lx, ly):
                        col = blend(col, (255, 255, 255, 255))
                    elif point_in_tri(x, y, sx, sy, cx, cy, rx, ry):
                        col = blend(col, (216, 222, 232, 255))

                    if dist <= pin_r:
                        col = blend(col, (235, 240, 248, 255))
                        if dist <= pin_r * 0.45:
                            col = blend(col, (140, 152, 170, 255))

                r_acc += col[0]
                g_acc += col[1]
                b_acc += col[2]
                a_acc += col[3]

            off = (py * size + px) * 4
            buf[off] = int(r_acc * 0.25)
            buf[off + 1] = int(g_acc * 0.25)
            buf[off + 2] = int(b_acc * 0.25)
            buf[off + 3] = int(a_acc * 0.25)

    return buf


def build_icns(entries, out_path):
    toc_entries = bytearray()
    body = bytearray()
    for tag, png_bytes in entries:
        entry_len = 8 + len(png_bytes)
        toc_entries.extend(tag)
        toc_entries.extend(struct.pack(">I", entry_len))
        body.extend(tag)
        body.extend(struct.pack(">I", entry_len))
        body.extend(png_bytes)
    toc_block = b"TOC " + struct.pack(">I", 8 + len(toc_entries)) + toc_entries
    total_len = 8 + len(toc_block) + len(body)
    with open(out_path, "wb") as f:
        f.write(b"icns")
        f.write(struct.pack(">I", total_len))
        f.write(toc_block)
        f.write(body)


def main():
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    assets = os.path.join(root, "assets")
    tmp_dir = os.path.join(assets, "_tmp_build")
    shutil.rmtree(tmp_dir, ignore_errors=True)
    os.makedirs(tmp_dir, exist_ok=True)

    master_512 = os.path.join(tmp_dir, "master_512.png")
    pixels = render_safari_rust_icon(512)
    write_png_rgba(master_512, 512, 512, pixels)

    icns_specs = [
        (b"icp4", 16),
        (b"icp5", 32),
        (b"ic11", 32),
        (b"ic12", 64),
        (b"ic07", 128),
        (b"ic13", 256),
        (b"ic08", 256),
        (b"ic14", 512),
        (b"ic09", 512),
        (b"ic10", 1024),
    ]
    entries = []
    for tag, px in icns_specs:
        out_png = os.path.join(tmp_dir, f"{tag.decode()}_{px}.png")
        subprocess.run(
            ["sips", "-z", str(px), str(px), master_512, "--out", out_png],
            check=True,
            stdout=subprocess.DEVNULL,
        )
        entries.append((tag, open(out_png, "rb").read()))

    icns_path = os.path.join(assets, "AppIcon.icns")
    build_icns(entries, icns_path)
    shutil.copyfile(os.path.join(tmp_dir, "ic13_256.png"), os.path.join(assets, "logo_256.png"))
    shutil.rmtree(tmp_dir, ignore_errors=True)
    shutil.rmtree(os.path.join(assets, "AppIcon.iconset"), ignore_errors=True)
    for leftover in ("AppIcon_512.png", "AppIcon_1024.png"):
        p = os.path.join(assets, leftover)
        if os.path.exists(p):
            os.remove(p)
    print(f"Generated {icns_path} ({os.path.getsize(icns_path)} bytes)")


if __name__ == "__main__":
    main()
