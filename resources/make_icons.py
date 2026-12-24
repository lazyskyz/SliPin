"""用用户提供的图标素材生成 DesktopSticky 多尺寸图标。

素材：resources/icon_source.png（黄色便签 + 红色回形针 + 绿/红叠层 + 右下折角，
      1536x1536 RGB，浅灰网点白底）。
处理：纯标准库解析 PNG → 抠掉网点白底（保留投影）→ 按主体裁成正方形
      → 预乘 alpha 盒式缩放 → 多尺寸 BMP 帧 ICO + 托盘 RGBA + 预览 PNG。

输出：
  resources/app.ico          多尺寸 Windows 图标（BMP 帧，windres 可编译，嵌入 exe）
  resources/tray32.rgba      32x32 RGBA 原始像素（运行时托盘图标，include_bytes!）
  resources/preview_*.png    设计预览（仅展示用，不嵌入 exe）

运行： python resources/make_icons.py
"""
import struct
import zlib
from pathlib import Path

HERE = Path(__file__).resolve().parent
SOURCE = HERE / 'icon_source.png'
SIZES = [16, 24, 32, 48, 64, 128, 256]


# ---------------------------------------------------------------- PNG 解码
def load_png_rgb(path):
    """解析 8bit RGB (colortype 2) PNG，返回 (w, h, bytes_rgb)。"""
    d = path.read_bytes()
    if d[:8] != b'\x89PNG\r\n\x1a\n':
        raise ValueError('不是 PNG 文件')
    pos = 8
    idat = bytearray()
    w = h = bd = ct = None
    while pos < len(d):
        ln = struct.unpack('>I', d[pos:pos + 4])[0]
        tag = d[pos + 4:pos + 8]
        data = d[pos + 8:pos + 8 + ln]
        pos += 12 + ln
        if tag == b'IHDR':
            w, h, bd, ct = struct.unpack('>IIBB', data[:10])
        elif tag == b'IDAT':
            idat += data
        elif tag == b'IEND':
            break
    if bd != 8 or ct != 2:
        raise ValueError(f'需要 8bit RGB PNG，实际 bitdepth={bd} colortype={ct}')

    raw = zlib.decompress(bytes(idat))
    bpp = 3
    stride = w * bpp
    out = bytearray(w * h * 3)
    prev = bytearray(stride)
    i = 0
    for y in range(h):
        f = raw[i]
        i += 1
        line = bytearray(raw[i:i + stride])
        i += stride
        if f == 1:                     # Sub
            for x in range(bpp, stride):
                line[x] = (line[x] + line[x - bpp]) & 255
        elif f == 2:                   # Up
            for x in range(stride):
                line[x] = (line[x] + prev[x]) & 255
        elif f == 3:                   # Average
            for x in range(stride):
                a = line[x - bpp] if x >= bpp else 0
                line[x] = (line[x] + ((a + prev[x]) >> 1)) & 255
        elif f == 4:                   # Paeth
            for x in range(stride):
                a = line[x - bpp] if x >= bpp else 0
                b = prev[x]
                c = prev[x - bpp] if x >= bpp else 0
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pr = a if pa <= pb and pa <= pc else (b if pb <= pc else c)
                line[x] = (line[x] + pr) & 255
        elif f != 0:
            raise ValueError(f'未知 PNG 滤波类型 {f}')
        out[y * stride:(y + 1) * stride] = line
        prev = line
    return w, h, out


def background_alpha(r, g, b):
    """近白灰（网点底 / 浅投影）渐隐；彩色主体（黄/绿/红）全部保留。"""
    mx, mn = max(r, g, b), min(r, g, b)
    if mx - mn <= 16 and mn >= 205:
        v = (r + g + b) / 3
        if v >= 244:
            return 0.0
        return min(1.0, (244 - v) / 32)
    return 1.0


def to_rgba(w, h, rgb):
    """返回 RGBA 与主体包围盒。

    包围盒只统计「不透明且彩色」的像素（黄/绿/红便签 / 红色回形针），
    避免浅灰网点的抗锯齿边缘把框撑到整张画布、导致图标缩得过小。
    """
    out = bytearray(w * h * 4)
    minx, miny, maxx, maxy = w, h, -1, -1
    for j in range(h):
        row = j * w * 3
        o = j * w * 4
        for i in range(w):
            k = row + i * 3
            r, g, b = rgb[k], rgb[k + 1], rgb[k + 2]
            a = int(background_alpha(r, g, b) * 255 + 0.5)
            if a:
                q = o + i * 4
                out[q], out[q + 1], out[q + 2], out[q + 3] = r, g, b, a
                if a >= 200 and max(r, g, b) - min(r, g, b) > 20:
                    if i < minx:
                        minx = i
                    if i > maxx:
                        maxx = i
                    if j < miny:
                        miny = j
                    if j > maxy:
                        maxy = j
    return out, (minx, miny, maxx, maxy)


