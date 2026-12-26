#!/bin/sh
# The user's own ssh command of a test, which logs and delegates.
here=$(dirname "$0")
echo user-ssh >> "$here/../ssh.log"
exec "$here/ssh" "$@"
