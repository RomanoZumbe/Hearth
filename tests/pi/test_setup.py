"""Pi image phase 3: the first-boot setup (tools/pi-image/.../hearth-setup) and the image's
shell scripts, tested here without a Pi: hearth.txt parsing, the bridge's arguments (names
with spaces and quotes survive the start script), config.txt and cmdline.txt edits, planning
the /data partition, and a dry run of the whole setup against a fake file system."""
import importlib.machinery, importlib.util, json, os, re, subprocess, sys, tempfile, time, unittest, warnings

warnings.simplefilter("ignore", ResourceWarning)

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
FILES = os.path.join(ROOT, "tools/pi-image/stage-hearth/01-hearth/files")
SETUP = os.path.join(FILES, "hearth-setup")
loader = importlib.machinery.SourceFileLoader("hearth_setup", SETUP)
spec = importlib.util.spec_from_loader("hearth_setup", loader)
hs = importlib.util.module_from_spec(spec)
loader.exec_module(hs)


class Config(unittest.TestCase):
    def test_template_is_valid(self):
        cfg, problems = hs.parse_config(open(os.path.join(FILES, "hearth.txt")).read())
        self.assertEqual(problems, [])
        self.assertEqual(cfg, hs.DEFAULTS)

    def test_values_comments_and_problems(self):
        cfg, problems = hs.parse_config(
            "# a comment\nname = Living Room  # after a value\nserver=192.168.1.5:9331\n"
            "key = ab#cd\nDISPLAY = Off\nrotate = 45\ncolour = red\nnonsense\ndac = hifiberry-dacplus\n")
        self.assertEqual(cfg["name"], "Living Room")
        self.assertEqual(cfg["server"], "192.168.1.5:9331")
        self.assertEqual(cfg["key"], "ab#cd")  # '#' without a space before it is part of the key
        self.assertEqual(cfg["display"], "off")
        self.assertEqual(cfg["rotate"], "0")  # bad value: default
        self.assertEqual(cfg["dac"], "hifiberry-dacplus")
        self.assertEqual(len(problems), 3, problems)  # rotate, colour, nonsense
        _, p = hs.parse_config("dac = evil; rm -rf /\n")
        self.assertTrue(any("overlay" in x for x in p))


