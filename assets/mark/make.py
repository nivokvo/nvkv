"""1205d:app — готовит кадры знака nvkv для src/ui/mark.rs из листов Blender.

Запуск: python3 assets/mark/make.py [папка с листами]
Папка с листами обязательна (у меня это assets/gem3d4 HTML-прототипа nvkv-proto, он не входит в репозиторий).
Сетки и число кадров должны совпадать с таблицей Sheet в src/ui/mark.rs.
"""
import sys
from pathlib import Path
from PIL import Image

SRC = Path(sys.argv[1]) if len(sys.argv) > 1 else sys.exit(__doc__)
OUT = Path(__file__).resolve().parent
total = 0


def frames(name, cols, n):
    sheet = Image.open(SRC / name).convert('RGBA')
    side = sheet.width // cols
    return [sheet.crop((i % cols * side, i // cols * side, (i % cols + 1) * side, (i // cols + 1) * side)) for i in range(n)]


def scale(im, side):
    # premultiplied, otherwise the transparent edge darkens the rim
    return im if im.width == side else im.convert('RGBa').resize((side, side), Image.Resampling.LANCZOS).convert('RGBA')


def save(out, fr, cols, side):
    global total
    rows = -(-len(fr) // cols)
    sheet = Image.new('RGBA', (cols * side, rows * side), (0, 0, 0, 0))
    for i, f in enumerate(fr):
        sheet.paste(scale(f, side), (i % cols * side, i // cols * side))
    sheet.save(OUT / out, optimize=True)
    total += sheet.width * sheet.height * 4


# out, source, cols, frames, frame side in the app; sides keep the decoded RGBA near 30 MB
for out, src, cols, n, side in [
    ('idle.png', 'home-idle.png', 10, 91, 160),  # ping-pong
    ('think.png', 'home-think.png', 6, 36, 144),
    ('core.png', 'orch-core.png', 11, 121, 144),  # ping-pong
    ('sat.png', 'orch-sat-n.png', 8, 48, 96),
    ('sat-glow.png', 'orch-sat-g.png', 8, 48, 96),
    ('ring.png', 'orch-ring.png', 1, 1, 384),
    ('orch-enter.png', 'orch-enter.png', 6, 36, 160),  # 1205d:app: переход дом -> оркестратор
]:
    save(out, frames(src, cols, n), cols, side)

# small marks (<= 40 pt) get their own 64 px still: a big frame shrunk on the GPU without mipmaps shimmers
save('small-home.png', frames('home-idle.png', 10, 1), 1, 64)
save('small-orch.png', frames('orch-core.png', 11, 1), 1, 64)
print(f'RGBA in memory: {total / 2**20:.1f} MB')
