Hearth @VERSION@ for Linux (@ARCH@)
==================================

Hearth is a music server for your own music: library, zones, speakers in sync.
https://github.com/RomanoZumbe/Hearth

Install (needs root; runs on Linux with glibc 2.34 or newer: Raspberry Pi OS, Debian 12+,
Ubuntu 22.04+):

    sudo ./install.sh --server --music /path/to/your/music
    sudo ./install.sh --bridge          (this machine as a speaker for a Hearth server)

Then open the address it prints; the setup there asks for your music folders unless you gave
--music. The program goes to /opt/hearth, your data to /var/lib/hearth, your settings to
/etc/default/hearth (HEARTH_MUSIC, HEARTH_PORT, …; every key of hearth.example.toml works as
HEARTH_<KEY>). Without systemd: sudo -u hearth /opt/hearth/hearth-server

install.sh installs what Hearth needs (ALSA) with apt. Optional, for some features
(Debian/Ubuntu package names):
  pipewire-bin or pulseaudio-utils    play what this machine plays (system sound) in a zone
  libchromaprint-tools                recognise what plays on live inputs (AcoustID)
  libcdio-utils eject                 rip CDs
  chromium                            Spotify Connect devices

Update: unpack the newer archive and run its install.sh again; your data stays.
Remove: sudo /opt/hearth/uninstall.sh   (keeps your data; --purge removes it too)

What's in here:
  hearth, hearth-bridge     the server and the bridge
  web/ themes/ plugins/     the web app, themes, and the plugins that come with Hearth
  systemd/                  the services install.sh sets up
  hearth-server             starts the server with the paths above (the service runs it)
  hearth.example.toml       every setting, explained
  CHANGELOG.md              what changed in each version

Check the download: sha256sum -c SHA256SUMS (the file next to the archive on the release page).