class Bridge(unittest.TestCase):
    def test_start_script_keeps_arguments_whole(self):
        cfg = dict(hs.DEFAULTS, name="Max's \"Den\" $HOME", server="hearth.local", key="k3y with space")
        with tempfile.TemporaryDirectory() as d:
            conf = os.path.join(d, "bridge.conf")
            open(conf, "w").write(hs.bridge_conf(cfg, "/data/hearth"))
            fake = os.path.join(d, "hearth-bridge")
            open(fake, "w").write('#!/bin/sh\nprintf "%s\\n" "$HEARTH_KEY"; printf "[%s]\\n" "$@"\n')
            os.chmod(fake, 0o755)
            env = dict(os.environ, HEARTH_BRIDGE_CONF=conf, HEARTH_BUILTIN=fake, HEARTH_UPDATE_DIR=os.path.join(d, "update"))
            out = subprocess.run(["sh", os.path.join(FILES, "hearth-bridge-start")], env=env, capture_output=True, text=True, check=True).stdout.splitlines()
        self.assertEqual(out[0], "k3y with space")
        self.assertEqual(out[1:], [f"[{a}]" for a in ["--state", "/data/hearth/bridge-state.json", "--name", "Max's \"Den\" $HOME",
                                                      "--server", "hearth.local", "--kiosk-url-file", "/run/hearth/kiosk.url",
                                                      "--power-cmd", "/opt/hearth/bin/hearth-power", "--controls", "--update-dir", "/data/hearth/update"]])

    def test_start_script_updates_and_goes_back(self):
        """An update runs instead of the built-in program; a new build that fails three starts
        is replaced by the previous one, with a note for the bridge."""
        with tempfile.TemporaryDirectory() as d:
            conf, u = os.path.join(d, "bridge.conf"), os.path.join(d, "update")
            os.makedirs(u)
            open(conf, "w").write("HEARTH_ARGS=''\n")

            def prog(path, name, code=0):
                open(path, "w").write(f"#!/bin/sh\necho {name}\nexit {code}\n")
                os.chmod(path, 0o755)
            prog(os.path.join(d, "builtin"), "builtin")
            env = dict(os.environ, HEARTH_BRIDGE_CONF=conf, HEARTH_BUILTIN=os.path.join(d, "builtin"), HEARTH_UPDATE_DIR=u)
            start = lambda: subprocess.run(["sh", os.path.join(FILES, "hearth-bridge-start")], env=env, capture_output=True, text=True).stdout.strip()
            self.assertEqual(start(), "builtin")
            prog(os.path.join(u, "hearth-bridge"), "A")
            self.assertEqual(start(), "A")  # a confirmed update
            # B on trial, A kept
            os.rename(os.path.join(u, "hearth-bridge"), os.path.join(u, "hearth-bridge.prev"))
            prog(os.path.join(u, "hearth-bridge"), "B", 1)
            open(os.path.join(u, "trying"), "w").write("0\n")
            open(os.path.join(u, "trying.version"), "w").write("0.2.0+b\n")
            self.assertEqual([start() for _ in range(3)], ["B", "B", "B"])
            self.assertEqual(open(os.path.join(u, "trying")).read().strip(), "3")
            self.assertEqual(start(), "A")  # the fourth start goes back
            self.assertFalse(os.path.exists(os.path.join(u, "trying")))
            self.assertFalse(os.path.exists(os.path.join(u, "hearth-bridge.prev")))
            self.assertEqual(open(os.path.join(u, "rolled-back")).read().strip(), "0.2.0+b")
            # a failing first update (nothing before it but the built-in program)
            prog(os.path.join(u, "hearth-bridge"), "C", 1)
            open(os.path.join(u, "trying"), "w").write("3\n")
            self.assertEqual(start(), "builtin")
            self.assertTrue(os.path.exists(os.path.join(u, "hearth-bridge.failed")))

    def test_no_screen_no_kiosk_file(self):
        self.assertNotIn("--kiosk-url-file", hs.bridge_args(dict(hs.DEFAULTS, display="off"), "/x"))
        self.assertNotIn("--display-file", hs.bridge_args(hs.DEFAULTS, "/x"))
        args = hs.bridge_args(hs.DEFAULTS, "/x", screen=True)
        self.assertEqual(args[args.index("--display-file") + 1], "/run/hearth/screen")
        self.assertNotIn("HEARTH_KEY", hs.bridge_conf(hs.DEFAULTS, "/x"))


