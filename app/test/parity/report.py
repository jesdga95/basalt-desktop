"""Persist per-screen evidence. A comparison never grants user approval."""
import argparse
import hashlib
import io
import json
from pathlib import Path
import re
import subprocess
from functools import cache
from xml.etree import ElementTree
from PIL import Image, ImageChops, ImageCms, ImageOps

HERE = Path(__file__).resolve().parent
OUT = HERE.parents[2] / ".parity"
SCREENS = json.loads((HERE / "screens.json").read_text())
SCENES = json.loads((HERE / "scenes.json").read_text())
ANCHORS = json.loads((HERE / "anchors.json").read_text())
SETTINGS = json.loads(subprocess.check_output(["node", "-p", "JSON.stringify(require('./settings.cjs'))"], cwd=HERE))
SCENES.update(SETTINGS["scenes"])
ANCHORS.update(SETTINGS["anchors"])


def read(path, default):
    return json.loads(path.read_text()) if path.exists() else default


def pixel_delta(left, right):
    if left.size != right.size:
        raise ValueError("Captures differ in size")
    channels = ImageChops.difference(left.convert("RGB"), right.convert("RGB")).split()
    delta = ImageChops.lighter(ImageChops.lighter(*channels[:2]), channels[2])
    hist = delta.histogram()
    return delta, round(100 * sum(hist[13:]) / sum(hist), 3)


def artwork(svg):
    return tuple((el.tag, tuple(sorted(el.attrib.items()))) for el in ElementTree.fromstring(svg).iter()
                 if el.tag not in ("svg", "title"))


@cache
def icon_names():
    source = (HERE.parents[1] / "src/renderer/dom.ts").read_text()
    paths = re.findall(r"^  (\w+): '(.+)',\s*$", source, re.M)
    names = {artwork("<svg>" + markup + "</svg>"): name for name, markup in paths}
    cards = (HERE.parents[1] / "src/renderer/benchdialog.ts").read_text()
    for name, markup in re.findall(r"^  (\w+): '(<svg .+</svg>)',", cards, re.M):
        names[artwork(markup)] = "card-" + name
    return names


SERVER_SCREENS = ("engine", "models", "doctor", "versions")


DIALOGS = {"model-settings": "ms", "fit-details": "fit", "agent": "agent"}


def dialog_prefix(screen, anchors):
    return "switch" if "switch-dialog" in anchors else DIALOGS.get(screen)


def screen_box(screen, ref):
    a = ref["anchors"]
    if prefix := dialog_prefix(screen, a):
        x,y,w,h = a[prefix+"-dialog"]
        return (max(0,x-12),max(0,y-12),min(ref["width"],x+w+12),min(ref["height"],y+h+12))
    if "zoom-image" in a:
        return (0, 0, ref["width"], ref["height"])
    if screen == "benchmark":
        x,y,w,h = a.get("bench-dialog") or a["bench-card"]
        return (x-24,y-24,x+w+24,y+h+(54 if "bench-card" in a else 24))
    if screen == "top":
        return (a["top"][0], 0, ref["width"], a["top"][3])
    if screen in ("mode", "think", "composer"):
        x,y,w,h = a["chat-composer"]
        return (x-16, a.get("composer-menu", [0,y])[1]-32, x+w+16, ref["height"])
    if screen == "chat" or screen in SERVER_SCREENS:
        return (a["top"][0], 0, ref["width"], ref["height"])
    if screen == "servers":
        return (0, 0, 320, ref["height"])
    if screen == "sidebar":
        if "chat-dialog" in a:
            x,y,w,h = a["chat-dialog"]
            return (x-24,y-24,x+w+24,y+h+24)
        if "expand" in a:
            return (0,0,ref["width"],a["top"][3])
        return (0, 0, a["sidebar"][2], ref["height"])
    if "panel" in a:
        return (a["panel"][0], 0, ref["width"], ref["height"])
    return (0, 0, ref["width"], ref["height"])


