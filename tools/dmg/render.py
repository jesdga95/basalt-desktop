"""Renders the Basalt disk image background (660x400 points, at 1x and 2x) and a mock of the Finder window.
Run with Pillow: python render.py REPO OUTDIR. The two PNGs are checked in; the build only uses them."""
import sys, math
from PIL import Image, ImageDraw, ImageFont, ImageFilter, ImageChops
repo, out = sys.argv[1], sys.argv[2]
W, H = 660, 400
BG=(0x0e,0x11,0x14); FG=(0xe9,0xec,0xee); SECOND=(0x9a,0xa4,0xad); ACCENT=(0xff,0x7a,0x3d); LINE=(0x28,0x31,0x3a)
APP=(170,185); APPS=(490,185)   # icon centres in points
PILL=(0x6f,0x75,0x7d)           # readable under black (light Finder) and white (dark Finder) labels, about 4.5:1 each

def font(name, px):
    return ImageFont.truetype(f"{repo}/desktop/assets/{name}", px)

def background(scale):
    s = scale
    img = Image.new("RGB", (W*s, H*s), BG)
    c = Image.open(f"{repo}/desktop/assets/contours.png").convert("RGBA")
    # the lower right of the contour picture, as the first-run screen shows it
    box = (c.width - 1980, c.height - 1200, c.width, c.height)
    c = c.crop(box).resize((W*s, H*s), Image.LANCZOS)
    img.paste(c, (0, 0), c)
    d = ImageDraw.Draw(img, "RGBA")
    # darken the left so the text and icons sit on calm ground
    veil = Image.new("L", (W*s, H*s), 0)
    vd = ImageDraw.Draw(veil)
    for x in range(W*s):
        vd.line([(x,0),(x,H*s)], fill=int(150*max(0, 1 - x/(W*s*0.75))))
    img.paste(Image.new("RGB", img.size, BG), (0,0), veil)
    d = ImageDraw.Draw(img, "RGBA")
    # title
    t = font("semibold.ttf", 22*s); w = d.textlength("Drag Basalt into Applications", font=t)
    d.text(((W*s - w)/2, 40*s), "Drag Basalt into Applications", font=t, fill=FG)
    t2 = font("geist.ttf", 13*s); msg = "Then open it from your Applications folder."
    w = d.textlength(msg, font=t2)
    d.text(((W*s - w)/2, 74*s), msg, font=t2, fill=SECOND)
    # label plates
    for cx, _ in (APP, APPS):
        d.rounded_rectangle(((cx-64)*s, 254*s, (cx+64)*s, 284*s), radius=9*s, fill=PILL+(255,))
    # arrow, with a soft glow
    y = APP[1]*s; x0 = 262*s; x1 = 398*s; th = 5*s
    glow = Image.new("RGBA", img.size, (0,0,0,0)); gd = ImageDraw.Draw(glow)
    def arrow(dr, col):
        dr.rounded_rectangle((x0, y-th/2, x1-14*s, y+th/2), radius=th/2, fill=col)
        dr.polygon([(x1-26*s, y-17*s), (x1+4*s, y), (x1-26*s, y+17*s), (x1-17*s, y)], fill=col)
    arrow(gd, ACCENT+(200,))
    glow = glow.filter(ImageFilter.GaussianBlur(10*s))
    img.paste(glow, (0,0), glow)
    d = ImageDraw.Draw(img, "RGBA"); arrow(d, ACCENT+(255,))
    return img

def save():
    for s, name in ((1,"background.png"),(2,"background@2x.png")):
        im = background(s); im.save(f"{out}/{name}", dpi=(72*s,72*s), optimize=True)

def folder_icon(size):
    im = Image.new("RGBA", (size,size), (0,0,0,0)); d = ImageDraw.Draw(im)
    r = size/128
    d.rounded_rectangle((10*r,30*r,118*r,108*r), radius=10*r, fill=(0x3b,0x9b,0xf2))
    d.rounded_rectangle((10*r,22*r,56*r,44*r), radius=7*r, fill=(0x2f,0x86,0xdc))
    d.rounded_rectangle((10*r,40*r,118*r,108*r), radius=10*r, fill=(0x5a,0xb4,0xff))
    f = ImageFont.truetype(f"{repo}/desktop/assets/semibold.ttf", int(46*r)); d.text((64*r,76*r),"A",font=f,fill=(255,255,255),anchor="mm")
    return im

def window(dark, s=2):
    bg = Image.open(f"{out}/background@2x.png").convert("RGB")
    bar = 56
    ww, hh = W*s, H*s + bar*s//2
    chrome = (0x2b,0x2b,0x2e) if dark else (0xec,0xec,0xee)
    img = Image.new("RGB", (ww, hh), chrome)
    d = ImageDraw.Draw(img)
    for i, col in enumerate(((0xff,0x5f,0x57),(0xfe,0xbc,0x2e),(0x28,0xc8,0x40))):
        cx = (20 + 20*i)*s; cy = bar*s//4
        d.ellipse((cx-6*s, cy-6*s, cx+6*s, cy+6*s), fill=col)
    tf = ImageFont.truetype(f"{repo}/desktop/assets/semibold.ttf", 13*s)
    label = (0xe6,0xe6,0xe6) if dark else (0x22,0x22,0x22)
    d.text((ww/2, bar*s//4), "Basalt", font=tf, fill=label, anchor="mm")
    img.paste(bg, (0, bar*s//2))
    oy = bar*s//2
    app = Image.open(f"{repo}/desktop/assets/app-icon/icon.png").convert("RGBA").resize((128*s,128*s), Image.LANCZOS)
    fol = folder_icon(128*s)
    for (cx,cy), icon, name in ((APP, app, "Basalt"), (APPS, fol, "Applications")):
        img.paste(icon, (cx*s-64*s, oy+cy*s-64*s), icon)
        lf = ImageFont.truetype(f"{repo}/desktop/assets/geist.ttf", 13*s)
        d.text((cx*s, oy+269*s), name, font=lf, fill=((255,255,255) if dark else (0,0,0)), anchor="mm")
    return img

def mock():
    a, b = window(False), window(True)
    pad = 60
    sheet = Image.new("RGB", (a.width + b.width + 3*pad, a.height + 2*pad + 70), (0x30,0x32,0x36))
    sheet.paste(a, (pad, pad+50)); sheet.paste(b, (a.width+2*pad, pad+50))
    d = ImageDraw.Draw(sheet); f = ImageFont.truetype(f"{repo}/desktop/assets/semibold.ttf", 30)
    d.text((pad, 24), "Basalt disk image, 2x. Left: light Finder. Right: dark Finder. The Applications icon is a stand-in for the system one.", font=ImageFont.truetype(f"{repo}/desktop/assets/geist.ttf", 26), fill=(0xdd,0xdd,0xdd))
    sheet.save(f"{out}/dmg-mock.png")

save(); mock()
