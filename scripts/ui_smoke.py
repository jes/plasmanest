#!/usr/bin/env python3
"""Drive the real portable executable through X11; no app-only test hooks."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

from PIL import Image, ImageChops
from Xlib import X, display, protocol

ROOT = Path(__file__).resolve().parent.parent
BINARY = Path(os.environ.get("PLASMANEST_BINARY", ROOT / "dist/plasmanest"))
ARTIFACTS = ROOT / "dist" / "smoke"
ARTIFACTS.mkdir(parents=True, exist_ok=True)


def command(*args):
    return subprocess.check_output(["xdotool", *map(str, args)], text=True).strip()


with tempfile.TemporaryDirectory(prefix="plasmanest-ui-") as temporary:
    temporary = Path(temporary)
    source = temporary / "bracket.svg"
    shutil.copyfile(ROOT / "examples/bracket.svg", source)
    project = temporary / "job.plasmanest"
    output = temporary / "job.nc"
    log = open(ARTIFACTS / "stderr.log", "w+")
    env = dict(os.environ, GDK_BACKEND="x11", GSK_RENDERER="cairo", GTK_USE_PORTAL="0",
               DBUS_SESSION_BUS_ADDRESS="unix:path=" + str(temporary / "no-session-bus"),
               XDG_CONFIG_HOME=str(temporary / "config"), XDG_DATA_HOME=str(temporary / "data"))
    process = subprocess.Popen([str(BINARY)], stderr=log, stdout=log, env=env)
    window = None

    def screenshot(name, whole_desktop=False):
        d = display.Display()
        w = d.screen().root if whole_desktop else d.create_resource_object("window", int(window))
        g = w.get_geometry()
        raw = w.get_image(0, 0, g.width, g.height, X.ZPixmap, 0xFFFFFFFF)
        image = Image.frombytes("RGB", (g.width, g.height), raw.data, "raw", "BGRX")
        image.save(ARTIFACTS / name)
        d.close()
        return image

    def wait(condition, message, timeout=8):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if condition():
                return
            assert process.poll() is None, (message, (ARTIFACTS / "stderr.log").read_text())
            time.sleep(0.05)
        screenshot("failure.png")
        raise AssertionError(message)

    def click(x, y, button=1):
        command("mousemove", "--window", window, x, y, "click", button)
        time.sleep(0.2)

    def key(keys):
        command("key", "--clearmodifiers", keys)
        time.sleep(0.2)

    def native_dialogs():
        result = subprocess.run(["xdotool", "search", "--onlyvisible", "--name",
                                 "^(Open project or import parts|Save Plasmanest project|Save GRBL G-code)$"],
                                capture_output=True, text=True)
        return result.stdout.strip().splitlines()

    def enter_path(path):
        wait(lambda: bool(native_dialogs()), "Native file picker did not appear")
        picker = native_dialogs()[0]
        command("windowfocus", picker)
        key("ctrl+l")
        key("ctrl+a")
        # Paste atomically so GTK filename completion cannot rewrite a suffix
        # halfway through simulated per-character typing.
        subprocess.run(["xclip", "-selection", "clipboard"], input=str(path), text=True, check=True,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        key("ctrl+v")
        key("Return")
        time.sleep(0.3)
        if native_dialogs():
            key("Return")
        wait(lambda: not native_dialogs(), "Native file picker did not accept the filename")
        command("windowfocus", window)
        time.sleep(0.2)

    def saved_count(count):
        try:
            return len(json.loads(project.read_text())["instances"]) == count
        except (OSError, ValueError):
            return False

    try:
        window = command("search", "--sync", "--class", "Plasmanest").splitlines()[0]
        command("windowfocus", window)
        time.sleep(0.6)
        screenshot("01-blank.png")

        # Exercise the actual native helper rather than an application file browser.
        key("ctrl+o")
        enter_path(source)
        wait(lambda: "*" in command("getwindowname", window), "Geometry was not imported")
        time.sleep(0.5)
        key("ctrl+s")
        enter_path(project)
        wait(lambda: saved_count(1), "Project was not saved")
        p = json.loads(project.read_text())
        assert any(v["bulge"] for c in p["definitions"][0]["contours"] for v in c["vertices"])

        assert p["width"] == 400 and p["height"] == 300
        assert all(p["material"][key] is None for key in ("kerf", "feed", "pierce_delay"))
        assert p["lead_in"] == 5 and p["lead_out"] == 1
        # Geometry-only imports remain incomplete until cutting values are supplied.
        p["material"] = dict(name="Synthetic smoke settings", kerf=1.2, feed=1500, pierce_delay=0.5)
        p["lead_in"], p["lead_out"] = 3, 0
        project.write_text(json.dumps(p))
        key("ctrl+o")
        enter_path(project)
        time.sleep(0.5)
        before_pan = screenshot("01-before-pan.png")
        command("mousemove", "--window", window, 750, 400, "mousedown", 3)
        time.sleep(0.1)
        command("mousemove", "--window", window, 780, 420)
        time.sleep(0.1)
        command("mousemove", "--window", window, 810, 440)
        time.sleep(0.2)
        held = screenshot("01-pan-held.png")
        time.sleep(0.4)
        still = screenshot("01-pan-still.png")
        canvas_box = (220, 110, 900, 870)
        assert ImageChops.difference(held.crop(canvas_box), still.crop(canvas_box)).getbbox() is None, "Pan snapped back while stationary"
        assert ImageChops.difference(before_pan.crop(canvas_box), still.crop(canvas_box)).getbbox() is not None, "Pan did not move the canvas"
        command("mouseup", 3)
        time.sleep(0.2)
        released = screenshot("01-pan-released.png")
        assert ImageChops.difference(still.crop(canvas_box), released.crop(canvas_box)).getbbox() is None, "Pan snapped back on release"
        command("mousemove", "--window", window, 675, 20)
        time.sleep(0.15)
        no_tip = screenshot("01-before-tooltip.png")
        time.sleep(0.7)
        tip = screenshot("01-tooltip.png")
        assert ImageChops.difference(no_tip.crop((640, 40, 980, 100)), tip.crop((640, 40, 980, 100))).getbbox() is not None, "Toolbar tooltip did not appear"

        click(100, 143)  # first imported file
        click(585, 20)   # copies toolbar
        screenshot("02-copy-dialog.png")
        click(470, 534)  # Add copies (linked by default)
        key("ctrl+s")
        wait(lambda: saved_count(2), "Linked copy was not created")
        p = json.loads(project.read_text())
        assert len(p["definitions"]) == 1
        assert p["instances"][0]["definition"] == p["instances"][1]["definition"]

        click(541, 20)   # shared mirror
        key("ctrl+s")
        wait(lambda: json.loads(project.read_text())["definitions"][0]["mirror"], "Mirror did not apply")

        click(585, 20)
        click(430, 501)  # independent radio
        click(470, 534)
        key("ctrl+s")
        wait(lambda: saved_count(3), "Independent copy was not created")
        p = json.loads(project.read_text())
        assert len(p["definitions"]) == 2
        independent_id = p["instances"][2]["definition"]
        click(541, 20)
        key("ctrl+s")
        p = json.loads(project.read_text())
        assert not p["definitions"][0]["mirror"]
        assert next(d for d in p["definitions"] if d["id"] == independent_id)["mirror"]

        # Saved projects can be replaced through the same Open action.
        # A smaller sheet makes canvas editing and toolpaths easier to inspect.
        p["width"], p["height"] = 240, 140
        project.write_text(json.dumps(p))
        key("ctrl+o")
        enter_path(project)
        time.sleep(0.6)
        screenshot("03-project-opened.png")

        click(750, 20)   # Nest settings
        click(580, 270)  # actual Nest action
        time.sleep(0.7)
        screenshot("04-nesting-progress.png")
        time.sleep(10.3)
        key("ctrl+s")
        wait(lambda: saved_count(3), "Nesting did not retain requested instances")
        p = json.loads(project.read_text())
        assert all(i["enabled"] for i in p["instances"]), p["instances"]
        assert len({(round(i["position"]["x"], 3), round(i["position"]["y"], 3)) for i in p["instances"]}) == 3
        subprocess.run([str(BINARY), "--check", str(project)], check=True)
        screenshot("04-arranged.png")

        click(950, 20)   # Post-process validates and then opens Save G-code
        time.sleep(1)
        screenshot("05-gcode-save.png", whole_desktop=True)
        enter_path(output)
        wait(output.exists, "G-code was not written")
        code = output.read_text()
        assert "G2 X" in code and "G3 X" in code and "M3 S" in code and "G4 P" in code
        assert "(Cut 1:" in code and code.endswith("M2 (End of job)\n")
        assert "G91.1" not in code

        # Presets live outside projects and require explicit selection each time.
        key("Escape")
        click(1010, 400)  # Save / update preset in Project properties
        preset_file = temporary / "config/plasmanest/presets.json"
        wait(preset_file.exists, "Cutting preset was not saved")
        assert json.loads(preset_file.read_text())[0]["material"]["feed"] == 1500

        # A clean New action returns to an empty project; it must not import a
        # project as geometry or confuse G-code export with project saving.
        key("ctrl+n")
        wait(lambda: command("getwindowname", window).startswith("Untitled"), "New project shortcut failed")
        blank_project = temporary / "blank.plasmanest"
        key("ctrl+s")
        enter_path(blank_project)
        blank = json.loads(blank_project.read_text())
        assert all(blank["material"][k] is None for k in ("kerf", "feed", "pierce_delay"))
        assert blank["lead_in"] == 5 and blank["lead_out"] == 1
        assert blank["gcode_deviation"] == 0.1
        click(1000, 528)  # G-code options
        click(1130, 560)  # Max deviation
        key("ctrl+a")
        command("type", "--clearmodifiers", "0")
        key("Return")
        key("ctrl+s")
        wait(lambda: json.loads(blank_project.read_text())["gcode_deviation"] == 0,
             "G-code simplification setting did not save")
        click(1010, 248)  # Load saved preset
        click(1010, 281)  # explicitly choose the saved synthetic settings
        key("ctrl+s")
        wait(lambda: json.loads(blank_project.read_text())["material"]["feed"] == 1500,
             "Explicit preset selection did not apply settings")
        assert json.loads(blank_project.read_text())["gcode_deviation"] == 0
        applied = blank_project.read_text()
        click(1010, 248)
        popup = screenshot("06-preset-delete.png")
        # egui can align the popup to either edge of the dropdown. Locate the
        # visible icon button rather than assuming an alignment.
        area = popup.crop((820, 265, 1180, 315))
        mask = Image.new("L", area.size)
        pixels = getattr(area, "get_flattened_data", area.getdata)()
        mask.putdata([255 if rgb == (43, 58, 70) else 0 for rgb in pixels])
        trash = mask.getbbox()
        assert trash, "Saved preset has no delete button"
        click(round((trash[0] + trash[2]) / 2 + 820), round((trash[1] + trash[3]) / 2 + 265))
        wait(lambda: json.loads(preset_file.read_text()) == [], "Preset deletion did not persist")
        assert "*" not in command("getwindowname", window), "Deleting a preset changed the project"
        key("ctrl+s")
        assert blank_project.read_text() == applied, "Deleting a preset changed applied cutting values"
        key("ctrl+o")
        enter_path(project)
        wait(lambda: command("getwindowname", window).startswith("job.plasmanest"), "Saved project did not reopen")

        click(100, 143)
        click(541, 20)
        wait(lambda: "*" in command("getwindowname", window), "Edit did not mark project unsaved")
        key("ctrl+n")
        screenshot("06-unsaved-confirmation.png")
        key("Escape")
        assert command("getwindowname", window).startswith("job.plasmanest")
        assert "*" in command("getwindowname", window), "Cancel lost the unsaved project"
        key("ctrl+s")
        wait(lambda: "*" not in command("getwindowname", window), "Project did not save after cancelling replacement")

        # A deliberately used area gives one DRC error while leaving all paths
        # buildable. Exercise the explicit override and part-focused navigation.
        p = json.loads(project.read_text())
        p["instances"] = p["instances"][:1]
        did = p["instances"][0]["definition"]
        p["definitions"] = [d for d in p["definitions"] if d["id"] == did]
        p["definitions"][0].update(rotation=0, mirror=False, scale=1)
        p["instances"][0].update(position=dict(x=200, y=150), angle=0)
        p["width"], p["height"] = 400, 300
        p["keepouts"] = [dict(name="Synthetic used sheet", min=dict(x=180, y=130), max=dict(x=220, y=170))]
        override_project = temporary / "override.plasmanest"
        override_project.write_text(json.dumps(p))
        strict = subprocess.run([str(BINARY), "--export", str(override_project), str(temporary / "denied.nc")],
                                capture_output=True, text=True)
        assert strict.returncode != 0 and not (temporary / "denied.nc").exists()
        forced = temporary / "cli-override.nc"
        subprocess.run([str(BINARY), "--export", str(override_project), str(forced), "--ignore-drc"],
                       capture_output=True, text=True, check=True)
        assert "exported with DRC override" in forced.read_text()
        key("ctrl+o")
        enter_path(override_project)
        click(950, 20)
        time.sleep(0.6)
        assert not native_dialogs(), "Failed DRC silently opened an export picker"
        screenshot("07-drc-override.png")
        click(410, 540)  # Export anyway
        overridden = temporary / "override.nc"
        enter_path(overridden)
        wait(overridden.exists, "Override did not write G-code")
        assert "exported with DRC override" in overridden.read_text()
        assert overridden.read_text().count("(Cut ") == 3

        before_focus = screenshot("08-before-drc-focus.png")
        click(220, 881)  # affected part's DRC row
        focused = screenshot("08-drc-focus.png")
        assert ImageChops.difference(before_focus.crop((210, 100, 900, 830)),
                                    focused.crop((210, 100, 900, 830))).getbbox(), "DRC issue did not focus the part"
        click(980, 584)  # contour dropdown
        click(970, 682)  # Contour 3, the synthetic bracket's outer outline
        outer = screenshot("08-contour-selected.png")
        canvas = outer.crop((210, 100, 905, 830))
        cyan = Image.new("L", canvas.size)
        pixels = getattr(canvas, "get_flattened_data", canvas.getdata)()
        cyan.putdata([255 if rgb == (108, 223, 255) else 0 for rgb in pixels])
        bounds = cyan.getbbox()
        assert bounds and bounds[2] - bounds[0] > 500, "Selected outer contour was not highlighted"
        cx, cy = (bounds[0] + bounds[2] - 1) / 2 + 210, (bounds[1] + bounds[3] - 1) / 2 + 100
        knob_y = bounds[1] + 100 - 32
        radius = cy - knob_y
        command("mousemove", "--window", window, round(cx), round(knob_y), "mousedown", 1)
        time.sleep(0.1)
        command("mousemove", "--window", window, round(cx + radius * 0.7071), round(cy - radius * 0.7071))
        time.sleep(0.1)
        command("mousemove", "--window", window, round(cx + radius), round(cy))
        time.sleep(0.2)
        command("mouseup", 1)
        key("ctrl+s")
        rotated = json.loads(override_project.read_text())
        assert abs(rotated["definitions"][0]["rotation"] + 90) < 1, "Rotation handle did not rotate the part"
        key("ctrl+z")
        key("ctrl+s")
        assert json.loads(override_project.read_text())["definitions"][0]["rotation"] == 0, "Rotation was not one undo step"

        click(round(cx), round(cy), button=3)
        screenshot("09-part-context-menu.png")
        click(round(cx + 80), round(cy + 78))  # Mirror horizontally
        key("ctrl+s")
        assert json.loads(override_project.read_text())["definitions"][0]["mirror"], "Part context action did not apply"

        # Scaling handles operate on the original geometry and expose factors.
        right, top = bounds[2] - 1 + 210, bounds[1] + 100
        command("mousemove", "--window", window, round(right), round(top), "mousedown", 1)
        time.sleep(0.1)
        command("mousemove", "--window", window, round(cx + (right - cx) * 0.9), round(cy + (top - cy) * 0.9))
        time.sleep(0.2)
        command("mouseup", 1)
        key("ctrl+s")
        d = json.loads(override_project.read_text())["definitions"][0]
        assert abs(d["scale"] - 0.9) < 0.005 and abs(d.get("scale_y", d["scale"]) - 0.9) < 0.005
        key("ctrl+z")
        key("ctrl+s")
        assert json.loads(override_project.read_text())["definitions"][0]["scale"] == 1
        command("mousemove", "--window", window, round(right), round(cy), "mousedown", 1)
        time.sleep(0.1)
        command("mousemove", "--window", window, round(cx + (right - cx) * 0.8), round(cy))
        time.sleep(0.2)
        command("mouseup", 1)
        key("ctrl+s")
        d = json.loads(override_project.read_text())["definitions"][0]
        assert abs(d["scale"] - 0.8) < 0.005 and d["scale_y"] == 1, "Side handle changed the wrong axes"
        screenshot("10-axis-scaling.png")
        click(1000, 391)  # Reset both to 1.0×
        key("ctrl+s")
        d = json.loads(override_project.read_text())["definitions"][0]
        assert d["scale"] == 1 and d.get("scale_y", 1) == 1, "Scale reset did not restore imported size"

        # Normal window-manager close must terminate cleanly.
        d = display.Display()
        w = d.create_resource_object("window", int(window))
        protocols = d.intern_atom("WM_PROTOCOLS")
        delete = d.intern_atom("WM_DELETE_WINDOW")
        w.send_event(protocol.event.ClientMessage(window=w, client_type=protocols, data=(32, [delete, 0, 0, 0, 0])), event_mask=0)
        d.flush()
        process.wait(timeout=5)
        d.close()
        assert process.returncode == 0, (ARTIFACTS / "stderr.log").read_text()
        print("GUI smoke passed: import, save/open, copies, rotation/scaling handles, axis factors/reset, undo, context menu, contour highlight, DRC focus/override, blank defaults, preset save/load/delete, panning, tooltips, nesting progress, native pickers, arc export, unsaved confirmation and close")
    except Exception:
        if window and process.poll() is None:
            screenshot("failure.png")
        raise
    finally:
        if process.poll() is None:
            process.terminate()
            process.wait(timeout=5)
        log.close()
