#!/usr/bin/env python3
"""First boot of a built Hearth image in QEMU's Raspberry Pi 3 (no root, no real Pi).

    tools/pi-image/smoke.py target/pi-image/hearth-pi-*.img.xz [hearth.txt]

With a hearth.txt (e.g. `role = server`), that one is put on the copy's boot partition first;
for the server role it also checks that the server started and made its database on /data.

Boots a copy of the image (enlarged to 8 GB: QEMU wants a power-of-two card) and waits until
hearth-setup has run and restarted the machine (QEMU then exits). Then checks the copy: the
/data partition exists and is in the fstab, cmdline.txt has the read-only switch and no resize,
config.txt has Hearth's block, and the setup lines appeared on the console.

What is emulation-only: the console is on ttyAMA1 (QEMU's raspi3b numbers its UART that way),
there is no initramfs, and the watchdog driver stays off (QEMU's watchdog resets the board as
soon as anything touches it). The image itself is unchanged. Uses tools/pi-image/check.py's
unpacked copy in target/pi-image/check/ (run that first).
"""
import json, os, re, subprocess, sys, time

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
OUT = os.path.join(ROOT, "target/pi-image/check")
img = os.path.join(OUT, "smoke.img")
console = os.path.join(OUT, "smoke-console.log")
fails = 0


def check(name, cond, info=""):
    global fails
    fails += 0 if cond else 1
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


subprocess.run(["xz", "-dc", sys.argv[1]], stdout=open(img, "wb"), check=True)
subprocess.run(["truncate", "-s", "8G", img], check=True)
custom = sys.argv[2] if len(sys.argv) > 2 else None
server_role = False
if custom:
    text = open(custom).read()
    server_role = any(l.split("=", 1)[0].strip() == "role" and l.split("=", 1)[1].strip() == "server" for l in text.splitlines() if "=" in l and not l.strip().startswith("#"))
    start0 = json.loads(subprocess.run(["sfdisk", "--json", img], capture_output=True, text=True, check=True).stdout)["partitiontable"]["partitions"][0]["start"]
    open(os.path.join(OUT, "smoke-hearth.txt"), "w").write(text)
    subprocess.run(["docker", "run", "--rm", "-u", f"{os.getuid()}:{os.getgid()}", "-v", f"{OUT}:/w", "hearth-arm64-build",
                    "mcopy", "-o", "-i", f"/w/smoke.img@@{start0 * 512}", "/w/smoke-hearth.txt", "::hearth.txt"], check=True)
    print(f"hearth.txt from {custom}" + (" (server role)" if server_role else ""), flush=True)
cmdline = open(os.path.join(OUT, "boot/cmdline.txt")).read()
partuuid = re.search(r"root=PARTUUID=(\S+)", cmdline).group(1)
open(console, "w").close()
args = ["qemu-system-aarch64", "-M", "raspi3b", "-m", "1G", "-smp", "4",
        "-kernel", os.path.join(OUT, "boot/kernel8.img"), "-dtb", os.path.join(OUT, "boot/bcm2710-rpi-3-b.dtb"),
        "-drive", f"file={img},if=sd,format=raw",
        "-append", f"console=ttyAMA1,115200 root=PARTUUID={partuuid} rootfstype=ext4 fsck.repair=yes rootwait "
                   "initcall_blacklist=bcm2835_wdt_driver_init modprobe.blacklist=bcm2835_wdt",
        "-serial", f"file:{console}", "-serial", "null", "-display", "none", "-monitor", "none", "-no-reboot"]
