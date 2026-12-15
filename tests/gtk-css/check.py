"""Valide un CSS avec l'analyseur de GTK 4 (libgtk-4, via ctypes : ni PyGObject ni affichage requis).
Usage : check.py fichier.css   (code de sortie 1 s'il y a une erreur ou un avertissement)"""
import ctypes, sys
gtk = ctypes.CDLL("libgtk-4.so.1")
gobj = ctypes.CDLL("libgobject-2.0.so.0")
glib = ctypes.CDLL("libglib-2.0.so.0")
gtk.gtk_css_provider_new.restype = ctypes.c_void_p
gtk.gtk_css_provider_load_from_string.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
gtk.gtk_css_section_get_start_location.argtypes = [ctypes.c_void_p]
class Loc(ctypes.Structure):
    _fields_ = [("bytes", ctypes.c_size_t), ("chars", ctypes.c_size_t), ("lines", ctypes.c_size_t),
                ("line_bytes", ctypes.c_size_t), ("line_chars", ctypes.c_size_t)]
gtk.gtk_css_section_get_start_location.restype = ctypes.POINTER(Loc)
class GErr(ctypes.Structure):
    _fields_ = [("domain", ctypes.c_uint32), ("code", ctypes.c_int), ("message", ctypes.c_char_p)]
errs = []
CB = ctypes.CFUNCTYPE(None, ctypes.c_void_p, ctypes.c_void_p, ctypes.POINTER(GErr), ctypes.c_void_p)
def on_err(prov, section, err, data):
    loc = gtk.gtk_css_section_get_start_location(section)
    errs.append((loc.contents.lines + 1, err.contents.message.decode()))
cb = CB(on_err)
css = open(sys.argv[1], "rb").read()
p = gtk.gtk_css_provider_new()
gobj.g_signal_connect_data.argtypes = [ctypes.c_void_p, ctypes.c_char_p, CB, ctypes.c_void_p, ctypes.c_void_p, ctypes.c_int]
gobj.g_signal_connect_data(p, b"parsing-error", cb, None, None, 0)
gtk.gtk_css_provider_load_from_string(p, css)
lines = css.decode().split("\n")
for ln, msg in errs:
    print(f"ligne {ln}: {msg}\n    > {lines[ln-1].strip()[:120] if ln-1 < len(lines) else ''}")
print(f"GTK {gtk.gtk_get_minor_version()} : {len(errs)} problème(s)")
sys.exit(1 if errs else 0)
