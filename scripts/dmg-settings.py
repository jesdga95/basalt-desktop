# The Basalt disk image: the app, a link to /Applications and an arrow between them. Read by dmgbuild (see make-dmg.sh).
# `defines` holds app (the .app to put in) and root (the repository). No Finder, no AppleScript.
import os

app = defines["app"]  # noqa: F821
root = defines["root"]  # noqa: F821
name = os.path.basename(app.rstrip("/"))

format = "UDZO"
filesystem = "HFS+"
files = [app]
symlinks = {"Applications": "/Applications"}
# background.png beside background@2x.png: dmgbuild joins them into one multi-resolution picture
background = os.path.join(root, "desktop/assets/dmg/background.png")
# 660 x 400 points of picture, and the title bar
window_rect = ((200, 140), (660, 428))
default_view = "icon-view"
icon_size = 128
text_size = 13
icon_locations = {name: (170, 185), "Applications": (490, 185)}
show_status_bar = False
show_tab_view = False
show_toolbar = False
show_pathbar = False
show_sidebar = False
arrange_by = None
