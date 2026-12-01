#!/bin/bash
# After-install script of the .deb (desktop-shell section 6, ES-05).
#
# It replaces electron-builder's default script because that one picks mode
# 0755 for chrome-sandbox when `unshare --user` works as root, which is also
# true on Ubuntu 24.04 where unprivileged user namespaces are restricted for
# the app itself. chrome-sandbox must be root-owned with mode 4755 so the
# Chromium sandbox runs with its sandbox left on. A failure here fails the
# install rather than leaving an app that cannot start sandboxed.
set -e

APP_DIR='/opt/${sanitizedProductName}'
EXECUTABLE='${executable}'

chown root:root "$APP_DIR/chrome-sandbox"
chmod 4755 "$APP_DIR/chrome-sandbox"

if type update-alternatives >/dev/null 2>&1; then
    if [ -L "/usr/bin/$EXECUTABLE" ] && [ -e "/usr/bin/$EXECUTABLE" ] && [ "$(readlink "/usr/bin/$EXECUTABLE")" != "/etc/alternatives/$EXECUTABLE" ]; then
        rm -f "/usr/bin/$EXECUTABLE"
    fi
    update-alternatives --install "/usr/bin/$EXECUTABLE" "$EXECUTABLE" "$APP_DIR/$EXECUTABLE" 100 || ln -sf "$APP_DIR/$EXECUTABLE" "/usr/bin/$EXECUTABLE"
else
    ln -sf "$APP_DIR/$EXECUTABLE" "/usr/bin/$EXECUTABLE"
fi

if hash update-desktop-database 2>/dev/null; then
    update-desktop-database /usr/share/applications || true
fi
