#!/usr/bin/env python3
"""Check a built Hearth image without root: tools/pi-image/check.py target/pi-image/hearth-pi-*.img.xz

Reads the partition table (sfdisk), the system partition (debugfs on an extracted copy) and
the boot partition (mtools in a small container), and checks what the image must contain.
Leaves the unpacked image, the boot files (kernel, device trees) for a QEMU smoke boot and a
report in target/pi-image/check/. Prints PASS/FAIL lines and a JSON summary at the end.
"""
import json, os, shutil, subprocess, sys

img_xz = sys.argv[1]
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
OUT = os.path.join(ROOT, "target/pi-image/check")
os.makedirs(OUT, exist_ok=True)
img = os.path.join(OUT, "image.img")
fails = 0


def check(name, cond, info=""):
    global fails
    fails += 0 if cond else 1
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def sh(*cmd, **kw):
    return subprocess.run(cmd, capture_output=True, text=True, **kw)


print("unpacking", img_xz, flush=True)
with open(img, "wb") as f:
    subprocess.run(["xz", "-dc", img_xz], stdout=f, check=True)
pt = json.loads(sh("sfdisk", "--json", img, check=True).stdout)["partitiontable"]
parts = pt["partitions"]
check("two partitions: boot (FAT) and system (Linux)", len(parts) == 2 and parts[0]["type"] in ("c", "b") and parts[1]["type"] == "83", parts)
boot, rootp = parts[0], parts[1]
ss = pt.get("sectorsize", 512)

# the system partition, for debugfs
rootimg = os.path.join(OUT, "root.ext4")
subprocess.run(["dd", f"if={img}", f"of={rootimg}", "bs=1M", f"skip={rootp['start'] * ss}", f"count={rootp['size'] * ss}",
                "iflag=skip_bytes,count_bytes", "status=none"], check=True)


def debugfs(cmd):
    return sh("debugfs", "-R", cmd, rootimg).stdout


def exists(path):
    return "Inode:" in debugfs(f"stat {path}")


def cat(path):
    return debugfs(f"cat {path}")


for f in ("hearth", "hearth-bridge", "hearth-setup", "hearth-bridge-start", "hearth-kiosk", "hearth-power", "hearth-ir", "hearth-usb"):
    check(f"/opt/hearth/bin/{f}", exists(f"/opt/hearth/bin/{f}"))
check("waiting page and version", exists("/opt/hearth/share/waiting.html") and cat("/opt/hearth/VERSION").strip() != "", cat("/opt/hearth/VERSION"))
wants = debugfs("ls -l /etc/systemd/system/multi-user.target.wants")
for u in ("hearth-setup.service", "hearth-bridge.service", "hearth-kiosk.service", "hearth-ir.service", "hearth-server.service"):
    check(f"{u} enabled", u in wants)
check("rpi-resize disabled (the space becomes /data)", "rpi-resize" not in wants and "rpi-resize" not in debugfs("ls -l /etc/systemd/system/sysinit.target.wants"))
passwd, group = cat("/etc/passwd"), cat("/etc/group")
check("hearth user", any(l.startswith("hearth:") for l in passwd.splitlines()))
check("…in audio, video, render, input, cdrom, dialout", all(any(l.startswith(g + ":") and "hearth" in l.split(":")[-1] for l in group.splitlines()) for g in ("audio", "video", "render", "input", "cdrom", "dialout")))
check("cage installed", exists("/usr/bin/cage"))
check("chromium installed", exists("/usr/bin/chromium") or exists("/usr/local/bin/chromium"))
check("wlr-randr installed", exists("/usr/bin/wlr-randr"))
check("overlayroot available (read-only system)", exists("/etc/overlayroot.conf"))
check("logs in RAM", "Storage=volatile" in cat("/etc/systemd/journald.conf.d/hearth.conf"))
check("python3 for the setup", exists("/usr/bin/python3"))
sudoers = cat("/etc/sudoers.d/hearth-power")
check("hearth may restart and shut down, nothing else", "NOPASSWD: /usr/bin/systemctl reboot, /usr/bin/systemctl poweroff" in sudoers and "ALL=(root) NOPASSWD: ALL" not in sudoers, sudoers)
check("…sudoers file mode 0440", "0100440" in debugfs("stat /etc/sudoers.d/hearth-power") or "0440" in debugfs("stat /etc/sudoers.d/hearth-power"), debugfs("stat /etc/sudoers.d/hearth-power")[:300])
check("sudo installed", exists("/usr/bin/sudo"))
check("ir-keytable installed (IR remotes)", exists("/usr/bin/ir-keytable"))
check("fpcalc installed (AcoustID recognition of inputs)", exists("/usr/bin/fpcalc"))
check("cd-info and cd-paranoia installed (ripping CDs)", exists("/usr/bin/cd-info") and exists("/usr/bin/cd-paranoia"))
# the server role
check("server role: the web app and themes", exists("/opt/hearth/share/web/index.html") and exists("/opt/hearth/share/web/app.js") and exists("/opt/hearth/share/themes/dracula.toml"))
check("…no personal themes from the build machine", "custom-" not in debugfs("ls /opt/hearth/share/themes"), debugfs("ls /opt/hearth/share/themes")[:400])
check("…USB drives mounted for the library", "hearth-usb@" in cat("/etc/udev/rules.d/71-hearth-usb.rules") and exists("/etc/systemd/system/hearth-usb@.service"))
check("…network shares: cifs-utils and nfs-common", exists("/usr/sbin/mount.cifs") and exists("/usr/sbin/mount.nfs"))
unit = cat("/etc/systemd/system/hearth-bridge.service")
check("the bridge is always restarted (a failed update goes back after a few starts)", "StartLimitIntervalSec=0" in unit and "Restart=always" in unit, unit)
check("the start script picks updates from /data", "/data/hearth/update" in cat("/opt/hearth/bin/hearth-bridge-start"))
check("backlight writable for the screen's brightness", "chgrp video" in cat("/etc/udev/rules.d/70-hearth-backlight.rules"))
check("USB serial devices: the dialout group, stable names", 'GROUP="dialout"' in cat("/etc/udev/rules.d/72-hearth-serial.rules") and "hearth-serial/" in cat("/etc/udev/rules.d/72-hearth-serial.rules"))