def text_extents(left, right, ref, scale):
    """Catch clipped subjects and reflow even when the enclosing card is identical."""
    rows = []
    source = ref["anchors"].get("file-code")
    details = [v for k, v in ref["anchors"].items() if k.startswith("engine-detail-")]
    for n in ref["nodes"]:
        x, y, w, h = n["box"]
        if not n["visible"] or not n["text"]:
            continue
        parent = ref["nodes"][n["parent"]] if "parent" in n else None
        if parent and n["tag"] == "span" and "srow" in parent["attrs"].get("class","").split():
            kind = "activity label"
        elif n.get("tag") == "em" and n["box"] in details:
            kind = "engine detail"
        elif n["attrs"].get("class") == "gs":
            kind = "commit subject"
        elif source and n["tag"] == "span" and x >= source[0] and y >= source[1] and n["style"]["whiteSpace"] == "pre-wrap":
            kind = "source"
        else:
            continue
        step = float(n["style"]["lineHeight"].removesuffix("px"))
        for i in range(round(h / step)):
            box = tuple(round(v * scale) for v in (x, y + step*i, x+w, y + step*(i+1)))
            def end(image):
                bounds = image.crop(box).convert("L").point(lambda value: 255 if value > 95 else 0).getbbox()
                return bounds[2] / scale if bounds else 0
            a,b = end(left),end(right)
            rows.append(dict(kind=kind, y=y+step*i, electron=a, gpui=b, delta=abs(a-b)))
    return rows


# A hover fill can differ from the sidebar by only four channel levels. The general
# image threshold would miss a completely absent highlight. Sample inside the
# measured control, clear of its rounded corners, label and icon.
CONFIG_SCENES = ("config-entry", "hover-config-entry", "config-editor")
CONTROL_PAINT = {
    **{scene:["config-review","config-actions"] for scene in CONFIG_SCENES},
    "recent":["chat-demo","chat-notes","new"], "compact-sidebar":["chat-demo","chat-notes"],
    "hover-hide":["hide"], "hover-expand":["expand"], "hover-new":["new"],
    "hover-models":["Models"], "hover-engine":["Engine"], "hover-chat":["chat-notes"],
    "hover-dots":["chat-demo","options-demo"], "chat-menu":["chat-demo","rename-chat","delete-chat"],
    "hover-rename":["rename-chat"], "hover-delete":["delete-chat"],
    "hover-machine":["machine-row"], "hover-settings":["machine-row","settings"],
    "server":["machine-row","server-current","server-local","server-lab"],
    "hover-server":["server-current","server-local"], "hover-add":["server-add"],
    "models-active":["Models","chat-demo"], "hover-current":["Models"], "engine-active":["Engine","Models"],
    "rename-chat":["chat-confirm"], "empty-name":["chat-confirm"], "delete-chat":["chat-confirm"],
}

@cache
def to_srgb(profile):
    source = ImageCms.getOpenProfile(io.BytesIO(profile))
    return ImageCms.buildTransform(source, ImageCms.createProfile("sRGB"), "RGB", "RGB")


def sample_color(image, point):
    # Chromium filters can paint outside sRGB on wide-gamut displays.
    profile = image.info.get("icc_profile")
    pixel = image.getpixel(point)
    if not profile:
        return list(pixel)
    swatch = Image.new("RGB",(1,1),pixel)
    return list(ImageCms.applyTransform(swatch, to_srgb(profile)).getpixel((0,0)))


def design_bounds(name, anchors):
    """Keep the Electron evidence intact and derive only the requested changes."""
    rect = anchors.get(name)
    if not rect:
        return None
    x,y,w,h = rect
    if name in ("send", "salty-submit"):
        return [x+(w-32)/2, y+(h-32)/2, 32, 32]
    if name.startswith("server-") and "server-menu" in anchors:
        left,_,width,_ = anchors["machine-row"]
        menu,_,old_width,_ = anchors["server-menu"]
        return [left+x-menu, y, w+width-old_width, h]
    return rect


