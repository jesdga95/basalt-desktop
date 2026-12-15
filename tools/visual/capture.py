"""Compare the desktop with a saved measurement and screenshot set on macOS."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
from PIL import Image, ImageChops

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / ".parity"
SIZES = [(1280, 800), (1000, 680)]
from report import SCENES


def run(*args, **kwargs):
    return subprocess.run(args, check=True, cwd=ROOT, **kwargs)


def screenshot(directory, scene, width, height):
    log = directory / f"{width}-{scene}.jsonl"
    with log.open("w") as output:
        process = subprocess.Popen([ROOT / "target/debug/examples/parity", scene, str(width), str(height)],
                                   stdout=output, cwd=ROOT)
    try:
        for _ in range(60):
            if process.poll() is not None:
                raise RuntimeError(f"Window exited during {scene}")
            window = run(OUT / "window", str(process.pid), str(width), str(height), capture_output=True, text=True).stdout.strip()
            if window:
                break
            time.sleep(.1)
        else:
            raise RuntimeError(f"No window for {scene}")
        image_key = {"svg":"project-image", "raster":"project-image", "zoom":"zoom-image", "bench-result":"bench-png", "bench-style":"bench-png"}.get(scene)
        path = directory / f"{width}-{scene}-gpui.png"
        time.sleep(1.6 if scene in ("html","hover-release") else .65)
        for _ in range(40):
            if image_key:
                # Image decoding and Metal presentation can finish on different frames.
                rows = log.read_text().splitlines(keepends=True)
                frames = dict(json.loads(line) for line in rows if line.endswith("\n"))
                if image_key not in frames:
                    time.sleep(.15)
                    continue
            result = subprocess.run(["screencapture", "-x", "-o", "-l", window, path], cwd=ROOT, capture_output=True)
            if result.returncode:
                time.sleep(.15)
                continue
            if not image_key:
                break
            with Image.open(path) as frame:
                x,y,w,h = frames[image_key]
                if scene == "bench-result":
                    # The controls appear first. Check the actual artwork above them.
                    x, y, w, h = x + .06*w, y + .08*h, .4*w, .26*h
                elif scene == "bench-style":
                    # Salty's trading card is bright on the right, where the
                    # original card has only dark contours and orange lines.
                    x, y, w, h = x + .62*w, y + .1*h, .34*w, .65*h
                scale = round(frame.width / width)
                area = frame.crop(tuple(round(v*scale) for v in (x,y,x+w,y+h)))
                extrema = area.convert("RGB").getextrema()
                if scene == "bench-style":
                    if extrema[2][1] > 180:
                        break
                elif any(hi-lo > 64 for lo,hi in extrema):
                    break
            time.sleep(.15)
        else:
            raise RuntimeError(f"No image painted for {scene}")
        with Image.open(path) as img:
            scale=round(img.width/width)
            target=(width*scale,height*scale)
            dx,dy=img.width-target[0],img.height-target[1]
            if (dx or dy) and dx in (0,2*scale) and dy in (0,2*scale):
                img.crop((dx//2,dy//2,img.width-dx//2,img.height-dy//2)).save(path)
            elif img.size!=target:
                raise RuntimeError(f"Expected {width} × {height} window, got {img.size}")
    finally:
        process.terminate()
        process.wait(timeout=10)
    bounds = {}
    for line in log.read_text().splitlines():
        key, rect = json.loads(line)
        if key == "sidebar":
            bounds.clear()
        bounds[key] = rect
    if "top" not in bounds:
        raise RuntimeError("No layout measurements from the native window")
    (directory / f"{width}-{scene}-gpui.json").write_text(json.dumps(bounds))


def capture_saving_switch(directory, scene, pending, key, width, height):
    """A delayed save changes only the thumb inside the chosen switch."""
    screenshot(directory, pending, width, height)
    def bounds(name):
        return json.loads((directory / f"{width}-{name}-gpui.json").read_text())[key]
    x, y, w, h = bounds(scene)
    if bounds(pending) != [x, y, w, h]:
        raise ValueError(f"{key} moved while saving at {width}")
    with Image.open(directory / f"{width}-{scene}-gpui.png") as idle, Image.open(
            directory / f"{width}-{pending}-gpui.png") as saving:
        scale = idle.width / width
        diff = ImageChops.difference(idle.convert("RGB"), saving.convert("RGB")).getbbox()
        if not diff:
            raise ValueError(f"No loading indicator for {key} at {width}")
        left, top, right, bottom = (v / scale for v in diff)
        center = y + h / 2
        if not (x+w-54 <= left < right <= x+w-16 and center-7 <= top < bottom <= center+7
                and right-left <= 14):
            raise ValueError(f"Saving {key} changed pixels outside the switch thumb at {width}: {diff}")


def capture_release_tooltip(directory, width, height):
    screenshot(directory, "hover-release", width, height)
    bounds = json.loads((directory / f"{width}-hover-release-gpui.json").read_text())
    x, y, w, h = bounds["tooltip"]
    if not (x >= 0 and y >= 0 and x+w <= width and y+h <= height and 0 < w <= 380 and h > 70):
        raise ValueError(f"Release tooltip did not wrap inside the window at {width}: {bounds['tooltip']}")


def capture_chat_end(directory, width, height):
    # A max-width transcript can be measured before it wraps. Its outer bounds
    # can look right even when several paragraphs extend beyond the scroll range.
    for name in ("chat-end", "chat-end-files"):
        screenshot(directory, name, width, height)
        b = json.loads((directory / f"{width}-{name}-gpui.json").read_text())
        def bottom(key):
            _, y, _, h = b[key]
            return y + h
        last = bottom("chat-last-actions")
        gap = b["chat-composer"][1] - last
        if abs(gap - 12) > 1 or any(abs(bottom(k)-last) > 1 for k in ("chat-stack","chat-last")):
            raise ValueError(f"Unreachable end of chat in {width}-{name}, gap {gap}")


def capture_chat_controls(directory, width, height):
    capture_chat_end(directory, width, height)
    screenshot(directory, "answer-now", width, height)
    bounds = json.loads((directory / f"{width}-answer-now-gpui.json").read_text())
    _,y,_,h = bounds["answer-now"]
    if not 0 < y < y+h < bounds["chat-composer"][1]:
        raise ValueError(f"Answer now is clipped at {width}")

    screenshot(directory, "dual-submit", width, height)
    bounds = json.loads((directory / f"{width}-dual-submit-gpui.json").read_text())
    with Image.open(directory / f"{width}-dual-submit-gpui.png") as image:
        scale = image.width / width
        for name in ("send", "salty-submit"):
            x,y,w,h = bounds[name]
            corner = image.getpixel((round((x+3.5)*scale),round((y+3.5)*scale)))
            face = image.getpixel((round((x+5)*scale),round((y+16)*scale)))
            if (w,h) != (32,32) or corner[0] > 80 or face[0] < 200:
                raise ValueError(f"Expected a round active button at {width}-{name}")


def capture_config_review(directory, width, height):
    # The single-diff review deliberately differs from the Electron editor.
    for scene in ("review-config", "invalid-config", "long-config"):
        screenshot(directory, scene, width, height)
        bounds = json.loads((directory / f"{width}-{scene}-gpui.json").read_text())
        if "config-editor" in bounds or ("config-save" in bounds) != (scene != "invalid-config"):
            raise ValueError(f"Unexpected editor or save action in {width}-{scene}")
        _, y, _, h = bounds["config-diff"]
        _, footer, _, actions = bounds["config-footer"]
        if not 0 < y < y+h < footer < footer+actions < height:
            raise ValueError(f"Clipped config review in {width}-{scene}")


def capture(reference, directory, cases):
    if not (reference / "fixture.json").is_file():
        raise RuntimeError("Supply a saved visual baseline with --reference. See docs/visual-parity.md.")
    os.environ.update(PARITY_DIR=str(directory), PARITY_SIZES=json.dumps(SIZES))
    shutil.copyfile(reference / "fixture.json", directory / "fixture.json")
    for measurement in reference.glob("*-electron.json"):
        shutil.copyfile(measurement, directory / measurement.name)
    for scene, width, _ in cases:
        image = f"{width}-{scene}-electron.png"
        shutil.copyfile(reference / image, directory / image)
    run("swiftc", HERE / "window.swift", "-o", OUT / "window")
    cargo = ["--locked", "-p", "basalt-desktop"]
    run("cargo", "test", *cargo, "--bin", "basalt-desktop", "replay_", "--", "--ignored")
    run("cargo", "build", *cargo, "--example", "parity")
    for scene, width, height in cases:
        print("GPUI", width, scene, flush=True)
        screenshot(directory, scene, width, height)
        if scene == "engine-running":
            screenshot(directory, "hover-chart", width, height)
        if scene == "settings-api":
            capture_saving_switch(directory, scene, "saving-api", "share_api", width, height)
            capture_saving_switch(directory, scene, "saving-key", "share_key", width, height)
        if scene == "settings-servers":
            screenshot(directory, "revoke-device", width, height)
        if scene == "agent-dialog":
            capture_saving_switch(directory, scene, "saving-agent", "agent-sub", width, height)
        if scene == "config-entry":
            capture_config_review(directory, width, height)
        if scene == "bench-result":
            screenshot(directory, "bench-style", width, height)
        if scene == "engine-versions":
            capture_release_tooltip(directory, width, height)
        if scene == "thinking":
            capture_chat_controls(directory, width, height)


if __name__ == "__main__":
    from report import report
    parser = argparse.ArgumentParser()
    parser.add_argument("--reference", type=Path, default=OUT / "reference")
    parser.add_argument("--screen", choices=sorted(set(SCENES.values())))
    args = parser.parse_args()
    OUT.mkdir(exist_ok=True)
    cases = [(scene, w, h) for w, h in SIZES for scene, data in SCENES.items()
             if not args.screen or data==args.screen]
    folder = Path(tempfile.mkdtemp(dir=OUT, prefix="run-"))
    capture(args.reference.resolve(), folder, cases)
    report(folder, cases)
