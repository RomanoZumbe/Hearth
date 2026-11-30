Hearth @VERSION@ for Windows (x86-64)
====================================

Hearth is a music server for your own music: library, zones, speakers in sync.
https://github.com/RomanoZumbe/Hearth

Windows 10 (1809 or newer) and 11, 64-bit.

The installer (hearth-@VERSION@-windows-x86_64.msi) is the easy way: it installs Hearth as a
service and adds firewall rules. This zip holds the same files, for running Hearth without
installing it.

Run it in a console window:

    hearth.exe                 the server; then open http://localhost:9330
    hearth-bridge.exe          this PC as a speaker for a Hearth server (--server host, --name Office)

Windows' firewall asks the first time; allow private networks, so speakers and phones on your
network find Hearth. Your data goes to .\data next to where you start it (or set HEARTH_DATA).
Settings: every key of hearth.example.toml works as an environment variable HEARTH_<KEY>;
HEARTH_MUSIC takes folders separated by ";" (D:\Music;\\nas\music).

As a service (in a console run as administrator):

    hearth.exe service install         data in %ProgramData%\Hearth, logs in its logs folder
    hearth.exe service start
    hearth-bridge.exe service install --name Office [--server host]
    hearth-bridge.exe service start
    ... service stop | uninstall       (uninstalling keeps the data)

Unsigned: Windows SmartScreen may warn about an unknown publisher. Check the download against
SHA256SUMS from the release (certutil -hashfile <file> SHA256), then "More info" → "Run anyway".

What's in here:
  hearth.exe, hearth-bridge.exe      the server and the bridge
  web\ themes\ plugins\              the web app, themes, and the plugins that come with Hearth
  hearth.example.toml                every setting, explained
  LICENSE.txt                        MIT

Optional: Chromaprint's fpcalc.exe (https://acoustid.org/chromaprint) next to hearth.exe or on
the PATH, for recognising what plays on live inputs. It isn't included (its Windows builds
contain FFmpeg).