def icon_shift(box, anchors):
    # Server glyphs stay pinned to the left, status marks to the right.
    if "server-menu" not in anchors:
        return 0
    x,y,w,h = box
    left,top,width,height = anchors["server-menu"]
    if not (left <= x+w/2 < left+width and top <= y+h/2 < top+height):
        return 0
    new_left,_,new_width,_ = design_bounds("server-menu", anchors)
    return new_left-left + (new_width-width if x+w/2 > left+width/2 else 0)


def control_paint(scene, anchors, left, right, scale):
    def sample(image, rect):
        x,y,_,h = rect
        return sample_color(image, (round((x+4)*scale), round((y+h/2)*scale)))
    return {name:[sample(left, anchors[name]), sample(right, design_bounds(name, anchors))]
            for name in CONTROL_PAINT.get(scene, [])}


def inspect(folder, scene, width, height):
    screen = SCENES[scene][0]
    key = f"{width}-{scene}"
    ref = read(folder / f"{key}-electron.json", {})
    native = read(folder / f"{key}-gpui.json", {})
    if (width, height) != (ref["width"], ref["height"]) or "top" not in native:
        raise ValueError(f"Invalid capture {key}")
    rect = screen_box(screen, ref)
    left, right = [Image.open(folder / f"{key}-{kind}.png").convert("RGB") for kind in ["electron", "gpui"]]
    scale = left.width / width
    if left.size != right.size or left.height != height * scale:
        raise ValueError(f"Scale mismatch in {key}")
    crop = tuple(round(n * scale) for n in rect)
    a, b = left.crop(crop), right.crop(crop)
    diff, percent = pixel_delta(a, b)
    ImageOps.colorize(diff.point(lambda x: min(255, x * 4)), "#101113", "#ff7a3d").save(folder / f"{key}-diff.png")
    for suffix, image in [("ref", a), ("port", b)]:
        image.save(folder / f"{key}-{suffix}.png")
    names = icon_names()
    icons, controls = [], []
    zoom = "zoom-image" in ref["anchors"]
    prefix = dialog_prefix(screen, ref["anchors"])
    for node in ref["nodes"]:
        if screen == "benchmark" or prefix:
            # The dimmed page underneath still has buttons and icons in the DOM.
            ancestor = node
            while ancestor.get("parent") is not None and ancestor["attrs"].get("role") != "dialog":
                ancestor = ref["nodes"][ancestor["parent"]]
            if ancestor["attrs"].get("role") != "dialog":
                continue
        if zoom and node["box"] != ref["anchors"]["zoom-image"]:
            continue
        x, y, w, h = node["box"]
        if not (rect[0] <= x + w/2 < rect[2] and rect[1] <= y + h/2 < rect[3] and w and h):
            continue
        if node["control"]:
            controls.append({k:node[k] for k in ["attrs","box","visible","text","focus"]})
        if "svg" not in node or not node["visible"]:
            continue
        box = tuple(round(n*scale) for n in (x,y,x+w,y+h))
        dx = round(icon_shift(node["box"], ref["anchors"]) * scale)
        l, r = left.crop(box), right.crop((box[0]+dx, box[1], box[2]+dx, box[3]))
        _, error = pixel_delta(l,r)
        name = names.get(artwork(node["svg"]),node["attrs"].get("class","svg"))
        contrast = lambda im: max(hi-lo for lo,hi in im.getextrema())
        icons.append(dict(name=name, box=node["box"], color=node["style"]["color"], stroke=node["style"]["strokeWidth"],
                          difference=error, blank=contrast(l)>24 and contrast(r)<12))
    comparisons = {}
    for name in ANCHORS:
        if (screen == "benchmark") != (name.startswith(("bench-", "card-")) or name.endswith("-card")):
            continue
        if prefix and not (name.startswith(prefix+"-") or name == "ms-menu"):
            continue
        if not prefix and screen in SERVER_SCREENS and name not in ("top","Salty","add-file") and not name.startswith(("page-","engine-","models-","model-")):
            continue
        if zoom and name != "zoom-image":
            continue
        first, second = ref["anchors"].get(name), native.get(name)
        if first is None and second is None:
            continue
        x, y, w, h = first or second
        if name != "top" and not (rect[0] <= x+w/2 < rect[2]):
            continue
        # Scrolled messages still carry useful geometry for long-history checks.
        if screen=="sidebar" and "chat-dialog" in ref["anchors"] and name not in ("chat-dialog","dialog-heading","chat-name","chat-cancel","chat-confirm"):
            continue
        if screen in ("top", "composer", "mode", "think","sidebar") and name != "top" and not rect[1] <= y+h/2 < rect[3]:
            continue
        target = design_bounds(name, ref["anchors"])
        error = max(abs(u-v) for u,v in zip(target,second)) if target and second else None
        comparisons[name] = dict(electron=first,gpui=second,delta=error)
        if target != first:
            comparisons[name]["target"] = target
    lines = text_extents(left, right, ref, scale) if screen in ("source","image","html","history","salty","engine") else []
    paint = control_paint(scene,ref["anchors"],left,right,scale)
    details = dict(anchors=comparisons,icons=icons,controls=controls,events=ref["events"],lines=lines)
    if paint:
        details["paint"] = paint
    (folder / f"{key}-audit.json").write_text(json.dumps(details,indent=2))
    return dict(scene=scene, width=width, height=height, path=f"{folder.name}/{key}", difference=percent,
                anchors=comparisons, icons=icons, controls=len(controls), lines=lines, paint=paint, fingerprint=hashlib.sha256(
                a.tobytes()+b.tobytes()+json.dumps(details,sort_keys=True).encode()).hexdigest())


