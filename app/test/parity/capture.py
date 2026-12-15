"""Run the reference and the desktop against the same local fixture on macOS."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
from PIL import Image

HERE = Path(__file__).resolve().parent
APP = HERE.parents[1]
OUT = APP.parent / ".parity"
SIZES = [(1360, 860), (1000, 680)]
SCENES = json.loads((HERE / "scenes.json").read_text())


def run(*args, **kwargs):
    return subprocess.run(args, check=True, cwd=APP, **kwargs)


def screenshot(directory, scene, width, height):
    log = directory / f"{width}-{scene}.jsonl"
    with log.open("w") as output:
        process = subprocess.Popen([APP / "native/target/debug/examples/parity", scene, str(width), str(height)],
                                   stdout=output, cwd=APP)
    try:
        for _ in range(60):
            if process.poll() is not None:
                raise RuntimeError(f"Window exited during {scene}")
            window = run(OUT / "window", str(process.pid), capture_output=True, text=True).stdout.strip()
            if window:
                break
            time.sleep(.1)
        else:
            raise RuntimeError(f"No window for {scene}")
        time.sleep(.65)
        path = directory / f"{width}-{scene}-gpui.png"
        run("screencapture", "-x", "-o", "-l", window, path)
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


def capture(reference, directory, cases):
    os.environ.update(PARITY_DIR=str(directory), ELECTRON_APP=str(reference),
                      PARITY_SIZES=json.dumps(SIZES))
    electron = reference / "node_modules/electron/dist/Electron.app/Contents/MacOS/Electron"
    if not (reference / "dist/index.html").exists() or not electron.exists():
        raise RuntimeError("Supply the built Electron app directory with --reference")
    with tempfile.TemporaryDirectory() as profile:
        run(electron, HERE / "electron.cjs", env={**os.environ, "PARITY_PROFILE": profile})
    run("swiftc", HERE / "window.swift", "-o", OUT / "window")
    cargo = ["--locked", "--manifest-path", "native/Cargo.toml"]
    run("cargo", "test", *cargo, "--bin", "basalt-desktop", "replay_salty", "--", "--ignored")
    run("cargo", "build", *cargo, "--example", "parity")
    for scene, width, height in cases:
        print("GPUI", width, scene, flush=True)
        screenshot(directory, scene, width, height)


if __name__ == "__main__":
    from report import report
    parser = argparse.ArgumentParser()
    parser.add_argument("--reference", type=Path, default=APP.parents[1] / "basalt-desktop/app")
    parser.add_argument("--screen", choices=sorted({v[0] for v in SCENES.values()}))
    args = parser.parse_args()
    OUT.mkdir(exist_ok=True)
    cases = [(scene, w, h) for w, h in SIZES for scene, data in SCENES.items()
             if len(data)==2 and (not args.screen or data[0]==args.screen)]
    folder = Path(tempfile.mkdtemp(dir=OUT, prefix="run-"))
    capture(args.reference.resolve(), folder, cases)
    report(folder, cases)