class Controls(unittest.TestCase):
    def test_overlays(self):
        cfg, p = hs.parse_config("encoder = 17, 27\nencoder_button = 22\nbuttons = 5:previous, 6:PlayPause, 13:next\nir = 23\n"
                                 "ir_protocols = NEC, rc-5\nir_keymap = hearth-remote.toml\n")
        self.assertEqual(p, [])
        lines, problems = hs.input_overlays(cfg)
        self.assertEqual(problems, [])
        self.assertEqual(lines, [
            "dtoverlay=rotary-encoder,pin_a=17,pin_b=27,relative_axis=1,linux_axis=7,steps-per-period=2",
            "dtoverlay=gpio-key,gpio=22,keycode=164,label=playpause",
            "dtoverlay=gpio-key,gpio=5,keycode=165,label=previous",
            "dtoverlay=gpio-key,gpio=6,keycode=164,label=playpause",
            "dtoverlay=gpio-key,gpio=13,keycode=163,label=next",
            "dtoverlay=gpio-ir,gpio_pin=23",
        ])
        self.assertEqual(hs.ir_conf(cfg), "# written by hearth-setup at boot\nPROTOCOLS=nec,rc-5\nKEYMAP=/boot/firmware/hearth-remote.toml\n")
        self.assertEqual(hs.input_overlays(hs.DEFAULTS), ([], []))

    def test_problems(self):
        cfg, p = hs.parse_config("encoder = 17\nbuttons = 5:explode, 6, 40:next, 17:mute\nir = 18\nir_protocols = morse\nir_keymap = ../etc/passwd\n")
        self.assertEqual(len(p), 2, p)  # protocols, keymap
        self.assertEqual((cfg["ir_protocols"], cfg["ir_keymap"]), ("all", ""))
        lines, problems = hs.input_overlays(cfg)
        text = "\n".join(problems)
        for want in ("two pins", "unknown action 'explode'", "\"pin:action\"", "not a GPIO pin", "used by DAC HATs"):
            self.assertIn(want, text)
        self.assertEqual(lines, ["dtoverlay=gpio-key,gpio=17,keycode=113,label=mute", "dtoverlay=gpio-ir,gpio_pin=18"])  # 18: only a warning
        _, problems = hs.input_overlays(hs.parse_config("encoder = 5,6\nbuttons = 6:next\n")[0])
        self.assertIn("pin 6 is already used by encoder", "\n".join(problems))
        lines, problems = hs.input_overlays(hs.parse_config("encoder = 5,6,4\n")[0])
        self.assertTrue(lines[0].endswith("steps-per-period=4") and not problems)
        lines, problems = hs.input_overlays(hs.parse_config("encoder = 5,6,3\n")[0])
        self.assertTrue(lines[0].endswith("steps-per-period=2") and "1, 2 or 4" in problems[0])

    def test_remote_keymap_template(self):
        import tomllib
        km = tomllib.load(open(os.path.join(FILES, "hearth-remote.toml"), "rb"))
        codes = km["protocols"][0]["scancodes"]
        self.assertEqual(km["protocols"][0]["protocol"], "nec")
        self.assertTrue({"KEY_PLAYPAUSE", "KEY_VOLUMEUP", "KEY_VOLUMEDOWN", "KEY_NEXTSONG", "KEY_PREVIOUSSONG"} <= set(codes.values()))


