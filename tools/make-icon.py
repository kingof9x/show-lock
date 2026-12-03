"""Draws the Show Lock app icon: a white padlock with a "play" mark on a blue tile.

Writes packaging/windows/show-lock.ico (16-256 px) and assets/icon-64.rgba.
Run from the repo root: python3 tools/make-icon.py  (needs Pillow)
Then remake the .res: x86_64-w64-mingw32-windres -O res packaging/windows/show-lock.rc packaging/windows/show-lock.res
"""
from PIL import Image, ImageDraw

S = 1024  # drawn large, then shrunk (smooth edges)


def draw():
    img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    # Blue tile with a soft top-to-bottom gradient.
    grad = Image.new("RGBA", (S, S))
    top, bottom = (88, 132, 240), (42, 66, 170)
    for y in range(S):
        t = y / (S - 1)
        c = tuple(round(a + (b - a) * t) for a, b in zip(top, bottom)) + (255,)
        ImageDraw.Draw(grad).line([(0, y), (S, y)], fill=c)
    mask = Image.new("L", (S, S), 0)
    ImageDraw.Draw(mask).rounded_rectangle([40, 40, S - 40, S - 40], radius=220, fill=255)
    img.paste(grad, (0, 0), mask)

    d = ImageDraw.Draw(img)
    white = (255, 255, 255, 255)
    # Shackle: a thick arch.
    cx, w = S // 2, 150
    d.arc([cx - 230, 170, cx + 230, 630], start=180, end=360, fill=white, width=w // 2 + 20)
    d.rectangle([cx - 230, 395, cx - 230 + w // 2 + 20, 520], fill=white)
    d.rectangle([cx + 230 - w // 2 - 20, 395, cx + 230, 520], fill=white)
    # Body.
    d.rounded_rectangle([cx - 320, 470, cx + 320, 880], radius=80, fill=white)
    # "Play" mark: the show goes on.
    blue = (52, 84, 200, 255)
    d.polygon([(cx - 70, 570), (cx - 70, 780), (cx + 115, 675)], fill=blue)
    return img


def main():
    big = draw()
    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    icons = [big.resize((n, n), Image.LANCZOS) for n in sizes]
    icons[-1].save("packaging/windows/show-lock.ico", sizes=[(n, n) for n in sizes],
                   append_images=icons[:-1])
    # The settings window's icon: raw 64x64 RGBA, read by src/settings.rs.
    with open("assets/icon-64.rgba", "wb") as f:
        f.write(icons[sizes.index(64)].convert("RGBA").tobytes())


if __name__ == "__main__":
    main()
