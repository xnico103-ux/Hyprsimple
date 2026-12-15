"""Maquette GTK 4 de la barre Ironbar (mêmes noms de nœuds, classes et ids) et d'un popup calendrier,
pour voir un CSS généré. Nécessite un affichage Wayland (sway headless) et grim.
Usage : mock.py ironbar.css sortie.png"""
import ctypes, sys, subprocess, time, os
L = ctypes.CDLL("libgtk-4.so.1"); G = ctypes.CDLL("libgobject-2.0.so.0"); GL = ctypes.CDLL("libglib-2.0.so.0")
V = ctypes.c_void_p; S_ = ctypes.c_char_p
for n, r in [("gtk_window_new", V), ("gtk_box_new", V), ("gtk_label_new", V), ("gtk_button_new_with_label", V),
             ("gtk_calendar_new", V), ("gtk_popover_new", V), ("gtk_css_provider_new", V), ("gdk_display_get_default", V),
             ("gtk_menu_button_new", V)]:
    getattr(L, n).restype = r
L.gtk_box_new.argtypes = [ctypes.c_int, ctypes.c_int]
L.gtk_label_new.argtypes = [S_]; L.gtk_button_new_with_label.argtypes = [S_]
for n in ["gtk_widget_set_name"]: getattr(L, n).argtypes = [V, S_]
L.gtk_widget_add_css_class.argtypes = [V, S_]
L.gtk_box_append.argtypes = [V, V]
L.gtk_window_set_child.argtypes = [V, V]
L.gtk_window_set_default_size.argtypes = [V, ctypes.c_int, ctypes.c_int]
L.gtk_widget_set_valign.argtypes = [V, ctypes.c_int]
L.gtk_widget_set_hexpand.argtypes = [V, ctypes.c_int]
L.gtk_widget_set_size_request.argtypes = [V, ctypes.c_int, ctypes.c_int]
L.gtk_css_provider_load_from_string.argtypes = [V, S_]
L.gtk_style_context_add_provider_for_display.argtypes = [V, V, ctypes.c_uint]
L.gtk_popover_set_child.argtypes = [V, V]
L.gtk_widget_set_parent.argtypes = [V, V]
L.gtk_popover_popup.argtypes = [V]
L.gtk_popover_set_has_arrow.argtypes = [V, ctypes.c_int]
L.gtk_widget_set_halign.argtypes = [V, ctypes.c_int]
L.gtk_widget_set_tooltip_text.argtypes = [V, S_]
L.gtk_window_present.argtypes = [V]
L.gtk_widget_set_margin_top.argtypes = [V, ctypes.c_int]
css, out = sys.argv[1], sys.argv[2]
assert L.gtk_init_check()
p = L.gtk_css_provider_new(); L.gtk_css_provider_load_from_string(p, open(css, "rb").read())
L.gtk_style_context_add_provider_for_display(L.gdk_display_get_default(), p, 800)
def box(name=None, cls=(), horiz=True, spacing=0):
    b = L.gtk_box_new(0 if horiz else 1, spacing)
    if name: L.gtk_widget_set_name(b, name.encode())
    for c in cls: L.gtk_widget_add_css_class(b, c.encode())
    return b
def label(text, name=None, cls=("label",)):
    l = L.gtk_label_new(text.encode())
    if name: L.gtk_widget_set_name(l, name.encode())
    for c in cls: L.gtk_widget_add_css_class(l, c.encode())
    return l
def button(text, name=None, cls=()):
    b = L.gtk_button_new_with_label(text.encode())
    if name: L.gtk_widget_set_name(b, name.encode())
    for c in cls: L.gtk_widget_add_css_class(b, c.encode())
    return b
win = L.gtk_window_new(); L.gtk_window_set_default_size(win, 1000, 360)
root = box(horiz=False)
bar = box("bar", horiz=True); L.gtk_widget_set_size_request(bar, -1, 32)
start = box("start"); center = box("center"); end = box("end", spacing=0)
L.gtk_widget_set_hexpand(start, 1); L.gtk_widget_set_hexpand(center, 1); L.gtk_widget_set_hexpand(end, 1)
L.gtk_widget_set_halign(center, 3); L.gtk_widget_set_halign(end, 2)
ws = box(cls=("workspaces",))
for i, st in enumerate(["focused", "visible", "inactive", "urgent"], 1):
    b = button(str(i), cls=("item", st)); L.gtk_box_append(ws, b)
L.gtk_box_append(start, ws)
clock = button("", "hs-clock-btn", ("clock",))
L.gtk_box_append(center, label("mar. 15 déc. 14:32", "hs-clock"))
L.gtk_box_append(end, label("CPU 12%  RAM 41%", "hs-sysinfo"))
tray = box(cls=("tray",))
for t in ["◐", "◆"]:
    L.gtk_box_append(tray, button(t, cls=("item",)))
L.gtk_box_append(end, tray)
pb = box("hs-panel"); L.gtk_box_append(pb, button("≡")); L.gtk_box_append(end, pb)
for w in (start, center, end): L.gtk_box_append(bar, w)
L.gtk_box_append(root, bar)
spacer = box(); L.gtk_widget_set_size_request(spacer, -1, 20); L.gtk_box_append(root, spacer)
anchor = button("anchor-popup"); L.gtk_widget_set_halign(anchor, 3); L.gtk_box_append(root, anchor)
L.gtk_window_set_child(win, root)
pop = L.gtk_popover_new()
pc = box("", cls=("popup", "popup-clock"), horiz=False)
pc_l = label("14:32:07", None, ("calendar-clock",)); L.gtk_box_append(pc, pc_l)
cal = L.gtk_calendar_new(); L.gtk_widget_add_css_class(cal, b"calendar"); L.gtk_box_append(pc, cal)
L.gtk_popover_set_child(pop, pc); L.gtk_widget_set_parent(pop, anchor)
L.gtk_window_present(win)
def pump(n=60):
    ctx = GL.g_main_context_default.restype = V
    c = GL.g_main_context_default()
    GL.g_main_context_iteration.argtypes = [V, ctypes.c_int]
    t = time.time()
    while time.time() - t < n / 20:
        GL.g_main_context_iteration(c, 0); time.sleep(0.02)
pump(40); L.gtk_popover_popup(pop); pump(60)
subprocess.run(["grim", out], check=True)
