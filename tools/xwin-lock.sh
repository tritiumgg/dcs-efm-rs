#!/bin/sh
# Runs a command while holding an exclusive lock in cargo-xwin's cache folder.
# Two cargo-xwin builds at once can fail on a shared symlink in that cache, so
# every xwin build in any worktree takes this lock first.
# Usage: tools/xwin-lock.sh <command> [args...]
set -eu
case "$(uname -s)" in
  Darwin) cache="${XWIN_CACHE_DIR:-$HOME/Library/Caches/cargo-xwin}" ;;
  *) cache="${XWIN_CACHE_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/cargo-xwin}" ;;
esac
mkdir -p "$cache"
# perl's flock is on macOS and Linux; `flock(1)` is not on macOS. The lock holds
# until perl exits, after the command ends.
exec perl -MFcntl=:flock -e '
  open(my $f, ">>", shift) or die "xwin-lock: $!\n";
  flock($f, LOCK_EX) or die "xwin-lock: $!\n";
  my $rc = system { $ARGV[0] } @ARGV;
  exit($rc == -1 ? 127 : ($rc & 127 ? 128 + ($rc & 127) : $rc >> 8));
' "$cache/.build.lock" "$@"