class Server(unittest.TestCase):
    CONFIG_FIELDS = set(re.findall(r"^    pub ([a-z_0-9]+):", open(os.path.join(ROOT, "src/config.rs")).read(), re.M))

    def test_server_config(self):
        import tomllib
        cfg = dict(hs.DEFAULTS, role="server", key='k"ey\\x', name="")
        text = hs.server_toml(cfg, "/data/hearth", "piserver", extra='lead_ms = 500\n')
        conf = tomllib.loads(text)
        self.assertEqual(set(conf) - self.CONFIG_FIELDS, set(), "every key is a server setting (the server ignores unknown ones)")
        self.assertEqual((conf["name"], conf["access_key"], conf["database"]), ("piserver", 'k"ey\\x', "/data/hearth/hearth.db"))
        self.assertEqual((conf["music_dirs"], conf["local_outputs"], conf["lead_ms"]), (["/media/hearth", "/data/hearth/music"], True, 500))
        self.assertEqual(conf["staging_dir"], "/data/hearth/staging")
        self.assertNotIn("access_key", tomllib.loads(hs.server_toml(dict(cfg, key=""), "/x", "h")))

    def test_shares(self):
        self.assertEqual([hs.share_kind(x) for x in ("//nas.local/music", "//nas/music/flac", "nas.local:/volume1/music", "nas", "//nas", "http://x/y")],
                         ["cifs", "cifs", "nfs", None, None, None])
        mount, auto, cred = hs.share_units(dict(hs.DEFAULTS, share="//nas.local/music", share_user="me", share_password="p w=1"))
        self.assertIn("What=//nas.local/music\nWhere=/media/hearth/share\nType=cifs\nOptions=ro,credentials=/run/hearth/share.cred,", mount)
        self.assertEqual(cred, "username=me\npassword=p w=1\n")
        self.assertIn("Where=/media/hearth/share", auto)
        mount, _, cred = hs.share_units(dict(hs.DEFAULTS, share="//nas/music"))
        self.assertTrue("Options=ro,guest," in mount and cred is None)
        mount, _, cred = hs.share_units(dict(hs.DEFAULTS, share="nas:/music"))
        self.assertTrue("Type=nfs\nOptions=ro,soft,nofail" in mount and cred is None)
        _, p = hs.parse_config("share = ftp://nas/music\n")
        self.assertTrue(any("share:" in x for x in p), p)

    def test_bridge_next_to_the_server(self):
        args = hs.bridge_args(dict(hs.DEFAULTS, role="server", server="elsewhere"), "/x", screen=True)
        self.assertEqual(args[args.index("--server") + 1], "127.0.0.1")
        self.assertNotIn("elsewhere", args)
        self.assertEqual(args[args.index("--only-device") + 1], "none")
        self.assertTrue({"--no-inputs", "--no-system-sound", "--display-file", "--controls"} <= set(args))

    def test_first_boot_as_server(self):
        with tempfile.TemporaryDirectory() as d:
            w = lambda p, t: (os.makedirs(os.path.dirname(os.path.join(d, p)), exist_ok=True), open(os.path.join(d, p), "w").write(t))
            w("boot/firmware/hearth.txt", "role = server\nkey = s3cret\nshare = //nas.local/music\nshare_user = me\nshare_password = pw\n")
            w("etc/hostname", "piserver\n")
            os.makedirs(os.path.join(d, "data"))
            w("data/hearth/extra.toml", "lead_ms = 600\n")
            out = subprocess.run([sys.executable, SETUP, "--root", d], capture_output=True, text=True, check=True).stdout
            r = lambda p: open(os.path.join(d, p)).read()
            mode = lambda p: os.stat(os.path.join(d, p)).st_mode & 0o777
            self.assertIn('name = "piserver"', r("run/hearth/hearth.toml"))
            self.assertIn('access_key = "s3cret"', r("run/hearth/hearth.toml"))
            self.assertIn("lead_ms = 600", r("run/hearth/hearth.toml"))
            self.assertEqual(mode("run/hearth/hearth.toml"), 0o640)
            self.assertTrue(os.path.exists(os.path.join(d, "run/hearth/role-server")))
            self.assertTrue(os.path.exists(os.path.join(d, "run/hearth/role-bridge")), "the screen-and-buttons bridge runs too")
            self.assertIn("--only-device none", r("run/hearth/bridge.conf"))
            self.assertIn("HEARTH_KEY=s3cret", r("run/hearth/bridge.conf"))
            self.assertEqual((r("run/hearth/share.cred"), mode("run/hearth/share.cred")), ("username=me\npassword=pw\n", 0o600))
            self.assertEqual((r("run/hearth/server.key"), mode("run/hearth/server.key")), ("s3cret\n", 0o600))
            self.assertIn("Type=cifs", r("run/systemd/system/media-hearth-share.mount"))
            self.assertIn("systemctl start --no-block media-hearth-share.automount", out)
            self.assertTrue(os.path.isdir(os.path.join(d, "media/hearth")))
            self.assertIn("server: music from USB drives and //nas.local/music", r("data/hearth/setup.log"))