def review_status(entry):
    review = entry.get("review")
    if not review:
        return "Pending"
    if review["fingerprint"] != entry["fingerprint"]:
        return "Changed since review"
    return review["decision"]


def report(folder, cases):
    database = read(OUT / "status.json", {})
    by_screen = {}
    for scene, width, height in cases:
        by_screen.setdefault(SCENES[scene][0],[]).append(inspect(folder,scene,width,height))
    for screen, results in by_screen.items():
        entry = database.setdefault(screen,{})
        fingerprint = hashlib.sha256("".join(c["fingerprint"] for c in results).encode()).hexdigest()
        entry.update(cases=results, fingerprint=fingerprint)
    save(database)
    for screen in ("files","source","image","html","changes","branches","history"):
        for entry in by_screen.get(screen, []):
            check_project(entry)
    for screen in ("top","chat","composer","mode","think"):
        for entry in by_screen.get(screen, []):
            check_composer(entry)
    for screen in ("sidebar","servers"):
        for entry in by_screen.get(screen, []):
            check_sidebar(entry)
    for entry in by_screen.get("benchmark", []):
        check_benchmark(entry)
    for screen in (*SERVER_SCREENS, *DIALOGS):
        for entry in by_screen.get(screen, []):
            if screen in DIALOGS or entry["scene"] == "switch-dialog":
                check_dialog(entry)
            else:
                check_server_page(entry)
    for entry in by_screen.get("salty", []):
        check_salty(entry)


def paint_errors(case):
    errors = set()
    for control in CONTROL_PAINT.get(case["scene"], []):
        pair = case.get("paint",{}).get(control)
        if not pair or any(abs(a-b)>2 for a,b in zip(*pair)):
            errors.add(f"{control} fill")
    return errors


def check_benchmark(case):
    required = {"bench-dialog", "bench-heading", "bench-summary", "bench-cancel"}
    errors = set()
    if case["scene"] == "bench-result":
        required = {"bench-card", "close-card", "again-card", "card-style", "copy-card", "save-card", "card-note"}
        expected = {"card-close","card-swap","card-copy","card-down"}
        errors.update(expected.difference(icon["name"] for icon in case["icons"] if not icon["blank"]))
    elif case["scene"] == "bench-running":
        required.update(f"bench-step-{i}" for i in range(4))
    else:
        required.add("bench-confirm")
    errors.update(required.difference(case["anchors"]))
    errors.update(key for key, a in case["anchors"].items() if a["delta"] is None or a["delta"] > 1)
    if errors:
        raise ValueError(f"{case['path']} differs at {sorted(errors)}")


