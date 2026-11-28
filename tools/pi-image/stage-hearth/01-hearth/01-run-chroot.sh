#!/bin/bash -e
# The hearth user and services (runs inside the image).
id hearth > /dev/null 2>&1 || useradd --system --home-dir /var/lib/hearth --create-home --shell /usr/sbin/nologin hearth
usermod -aG audio,video,render,input,cdrom,dialout hearth
install -d -o hearth -g hearth /var/lib/hearth
systemctl enable hearth-setup.service hearth-bridge.service hearth-kiosk.service hearth-ir.service hearth-server.service
# the first-boot partition grow would take the space meant for /data
systemctl disable rpi-resize.service 2> /dev/null || true
# logs in RAM: the system is read-only anyway, and the card is spared
install -d /etc/systemd/journald.conf.d
printf '[Journal]\nStorage=volatile\nRuntimeMaxUse=32M\n' > /etc/systemd/journald.conf.d/hearth.conf
# overlayroot only when cmdline.txt asks for it (hearth-setup adds overlayroot=tmpfs)
sed -i 's/^overlayroot=.*/overlayroot=""/' /etc/overlayroot.conf 2> /dev/null || true
update-initramfs -u -k all || true