class BootFiles(unittest.TestCase):
    def test_config_txt(self):
        self.assertIn("dtoverlay=hifiberry-dacplus\ndtparam=audio=off", hs.config_txt("", "hifiberry-dacplus"))
        self.assertNotIn("dtparam=audio=off", hs.config_txt("", "auto"))
        base = "dtparam=audio=on\n[pi4]\narm_boost=1\n"
        once = hs.config_txt(base, "hifiberry-dacplus")
        self.assertTrue(once.startswith(base))
        self.assertIn("[all]\ndtoverlay=hifiberry-dacplus\n", once)
        self.assertEqual(hs.config_txt(once, "hifiberry-dacplus"), once)  # unchanged when run again
        auto = hs.config_txt(once, "auto")
        self.assertNotIn("dtoverlay=hifiberry", auto)
        self.assertEqual(auto.count(hs.MARK), 1)

    def test_cmdline_txt(self):
        line = "console=tty1 root=PARTUUID=abc-02 rootfstype=ext4 fsck.repair=yes rootwait resize quiet\n"
        ro = hs.cmdline_txt(line, True)
        self.assertNotIn("resize", ro.split())
        self.assertTrue(ro.strip().endswith("overlayroot=tmpfs:recurse=0"))
        self.assertEqual(ro.count("\n"), 1)
        self.assertEqual(hs.cmdline_txt(ro, True), ro)
        self.assertNotIn("overlayroot", hs.cmdline_txt(ro, False))

    def test_data_partition(self):
        table = {"partitiontable": {"sectorsize": 512, "lastlba": 62521343, "partitions": [
            {"start": 16384, "size": 1048576}, {"start": 1064960, "size": 6291456}]}}
        start, size = hs.data_partition(table)
        self.assertEqual(start % 16384, 0)
        self.assertGreaterEqual(start, 1064960 + 6291456)
        self.assertEqual(start + size - 1, 62521343)
        # an MBR table, as pi-gen makes it: no lastlba, the card's size comes from the system
        mbr = {"partitiontable": {"label": "dos", "sectorsize": 512, "partitions": table["partitiontable"]["partitions"]}}
        self.assertIsNone(hs.data_partition(mbr))
        start2, size2 = hs.data_partition(mbr, 16777216)  # an 8 GB card
        self.assertEqual(start2, start)
        self.assertEqual(start2 + size2, 16777216)
        full = {"partitiontable": dict(table["partitiontable"], lastlba=1064960 + 6291456 + 1000)}
        self.assertIsNone(hs.data_partition(full))  # no room
        three = {"partitiontable": dict(table["partitiontable"], partitions=table["partitiontable"]["partitions"] + [{"start": 9e6, "size": 1}])}
        self.assertIsNone(hs.data_partition(three))  # already there


class DryRun(unittest.TestCase):
    def test_first_boot(self):
        with tempfile.TemporaryDirectory() as d:
            w = lambda p, t: (os.makedirs(os.path.dirname(os.path.join(d, p)), exist_ok=True), open(os.path.join(d, p), "w").write(t))
            w("boot/firmware/hearth.txt", "name = Kitchen\ndac = hifiberry-dac\nencoder = 17,27\nir = 23\nir_keymap = mine.toml\n")
            w("boot/firmware/config.txt", "dtparam=audio=on\n")
            w("boot/firmware/cmdline.txt", "console=tty1 root=PARTUUID=x-02 rootwait resize\n")
            w("etc/fstab", "proc /proc proc defaults 0 0\n")
            w("sys/class/drm/card1-HDMI-A-1/status", "connected\n")
            w("run/hearth-test/sfdisk.json", json.dumps({"partitiontable": {"label": "dos", "sectorsize": 512, "partitions": [
                {"start": 16384, "size": 1048576}, {"start": 1064960, "size": 6291456}]}}))
            w("run/hearth-test/size", "30000000\n")
            out = subprocess.run([sys.executable, SETUP, "--root", d], capture_output=True, text=True, check=True).stdout
            r = lambda p: open(os.path.join(d, p)).read()
            self.assertIn("sfdisk --append", out)
            self.assertIn("mkfs.ext4 -q -F -L hearthdata /dev/mmcblk0p3", out)
            self.assertIn("LABEL=hearthdata /data ext4", r("etc/fstab"))
            self.assertIn("dtoverlay=hifiberry-dac", r("boot/firmware/config.txt"))
            self.assertIn("dtoverlay=rotary-encoder,pin_a=17,pin_b=27", r("boot/firmware/config.txt"))
            self.assertIn("dtoverlay=gpio-ir,gpio_pin=23", r("boot/firmware/config.txt"))
            self.assertIn("KEYMAP=''", r("run/hearth/ir.conf"))  # mine.toml isn't there: the default keymap
            self.assertIn("no file mine.toml", r("data/hearth/setup.log"))
            self.assertIn("overlayroot=tmpfs:recurse=0", r("boot/firmware/cmdline.txt"))
            self.assertNotIn(" resize", r("boot/firmware/cmdline.txt"))
            self.assertIn("--name Kitchen", r("run/hearth/bridge.conf"))
            self.assertIn("/data/hearth/bridge-state.json", r("run/hearth/bridge.conf"))
            self.assertEqual(r("run/hearth/display"), "rotate=0\n")
            self.assertIn("--display-file /run/hearth/screen", r("run/hearth/bridge.conf"))
            self.assertIn("made /data", r("data/hearth/setup.log"))
            self.assertIn("--unit=hearth-reboot --property=After=cloud-final.service /usr/bin/systemctl reboot", out)
            # the next boot: nothing more to change, no reboot
            out2 = subprocess.run([sys.executable, SETUP, "--root", d], capture_output=True, text=True, check=True).stdout
            self.assertNotIn("reboot", out2)
            self.assertNotIn("sfdisk", out2)

    def test_no_screen(self):
        with tempfile.TemporaryDirectory() as d:
            os.makedirs(os.path.join(d, "boot/firmware"))
            os.makedirs(os.path.join(d, "data"))
            subprocess.run([sys.executable, SETUP, "--root", d], capture_output=True, text=True, check=True)
            self.assertFalse(os.path.exists(os.path.join(d, "run/hearth/display")))
            self.assertFalse(os.path.exists(os.path.join(d, "run/hearth/ir.conf")))
            self.assertNotIn("--display-file", open(os.path.join(d, "run/hearth/bridge.conf")).read())
            self.assertTrue(os.path.exists(os.path.join(d, "run/hearth/role-bridge")))


