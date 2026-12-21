#!/bin/sh
# `apt-get update` on a Linux runner, without packages.microsoft.com.
#
# The runner images list Microsoft's repository (`microsoft-prod`, and any
# other source file naming that host); nothing we install comes from it.
# Its InRelease has answered 403 ("no longer signed") and `apt-get update`
# exited 100 on it, failing the job. Its source files go first; an error
# from any other source still fails the update.
set -eu
for f in /etc/apt/sources.list.d/*; do
  [ -f "$f" ] || continue
  if grep -q 'packages\.microsoft\.com' "$f"; then
    echo "apt: dropping $f (packages.microsoft.com)"
    sudo rm -f "$f"
  fi
done
sudo apt-get update
