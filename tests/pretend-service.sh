#!/bin/bash
# Installs a harmless system-wide service, so removing one with Login Control can be tried for real.
#   sudo tests/pretend-service.sh install   puts it in place and starts it
#   sudo tests/pretend-service.sh remove    takes it away again, if Login Control didn't
#        tests/pretend-service.sh check     says what is left of it
set -eu
NAME=com.logincontrol.pretend
TOOL="${ROOT:-}/Library/PrivilegedHelperTools/$NAME"
PLIST="${ROOT:-}/Library/LaunchDaemons/$NAME.plist"
case "${1:-}" in
install)
  mkdir -p "$(dirname "$TOOL")"
  printf '#!/bin/bash\n# Pretend service from Login Control. It only sleeps.\nwhile true; do sleep 60; done\n' > "$TOOL"
  chmod 755 "$TOOL"
  cat > "$PLIST" <<X
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Label</key><string>$NAME</string>
<key>ProgramArguments</key><array><string>$TOOL</string></array>
<key>RunAtLoad</key><true/>
</dict></plist>
X
  chmod 644 "$PLIST"
  if [ -z "${ROOT:-}" ]; then
    launchctl enable "system/$NAME"
    launchctl bootstrap system "$PLIST"
  fi
  echo "The pretend service is running. Look for $NAME in Login Control." ;;
remove)
  [ -n "${ROOT:-}" ] || launchctl bootout "system/$NAME" 2>/dev/null || true
  rm -f "$TOOL" "$PLIST"
  echo "The pretend service is gone." ;;
check)
  left=0
  for f in "$TOOL" "$PLIST"; do if [ -e "$f" ]; then echo "Still there: $f"; left=1; fi; done
  if [ -z "${ROOT:-}" ] && launchctl print "system/$NAME" >/dev/null 2>&1; then echo "Still loaded"; left=1; fi
  [ $left = 1 ] || echo "Nothing is left of it." ;;
*) sed -n '2,5p' "$0"; exit 1 ;;
esac
