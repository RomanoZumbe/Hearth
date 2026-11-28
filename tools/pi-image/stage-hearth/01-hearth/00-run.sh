#!/bin/bash -e
# Hearth's files into the image (runs on the build host; files/ is filled by tools/pi-image/build.sh).
F="${STAGE_DIR}/01-hearth/files"
install -d "${ROOTFS_DIR}/opt/hearth/bin" "${ROOTFS_DIR}/opt/hearth/share"
install -m 755 "$F/bin/hearth" "$F/bin/hearth-bridge" "${ROOTFS_DIR}/opt/hearth/bin/"
install -m 755 "$F/hearth-setup" "$F/hearth-bridge-start" "$F/hearth-kiosk" "$F/hearth-power" "$F/hearth-ir" "$F/hearth-usb" "${ROOTFS_DIR}/opt/hearth/bin/"
# Hearth may restart or shut down the Pi (only these two commands), and dim the screen
install -m 440 "$F/hearth-power.sudoers" "${ROOTFS_DIR}/etc/sudoers.d/hearth-power"
install -m 644 "$F/70-hearth-backlight.rules" "$F/71-hearth-usb.rules" "$F/72-hearth-serial.rules" "${ROOTFS_DIR}/etc/udev/rules.d/"
install -m 644 "$F/waiting.html" "${ROOTFS_DIR}/opt/hearth/share/"
install -m 644 "$F/VERSION" "${ROOTFS_DIR}/opt/hearth/VERSION"
install -m 644 "$F/hearth-setup.service" "$F/hearth-bridge.service" "$F/hearth-kiosk.service" "$F/hearth-ir.service" "$F/hearth-server.service" "$F/hearth-usb@.service" "${ROOTFS_DIR}/etc/systemd/system/"
# the server role's web app and themes (build.sh copies the files in git)
install -d "${ROOTFS_DIR}/opt/hearth/share/web" "${ROOTFS_DIR}/opt/hearth/share/themes"
cp -r "$F/share/web/." "${ROOTFS_DIR}/opt/hearth/share/web/"
cp -r "$F/share/themes/." "${ROOTFS_DIR}/opt/hearth/share/themes/"
install -m 644 "$F/hearth.txt" "$F/hearth-remote.toml" "${ROOTFS_DIR}/boot/firmware/"
# no growing the system partition over the whole card on first boot: that space becomes /data
sed -i 's/ resize//' "${ROOTFS_DIR}/boot/firmware/cmdline.txt"