print("booting (an emulated Pi 3 takes several minutes)…", flush=True)
start = time.time()
# Without the watchdog driver QEMU can't reset the board, so a restart ends in "System halted":
# stop QEMU once the guest says it is restarting.
q = subprocess.Popen(args, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
ended = "timed out after 40 min"
while time.time() - start < 2400:
    if q.poll() is not None:
        ended = f"QEMU exited after {time.time() - start:.0f} s"
        break
    if "reboot: Restarting system" in open(console, errors="replace").read():
        time.sleep(2)
        q.terminate()
        q.wait(10)
        ended = f"the guest restarted after {time.time() - start:.0f} s"
        break
    time.sleep(5)
else:
    q.terminate()
print(ended, flush=True)
log = open(console, errors="replace").read().replace("\r", "")
setup = [l for l in log.splitlines() if "hearth-setup:" in l]
print("\n".join(setup[-12:]))
check("hearth-setup ran", "Finished" in log and "hearth-setup.service" in log, log[-1500:])
check("…restarted once", "restarted" in ended, ended)

pt = json.loads(subprocess.run(["sfdisk", "--json", img], capture_output=True, text=True, check=True).stdout)["partitiontable"]
parts = pt["partitions"]
check("a third partition for /data", len(parts) == 3, parts)
if len(parts) == 3:
    ss = pt.get("sectorsize", 512)
    data = os.path.join(OUT, "smoke-data.ext4")
    subprocess.run(["dd", f"if={img}", f"of={data}", "bs=4M", f"skip={parts[2]['start'] * ss}", f"count={parts[2]['size'] * ss}",
                    "iflag=skip_bytes,count_bytes", "conv=sparse", "status=none"], check=True)
    label = subprocess.run(["dumpe2fs", "-h", data], capture_output=True, text=True).stdout
    check("…an ext4 file system labelled hearthdata", "hearthdata" in label, label[:300])
    slog = subprocess.run(["debugfs", "-R", "cat /hearth/setup.log", data], capture_output=True, text=True).stdout
    print(slog.strip())
    check("…holding Hearth's data and the setup log", "made /data" in slog, slog[-500:])
    if server_role:
        listing = subprocess.run(["debugfs", "-R", "ls -l /hearth", data], capture_output=True, text=True).stdout
        check("server role: the server ran and made its database", "hearth.db" in listing, listing)
if server_role:
    check("server role: hearth-server.service started", "Started hearth-server.service" in log or "Hearth server" in log, "\n".join(l for l in log.splitlines() if "hearth" in l.lower())[-1500:])
rootimg = os.path.join(OUT, "smoke-root.ext4")
subprocess.run(["dd", f"if={img}", f"of={rootimg}", "bs=1M", f"skip={parts[1]['start'] * 512}", f"count={parts[1]['size'] * 512}",
                "iflag=skip_bytes,count_bytes", "status=none"], check=True)
fstab = subprocess.run(["debugfs", "-R", "cat /etc/fstab", rootimg], capture_output=True, text=True).stdout
check("/data in the fstab", "LABEL=hearthdata /data" in fstab, fstab)
boot = os.path.join(OUT, "smoke-boot.vfat")
subprocess.run(["dd", f"if={img}", f"of={boot}", "bs=1M", f"skip={parts[0]['start'] * 512}", f"count={parts[0]['size'] * 512}",
                "iflag=skip_bytes,count_bytes", "status=none"], check=True)
r = subprocess.run(["docker", "run", "--rm", "-u", f"{os.getuid()}:{os.getgid()}", "-v", f"{OUT}:/w", "hearth-arm64-build",
                    "sh", "-c", "mtype -i /w/smoke-boot.vfat ::cmdline.txt; echo ----; mtype -i /w/smoke-boot.vfat ::config.txt"],
                   capture_output=True, text=True)
cmd2, _, cfg2 = r.stdout.partition("----")
check("cmdline.txt: read-only system on, no resize", "overlayroot=tmpfs:recurse=0" in cmd2 and " resize" not in cmd2, cmd2)
check("config.txt: Hearth's block", "# hearth (managed by hearth-setup" in cfg2, cfg2[-300:])
print(json.dumps({"failures": fails}, separators=(",", ":")))