class Scripts(unittest.TestCase):
    def test_shell_syntax(self):
        stage = os.path.join(ROOT, "tools/pi-image/stage-hearth")
        scripts = [os.path.join(FILES, f) for f in ("hearth-bridge-start", "hearth-kiosk", "hearth-power", "hearth-ir", "hearth-usb")]
        for dirpath, _, names in os.walk(stage):
            scripts += [os.path.join(dirpath, n) for n in names if n.endswith(".sh")]
        scripts.append(os.path.join(ROOT, "tools/pi-image/build.sh"))
        for s in scripts:
            shell = "bash" if open(s).readline().strip().endswith("bash -e") else "sh"
            r = subprocess.run([shell, "-n", s], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s}: {r.stderr}")
            self.assertTrue(os.access(s, os.X_OK), f"{s} is not executable")

    def test_kiosk_applies_the_screen_file(self):
        """hearth-kiosk turns /run/hearth/screen into wlr-randr calls and backlight values."""
        with tempfile.TemporaryDirectory() as d:
            run, bl, bindir = (os.path.join(d, x) for x in ("run", "backlight/panel", "bin"))
            for x in (run, bl, bindir):
                os.makedirs(x)
            calls = os.path.join(d, "calls")
            with open(os.path.join(bindir, "wlr-randr"), "w") as f:
                f.write(f'#!/bin/sh\n[ $# -eq 0 ] && {{ echo "DSI-1 \\"Panel\\""; echo "  Enabled: yes"; exit 0; }}\necho "$*" >> {calls}\n')
            os.chmod(os.path.join(bindir, "wlr-randr"), 0o755)
            for name, v in (("max_brightness", "255\n"), ("brightness", "255\n"), ("bl_power", "0\n")):
                open(os.path.join(bl, name), "w").write(v)
            open(os.path.join(run, "display"), "w").write("rotate=180\n")
            env = dict(os.environ, PATH=bindir + os.pathsep + os.environ["PATH"], HEARTH_RUN=run,
                       HEARTH_BACKLIGHT=os.path.dirname(bl), HEARTH_KIOSK_ONCE="1")
            kiosk = os.path.join(FILES, "hearth-kiosk")

            def apply(screen):
                open(os.path.join(run, "screen"), "w").write(screen)
                subprocess.run(["sh", kiosk], env=env, check=True, capture_output=True)
                c = open(calls).read().splitlines()[-1] if os.path.exists(calls) else ""
                return c, open(os.path.join(bl, "brightness")).read().strip(), open(os.path.join(bl, "bl_power")).read().strip()

            self.assertEqual(apply("screen=on\n"), ("--output DSI-1 --on --transform 180", "255", "0"))  # hearth.txt's rotation
            self.assertEqual(apply("screen=on\nrotate=90\nbrightness=40\n"), ("--output DSI-1 --on --transform 90", "102", "0"))
            self.assertEqual(apply("screen=on\nrotate=0\n"), ("--output DSI-1 --on --transform normal", "102", "0"))
            self.assertEqual(apply("screen=off\nrotate=0\nbrightness=40\n"), ("--output DSI-1 --off", "102", "4"))

    def test_kiosk_follows_changes(self):
        """The real loop: a new page from the bridge restarts the browser with it, and screen
        changes are applied while the browser runs (it must not wait for the browser)."""
        with tempfile.TemporaryDirectory() as d:
            run, bindir = os.path.join(d, "run"), os.path.join(d, "bin")
            os.makedirs(run)
            os.makedirs(bindir)
            log, calls = os.path.join(d, "browser.log"), os.path.join(d, "calls")
            open(os.path.join(bindir, "chromium"), "w").write(f'#!/bin/sh\nfor a; do case "$a" in --app=*) echo "${{a#--app=}}" >> {log};; esac; done\necho chatty\nexec sleep 300\n')
            open(os.path.join(bindir, "wlr-randr"), "w").write(f'#!/bin/sh\n[ $# -eq 0 ] && {{ echo "HDMI-A-1 \\"Monitor\\""; exit 0; }}\necho "$*" >> {calls}\n')
            for f in ("chromium", "wlr-randr"):
                os.chmod(os.path.join(bindir, f), 0o755)
            open(os.path.join(run, "kiosk.url"), "w").write("http://srv:9330/?kiosk=1&output=a#/now\n")
            env = dict(os.environ, PATH=bindir + os.pathsep + os.environ["PATH"], HEARTH_RUN=run, HEARTH_BACKLIGHT=os.path.join(d, "none"))
            p = subprocess.Popen(["sh", os.path.join(FILES, "hearth-kiosk")], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
            try:
                def until(cond, t=6):
                    end = time.time() + t
                    while time.time() < end:
                        if cond():
                            return True
                        time.sleep(0.1)
                    return False
                read = lambda f: open(f).read().splitlines() if os.path.exists(f) else []
                self.assertTrue(until(lambda: read(log) == ["http://srv:9330/?kiosk=1&output=a#/now"]), read(log))
                open(os.path.join(run, "kiosk.url"), "w").write("http://srv:9330/?kiosk=1&output=b#/now\n")
                self.assertTrue(until(lambda: read(log)[-1:] == ["http://srv:9330/?kiosk=1&output=b#/now"]), read(log))
                open(os.path.join(run, "screen"), "w").write("screen=on\nrotate=90\n")
                self.assertTrue(until(lambda: "--output HDMI-A-1 --on --transform 90" in read(calls)), read(calls))
                open(os.path.join(run, "screen"), "w").write("screen=off\nrotate=90\n")
                self.assertTrue(until(lambda: read(calls)[-1:] == ["--output HDMI-A-1 --off"]), read(calls))
            finally:
                os.killpg(p.pid, 15)
                p.wait(5)

    def test_ir_setup(self):
        """hearth-ir sets each receiver's protocols, and the keymap when there is one."""
        with tempfile.TemporaryDirectory() as d:
            run, rc, bindir = (os.path.join(d, x) for x in ("run", "rc", "bin"))
            for x in (run, os.path.join(rc, "rc0"), bindir):
                os.makedirs(x)
            calls = os.path.join(d, "calls")
            open(os.path.join(bindir, "ir-keytable"), "w").write(f'#!/bin/sh\necho "$*" >> {calls}\n')
            os.chmod(os.path.join(bindir, "ir-keytable"), 0o755)
            env = dict(os.environ, PATH=bindir + os.pathsep + os.environ["PATH"], HEARTH_RUN=run, HEARTH_RC=rc)
            ir = os.path.join(FILES, "hearth-ir")
            cfg = dict(hs.DEFAULTS, ir="23", ir_protocols="nec,rc-5", ir_keymap="hearth-remote.toml")
            open(os.path.join(run, "ir.conf"), "w").write(hs.ir_conf(cfg))
            subprocess.run(["sh", ir], env=env, check=True, capture_output=True)
            open(os.path.join(run, "ir.conf"), "w").write(hs.ir_conf(hs.DEFAULTS))
            subprocess.run(["sh", ir], env=env, check=True, capture_output=True)
            self.assertEqual(open(calls).read().splitlines(), ["-s rc0 -c -p nec,rc-5 -w /boot/firmware/hearth-remote.toml", "-s rc0 -p all"])

    def test_usb_drives(self):
        """hearth-usb mounts a drive read-only under its label, asks the server to scan (here a
        local stand-in, never the real server) and cleans up when the drive goes."""
        import http.server, threading
        hits = []

        class H(http.server.BaseHTTPRequestHandler):
            def do_POST(self):
                hits.append((self.path, self.headers.get("authorization")))
                self.send_response(202)
                self.end_headers()

            def log_message(self, *a):
                pass
        srv = http.server.HTTPServer(("127.0.0.1", 0), H)
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        with tempfile.TemporaryDirectory() as d:
            media, run, bindir = (os.path.join(d, x) for x in ("media", "run", "bin"))
            for x in (media, run, bindir):
                os.makedirs(x)
            calls = os.path.join(d, "calls")
            for prog, body in (("blkid", "echo 'My Music'"), ("mount", f'echo "mount $*" >> {calls}'), ("umount", f'echo "umount $*" >> {calls}'),
                               ("mountpoint", "exit 1")):
                open(os.path.join(bindir, prog), "w").write(f"#!/bin/sh\n{body}\n")
                os.chmod(os.path.join(bindir, prog), 0o755)
            open(os.path.join(run, "server.key"), "w").write("s3cret\n")
            env = dict(os.environ, PATH=bindir + os.pathsep + os.environ["PATH"], HEARTH_MEDIA=media, HEARTH_RUN=run, HEARTH_DEV="/dev",
                       HEARTH_SCAN_URL=f"http://127.0.0.1:{srv.server_port}/api/library/scan")
            usb = os.path.join(FILES, "hearth-usb")
            subprocess.run(["sh", usb, "mount", "sda1"], env=env, check=True, capture_output=True)
            where = os.path.join(media, "usb-My_Music")
            self.assertEqual(open(calls).read().splitlines(), [f"mount -o ro,nosuid,nodev,noexec /dev/sda1 {where}"])
            self.assertTrue(os.path.isdir(where))
            self.assertEqual(hits, [("/api/library/scan", "Bearer s3cret")])
            subprocess.run(["sh", usb, "unmount", "sda1"], env=env, check=True, capture_output=True)
            self.assertEqual(open(calls).read().splitlines()[-1], f"umount -l {where}")
            self.assertFalse(os.path.exists(where) or os.path.exists(os.path.join(run, "usb-sda1")))
            self.assertEqual(len(hits), 2, "a scan after removing it too")
            r = subprocess.run(["sh", usb, "mount", "../etc"], env=env, capture_output=True)
            self.assertEqual(r.returncode, 2)
        srv.shutdown()

    def test_units_point_at_installed_files(self):
        for unit in ("hearth-setup.service", "hearth-bridge.service", "hearth-kiosk.service", "hearth-ir.service", "hearth-server.service", "hearth-usb@.service"):
            text = open(os.path.join(FILES, unit)).read()
            for line in text.splitlines():
                if line.startswith("ExecStart="):
                    for word in line.split("=", 1)[1].split():
                        if word.startswith("/opt/hearth/bin/") and word not in ("/opt/hearth/bin/hearth", "/opt/hearth/bin/hearth-bridge"):  # built
                            self.assertTrue(os.path.exists(os.path.join(FILES, os.path.basename(word))), word)


class Result(unittest.TextTestResult):
    def addSuccess(self, test):
        super().addSuccess(test)
        print("PASS", test.id().split(".", 1)[1], flush=True)

    def addFailure(self, test, err):
        super().addFailure(test, err)
        print("FAIL", test.id().split(".", 1)[1], self._exc_info_to_string(err, test), flush=True)

    addError = addFailure


if __name__ == "__main__":
    r = unittest.main(exit=False, testRunner=unittest.TextTestRunner(resultclass=Result, verbosity=0)).result
    print(json.dumps({"failures": len(r.failures) + len(r.errors)}, separators=(",", ":")))
