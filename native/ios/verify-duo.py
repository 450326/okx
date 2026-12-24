"""Check each transition against the simulator, the actual PNG and the Slint event loop."""
import json
import struct
import sys
from pathlib import Path

POSES = (
    ("01-market-cover", 0, 0),
    ("02-market-inner", 180, 0),
    ("03-market-refold", 0, 0),
    ("04-trade-cover", 0, 1),
    ("05-trade-inner", 180, 1),
    ("06-trade-half", 90, 1),
    ("07-trade-refold", 0, 1),
)


def require(condition, name, reason):
    if not condition:
        raise ValueError(f"{name}: {reason}")


def verify(directory, pid):
    serial = 0
    panels = {}
    for name, angle, page in POSES:
        stem = directory / ("Duo-" + name)
        state = json.loads(stem.with_suffix(".json").read_text())
        ui = state["ui"]
        require(state["angle"] is not None and abs(state["angle"] - angle) < 1, name, "wrong hinge angle")
        displays = state["displays"]
        require(len(displays) == 2 and len({d["id"] for d in displays}) == 2, name, "expected two distinct displays")
        active = [d for d in displays if d["active"]]
        require(len(active) == 1 and active[0]["name"] == state["display"] == state["active"],
                name, "wrong screenshot display")
        panel = active[0]
        require(panel["backlight"] != "off", name, "inactive display")
        require(ui["pid"] == pid and ui["serial"] > serial, name, "restarted app or stale frame")
        serial = ui["serial"]
        require(ui["local"] and ui["page"] == page and ui["searchPreserved"], name, "lost market search or page")
        if page == 1:
            require(ui["draftPreserved"] and ui["chart"], name, "lost chart, limit price or quantity")
        with stem.with_suffix(".png").open("rb") as image:
            header = image.read(24)
        require(header[:8] == b"\x89PNG\r\n\x1a\n" and header[12:16] == b"IHDR", name, "invalid PNG")
        pixels = sorted(struct.unpack(">II", header[16:24]))
        require(pixels == sorted(panel["size"]), name, "image dimensions differ from active display")
        window = sorted([ui["width"] * ui["scale"], ui["height"] * ui["scale"]])
        require(all(abs(a-b) <= 3 for a, b in zip(pixels, window)), name, "window does not fill the screen")
        if angle in (0, 180):
            inner = angle == 180
            # CoreDevice's primary flag is true for the cover on current runtimes.
            # Identify panels by their relative native area and track IDs across folds.
            other = next(d for d in displays if d["id"] != panel["id"])
            other_area = other["size"][0] * other["size"][1]
            area = pixels[0] * pixels[1]
            require(area != other_area and (area > other_area) == inner,
                    name, "active screen does not match the requested fold")
            require(ui["wide"] == inner, name, "expected two panes inside and one on the cover")
            if page == 0:
                require(ui["chart"] == inner, name, "market chart layout did not follow the screen")
            key = (panel["id"], pixels)
            require(panels.setdefault(angle, key) == key, name, "return to a different panel")
        print(f"{name}  {angle}°  {panel['name']}  {pixels}  frame={serial}  wide={ui['wide']}")
    require(panels[0][0] != panels[180][0] and panels[0][1] != panels[180][1], "cycle", "no display change")


if __name__ == "__main__":
    verify(Path(sys.argv[1]), int(sys.argv[2]))
