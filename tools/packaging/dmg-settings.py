import os
format = "UDZO"
files = [os.path.abspath("Jarvis.app")]
symlinks = {"Applications": "/Applications"}
background = os.environ["JARVIS_DMG_BACKGROUND"]
window_rect = ((150, 140), (660, 430))
icon_locations = {"Jarvis.app": (158, 209), "Applications": (502, 209)}
icon_size = 108
text_size = 14
default_view = "icon-view"
arrange_by = None
show_status_bar = False
show_toolbar = False
show_pathbar = False
show_sidebar = False
show_tab_view = False
show_icon_preview = False