def check_dialog(case):
    scene = case["scene"]
    if scene.startswith("model-dialog"):
        required = {"ms-dialog", "ms-head", "ms-form", "ms-context", "ms-quick", "ms-plan", "ms-cancel", "ms-save"}
        if scene.endswith(("loading", "refused", "update")):
            required.add("ms-empty")
            if scene.endswith("update"):
                required.add("ms-update")
        else:
            required.update(("ms-bar", "ms-legend", "ms-verdict", "ms-gpu", "ms-kv", "ms-note"))
        if scene.endswith(("-2", "-4", "-8")):
            required.add("ms-mode")
    elif scene.startswith("fit-dialog"):
        required = {"fit-dialog", "fit-heading", "fit-verdict", "fit-bars", "fit-legend", "fit-kv"}
    elif scene.startswith("agent-dialog"):
        required = {"agent-dialog", "agent-heading", "agent-body", "agent-tool", "agent-timeout", "agent-output",
                    "agent-sub", "agent-edit", "agent-round", "agent-prompt"}
    else:
        required = {"switch-dialog", "switch-heading", "switch-summary", "switch-cancel", "switch-confirm"}
    if scene.endswith("menu"):
        required.add("ms-menu")
    errors = required.difference(case["anchors"])
    errors.update(k for k,v in case["anchors"].items() if v["delta"] is None or v["delta"] > 1)
    if errors:
        raise ValueError(f"{case['path']} differs at {sorted(errors)}")


def check_server_page(case):
    scene = case["scene"]
    required = {"top", "Salty", "page-title", "page-sub"}
    if scene.startswith("models-"):
        required.update(["models-search","models-input","models-list","add-file"])
        if scene == "models-empty":
            required.add("models-empty")
        else:
            required.update(["model-0","model-fit-0","model-gear-0","model-speed-0"])
        if scene == "models-transfer":
            required.update(["model-pause-2","model-cancel-2"])
        if scene == "models-catalog":
            required.update(["model-bench-0","model-use-1","model-get-2","model-cancel-3","model-6"])
    else:
        required.update(["engine-actions","engine-version-toggle","engine-config","engine-log"])
        if scene not in ("engine-versions", "engine-download"):
            required.add("engine-hardware")
        if scene in ("engine-running","engine-experts","engine-idle","engine-asleep"):
            required.update(["engine-stats","engine-stop",*(f"engine-detail-{i}" for i in range(3))])
            if scene in ("engine-running","engine-experts"):
                required.update(["engine-requests","engine-slot-0","engine-sleep","engine-unload"])
            else:
                required.update(["engine-no-requests","engine-wake" if scene == "engine-asleep" else "engine-load"])
        else:
            required.update(["engine-status",{"engine-empty":"engine-models","engine-starting":"engine-cancel"}.get(scene,"engine-start")])
        if scene == "engine-versions":
            required.update(["engine-versions","engine-switch-1","engine-switch-2","engine-previous"])
        if scene == "engine-download":
            required.update(("engine-versions", "engine-version-2", "engine-progress", "engine-progress-fill"))
            names = ("engine-version-2", "engine-progress", "engine-progress-fill")
            row, track, fill = (case["anchors"].get(k, {}).get("gpui") for k in names)
            if row and track and fill:
                x,y,w,h = row
                a,b,c,d = track
                if not (x < a < a+c < x+w and y < b < b+d < y+h and 0 < fill[2] <= c):
                    raise ValueError(f"{case['path']} progress outside version row")
        if scene == "engine-doctor":
            required.update(["engine-checks","engine-check-0","engine-check-1"])
    errors = required.difference(case["anchors"])
    errors.update(name for name, a in case["anchors"].items() if a["delta"] is None or a["delta"] > 1)
    errors.update(icon["name"] for icon in case["icons"] if icon["blank"])
    details = [line for line in case["lines"] if line["kind"] == "engine detail"]
    if "engine-stats" in required and len(details) != 3:
        errors.add("missing card descriptions")
    for line in details:
        if line["delta"] > 1:
            errors.add(f"clipped card description at {line['y']}")
    if errors:
        raise ValueError(f"{case['path']} differs at {sorted(errors)}")