def crop_square(rgba, w, h, bbox):
    """按主体包围盒裁成正方形，四周留 10% 透明边，返回 (side, bytes_rgba)。"""
    x0, y0, x1, y1 = bbox
    side = int(max(x1 - x0 + 1, y1 - y0 + 1) * 1.14)
    sx = int((x0 + x1) / 2 - side / 2)
    sy = int((y0 + y1) / 2 - side / 2)
    out = bytearray(side * side * 4)
    for j in range(side):
        yy = sy + j
        if not (0 <= yy < h):
            continue
        xa, xb = max(0, sx), min(w, sx + side)
        if xb <= xa:
            continue
        dst = (j * side + (xa - sx)) * 4
        src = (yy * w + xa) * 4
        out[dst:dst + (xb - xa) * 4] = rgba[src:src + (xb - xa) * 4]
    return side, out


def box_scale(src, ss, ds):
    """预乘 alpha 的盒式平均缩放，避免透明边出现黑晕。"""
    out = bytearray(ds * ds * 4)
    step = ss / ds
    for j in range(ds):
        y0, y1 = int(j * step), max(int(j * step) + 1, int((j + 1) * step))
        for i in range(ds):
            x0, x1 = int(i * step), max(int(i * step) + 1, int((i + 1) * step))
            ar = ag = ab = aa = 0
            for yy in range(y0, y1):
                base = (yy * ss + x0) * 4
                for xx in range(x0, x1):
                    o = base + (xx - x0) * 4
                    a = src[o + 3]
                    ar += src[o] * a
                    ag += src[o + 1] * a
                    ab += src[o + 2] * a
                    aa += a
            q = (j * ds + i) * 4
            if aa:
                out[q] = min(255, int(ar / aa + 0.5))
                out[q + 1] = min(255, int(ag / aa + 0.5))
                out[q + 2] = min(255, int(ab / aa + 0.5))
                out[q + 3] = min(255, int(aa / ((y1 - y0) * (x1 - x0)) + 0.5))
    return out


# ---------------------------------------------------------------- 输出
def png_chunk(tag, data):
    return (struct.pack('>I', len(data)) + tag + data
            + struct.pack('>I', zlib.crc32(tag + data) & 0xffffffff))


def write_png(path, size, rgba):
    rows = b''.join(b'\x00' + bytes(rgba[y * size * 4:(y + 1) * size * 4])
                    for y in range(size))
    png = (b'\x89PNG\r\n\x1a\n'
           + png_chunk(b'IHDR', struct.pack('>IIBBBBB', size, size, 8, 6, 0, 0, 0))
           + png_chunk(b'IDAT', zlib.compress(rows, 9))
           + png_chunk(b'IEND', b''))
    path.write_bytes(png)


def bmp_frame(size, rgba):
    xor = bytearray()
    for y in range(size - 1, -1, -1):
        row = rgba[y * size * 4:(y + 1) * size * 4]
        for i in range(0, len(row), 4):
            xor += bytes((row[i + 2], row[i + 1], row[i], row[i + 3]))
    mask_stride = ((size + 31) // 32) * 4
    mask = bytes(mask_stride * size)
    header = struct.pack('<IiiHHIIiiII', 40, size, size * 2, 1, 32, 0,
                         len(xor) + len(mask), 0, 0, 0, 0)
    return header + bytes(xor) + mask


def write_ico(path, sizes, frames):
    entries = b''
    offset = 6 + 16 * len(sizes)
    for size in sizes:
        data = frames[size]
        entries += struct.pack('<BBBBHHII', size % 256, size % 256, 0, 0,
                               1, 32, len(data), offset)
        offset += len(data)
    path.write_bytes(struct.pack('<HHH', 0, 1, len(sizes)) + entries
                     + b''.join(frames[s] for s in sizes))


def main():
    w, h, rgb = load_png_rgb(SOURCE)
    rgba, bbox = to_rgba(w, h, rgb)
    side, base = crop_square(rgba, w, h, bbox)
    print(f'source {w}x{h}, subject bbox {bbox}, square side {side}')
    big = box_scale(base, side, 256)

    frames = {}
    for s in SIZES:
        img = big if s == 256 else box_scale(big, 256, s)
        frames[s] = bmp_frame(s, img)
        if s in (16, 32, 48, 256):
            write_png(HERE / f'preview_{s}.png', s, img)
        if s == 32:
            (HERE / 'tray32.rgba').write_bytes(img)
    write_ico(HERE / 'app.ico', SIZES, frames)
    print('generated app.ico', (HERE / 'app.ico').stat().st_size, 'bytes')
    print('generated tray32.rgba', (HERE / 'tray32.rgba').stat().st_size, 'bytes')
    print('generated preview_16/32/48/256.png')


if __name__ == '__main__':
    main()