# the boot partition, through mtools in a container
bootimg = os.path.join(OUT, "boot.vfat")
subprocess.run(["dd", f"if={img}", f"of={bootimg}", "bs=1M", f"skip={boot['start'] * ss}", f"count={boot['size'] * ss}",
                "iflag=skip_bytes,count_bytes", "status=none"], check=True)
boot_dir = os.path.join(OUT, "boot")
os.makedirs(boot_dir, exist_ok=True)
mtools = "mcopy -n -o -i {w}/boot.vfat ::hearth.txt ::hearth-remote.toml ::cmdline.txt ::config.txt ::kernel8.img ::bcm2710-rpi-3-b.dtb ::bcm2711-rpi-4-b.dtb ::bcm2712-rpi-5-b.dtb {w}/boot/ 2>&1; mdir -b -i {w}/boot.vfat ::/ | head -200"
if shutil.which("mcopy"):
    # mtools installed here (CI installs them): no container needed
    r = sh("sh", "-c", mtools.format(w=OUT))
else:
    # else the arm64 build container has them (tools/build_arm64.sh builds it)
    r = sh("docker", "run", "--rm", "-u", f"{os.getuid()}:{os.getgid()}", "-v", f"{OUT}:/w", "hearth-arm64-build", "sh", "-c", mtools.format(w="/w"))
listing = r.stdout
check("boot partition readable", r.returncode == 0 and "kernel8.img" in listing, r.stdout[-500:] + r.stderr[-500:])
rd = lambda n: open(os.path.join(boot_dir, n)).read() if os.path.exists(os.path.join(boot_dir, n)) else ""
check("hearth.txt on the boot partition", "role = bridge" in rd("hearth.txt"))
check("…with the buttons, knob and remote settings", "encoder =" in rd("hearth.txt") and "ir_keymap =" in rd("hearth.txt"))
check("an example remote keymap next to it", "[protocols.scancodes]" in rd("hearth-remote.toml"))
check("cmdline.txt: no first-boot resize", rd("cmdline.txt") and "resize" not in rd("cmdline.txt").split(), rd("cmdline.txt"))
check("kernel for 64-bit Pis (kernel8 / kernel_2712)", "kernel8.img" in listing and "kernel_2712.img" in listing)
check("device trees for Pi 3, 4 and 5", all(d in listing for d in ("bcm2710-rpi-3-b.dtb", "bcm2711-rpi-4-b.dtb", "bcm2712-rpi-5-b.dtb")))
check("an initramfs (overlayroot needs it)", "initramfs8" in listing or "initramfs_2712" in listing)
size_gb = os.path.getsize(img) / 1e9
print(f"image: {size_gb:.2f} GB unpacked, {os.path.getsize(img_xz) / 1e9:.2f} GB compressed")
print(json.dumps({"failures": fails}, separators=(",", ":")))
sys.exit(1 if fails else 0)