def check_sidebar(case):
    name = case["scene"]
    required = {"sidebar","brand","hide","new","Models","Engine","chat-list","group-Today","group-Yesterday",
                "group-Earlier","chat-demo","chat-notes","chat-planning","chat-setup","machine-row",
                "machines","machine-name","settings"}
    if name in ("hidden-sidebar","hover-expand"):
        required = {"expand","top","chat-tools"}
    if name in ("chat-menu","hover-rename","hover-delete"):
        required.update(["chat-menu","rename-chat","delete-chat","options-demo"])
    if name in ("server","hover-server","hover-add"):
        required.update(["server-menu","server-current","server-local","server-lab","server-add"])
    if name in ("rename-chat","empty-name","delete-chat"):
        required = {"chat-dialog","dialog-heading","chat-cancel","chat-confirm"}
        if name != "delete-chat":
            required.add("chat-name")
    if name=="hover-chat":
        required.add("options-notes")
    if name=="hover-dots":
        required.add("options-demo")
    errors = required.difference(case["anchors"])
    for key,value in case["anchors"].items():
        if value["delta"] is None or value["delta"]>1:
            errors.add(key)
    errors.update(icon["name"] for icon in case["icons"] if icon["blank"])
    errors.update(paint_errors(case))
    if errors:
        raise ValueError(f"{case['path']} differs at {sorted(errors)}")


def check_project(case):
    name = case["scene"]
    required = {"panel", "panel-heading", "Files", "Changes", "Salty"}
    if name == "zoom":
        required = {"zoom-image"}
    if name in ("tree", "back", "expanded", "modified"):
        required.add("first-file")
    if name in ("text","svg","svg-source","html","html-source","raster","large","missing"):
        required.update(["files-back","file-path"])
        if name not in ("large","missing"):
            required.add("file-save")
        if name not in ("large","missing","raster"):
            required.add("file-copy")
    if name in ("text","svg-source","html-source"):
        required.update(["file-attach","file-code"])
    if name in ("html","html-source","svg","svg-source"):
        required.add("view-source")
    if name == "html":
        required.update(["reload-preview","html-preview"])
    if name in ("raster","svg"):
        required.update(["file-meta","project-image"])
    if name in ("dirty","collapsed","clean","history","revision","branches","actions"):
        required.update(["git-view","git-refresh","git-menu","branch-menu"])
    if name in ("branches","actions"):
        required.add("git-popover")
    if name in ("dirty","collapsed"):
        required.update(["git-message","git-commit","first-change"])
    if name in ("history","revision"):
        required.add("git-revision")
    if name in ("git-no-folder","no-repository","clean"):
        required.add("git-empty")
    errors = required.difference(case["anchors"])
    for key, value in case["anchors"].items():
        if value["delta"] is None or value["delta"] > 1:
            errors.add(key)
    errors.update(icon["name"] for icon in case["icons"] if icon["blank"])
    if name in ("text","svg-source","html-source","history","revision") and not case["lines"]:
        errors.add("missing text")
    for line in case["lines"]:
        if line["delta"] > 3:
            errors.add(f"{line['kind']} at y={line['y']}")
    if errors:
        raise ValueError(f"{case['path']} differs at {sorted(errors)}")


