#!/bin/sh
# A fake `ssh` first on `PATH`, so no test reaches a real host, and a test
# sees what `hd` asked ssh for. It logs its arguments to `ssh.log`, then
# serves `example.com` from the test's remotes by running the command it is
# given on the local path; `hang.example.com` connects and then never answers;
# any other host is refused, as `Permission denied (publickey)`.
here=$(dirname "$0")
echo "$*" >> "$here/../ssh.log"
while [ "$1" = -o ]; do shift 2; done
case "$1" in
git@example.com) ;;
git@hang.example.com) exec sleep 20 ;;
*) echo "$1: Permission denied (publickey)." >&2; exit 255 ;;
esac
command=$(printf '%s' "$2" | sed "s|'/|'$here/../remotes/|; s|^git-upload-pack|git upload-pack|")
exec sh -c "$command"
