#!/usr/bin/env python3
"""Faux Hyprland pour l'e2e : socket de commandes + socket d'événements.
Usage : fake_hyprland.py DOSSIER MONITEUR. Chaque ligne ajoutée au fichier DOSSIER/events.in
est diffusée sur .socket2.sock (ex. « fullscreen>>1 »)."""
import json, os, socket, sys, threading, time
d, mon = sys.argv[1], sys.argv[2]
os.makedirs(d, exist_ok=True)
open(os.path.join(d, "events.in"), "a").close()

def listen(name):
    p = os.path.join(d, name)
    if os.path.exists(p): os.unlink(p)
    s = socket.socket(socket.AF_UNIX); s.bind(p); s.listen(8); return s

fs = {"on": False}  # un plein écran est-il actif ? (suit les événements fullscreen>>0/1)

def commands(s):
    while True:
        c, _ = s.accept()
        req = c.recv(4096).decode().strip()
        if req == "j/activeworkspace": out = json.dumps({"id": 1, "monitor": mon})
        elif req == "j/workspaces": out = json.dumps([{"id": 1, "monitor": mon, "hasfullscreen": fs["on"]}])
        elif req == "j/monitors": out = json.dumps([{"name": mon, "activeWorkspace": {"id": 1, "name": "1"}}])
        elif req == "reload": out = "ok"
        else: out = ""
        c.sendall(out.encode()); c.close()

clients, lock = [], threading.Lock()
def accept_events(s):
    while True:
        c, _ = s.accept()
        with lock: clients.append(c)

threading.Thread(target=commands, args=(listen(".socket.sock"),), daemon=True).start()
threading.Thread(target=accept_events, args=(listen(".socket2.sock"),), daemon=True).start()
pos = 0
while True:
    with open(os.path.join(d, "events.in")) as f:
        f.seek(pos); lines = f.readlines(); pos = f.tell()
    for l in lines:
        if l.startswith("fullscreen>>"): fs["on"] = l.strip().endswith("1")
        with lock:
            for c in list(clients):
                try: c.sendall(l.encode())
                except OSError: clients.remove(c)
    time.sleep(0.1)