def check_composer(case):
    name = case["scene"]
    required = {"top"}
    if name == "chat-title":
        required.update(["chat-title","chat-folder","chat-tools","Files","Changes","Salty"])
    else:
        required.update(["chat-composer","chat-input","plus","mode","think","send"])
    if name in ("permissions","automatic","thinking"):
        required.add("composer-menu")
    if name in ("permissions","automatic"):
        required.update(["ask","auto"])
    if name in ("no-folder","selected-folder"):
        required.update(["pick-first","pick-other","pick-title","pick-sub","chat-tools"])
    if name == "selected-folder":
        required.add("chat-folder")
    errors = required.difference(case["anchors"])
    fixed = {"top","chat-composer","chat-input","plus","send","Files","Changes","Salty"}
    for key, value in case["anchors"].items():
        if value["delta"] is None or value["delta"] > (0 if key in fixed else 1):
            errors.add(key)
    errors.update(icon["name"] for icon in case["icons"] if icon["blank"])
    if errors:
        raise ValueError(f"{case['path']} differs at {sorted(errors)}")


def check_salty(case):
    name = case["scene"]
    required = {"Salty", "panel", "panel-heading", "salty-input", "salty-composer", "salty-submit", "salty-turns"}
    if name in CONFIG_SCENES:
        required.update(["config-actions", "config-review", "config-copy"])
    if name in ("greeting", "reset"):
        required.update(["salty-first", "salty-greeting"])
    else:
        required.update(["new-salty", "salty-question", "salty-answer"])
    if name in ("folded", "activity", "thought", "tool-result"):
        required.add("activity-header")
    if name in ("activity", "thought", "tool-result"):
        required.update(["activity-list", "activity-step", "activity-thought"])
        if len(case["lines"]) != 5 or any(line["delta"] > 3 for line in case["lines"]):
            raise ValueError(f"{case['path']} clipped or missing activity label")
    if name in ("thought", "tool-result"):
        required.add("activity-detail")
    errors = required.difference(case["anchors"])
    errors.update(paint_errors(case))
    for key, value in case["anchors"].items():
        tolerance = 1 if key.startswith(("activity-","config-")) or key in ("salty-question", "salty-answer", "salty-first", "salty-greeting") else 0
        if value["delta"] is None or value["delta"] > tolerance:
            errors.add(key)
    for icon in case["icons"]:
        if icon["blank"]:
            errors.add(icon["name"])
    if errors:
        raise ValueError(f"{case['path']} differs at {sorted(errors)}")


def save(database):
    OUT.mkdir(exist_ok=True)
    (OUT / "status.json").write_text(json.dumps(database,indent=2)+"\n")
    data=[]
    for key,title,scope in SCREENS:
        entry=database.get(key,{})
        data.append(dict(key=key,title=title,scope=scope,review=review_status(entry),migration=entry.get("migration","Unchecked"),
                         note=entry.get("note",""),feedback=entry.get("review",{}).get("feedback",""),cases=entry.get("cases",[])))
    html=(HERE/"review.html").read_text().replace("/*ROWS*/",json.dumps(data).replace("<","\\u003c"))
    (OUT / "index.html").write_text(html.replace("DEFAULT_SCREEN", ""))
    for row in data:
        if row["cases"]:
            (OUT / (row["key"] + ".html")).write_text(html.replace("DEFAULT_SCREEN", row["key"]))
    print(OUT/"index.html")


if __name__ == "__main__":
    parser=argparse.ArgumentParser()
    parser.add_argument("screen",choices=[s[0] for s in SCREENS])
    choice=parser.add_mutually_exclusive_group(required=True)
    choice.add_argument("--migration",choices=["Unchecked","Partial","Migrated"])
    choice.add_argument("--review",choices=["Approved","Changes requested"])
    parser.add_argument("--note",required=True)
    args=parser.parse_args()
    database=read(OUT/"status.json",{})
    entry=database.setdefault(args.screen,{})
    if args.review:
        if not entry.get("cases"):
            parser.error("Review requires captured evidence")
        entry["review"]=dict(decision=args.review,feedback=args.note,fingerprint=entry["fingerprint"])
    else:
        entry.update(migration=args.migration,note=args.note)
    save(database)
