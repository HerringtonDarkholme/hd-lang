# Ctrl-C in a real terminal, which goes to the group that has it and not to `hd` alone.
# `terminal.py HD FILE ENGINE WAITS STATUS`: the program waits for the signal WAITS, and
# `hd` has to end with STATUS, below zero by that signal.
import os
import pty
import signal
import sys

hd, file, engine, waits, wanted = sys.argv[1:]
pid, terminal = pty.fork()
if pid == 0:
    os.execv(hd, [hd, file, "--engine", engine, "--", waits])
signal.signal(signal.SIGALRM, lambda *_: os.kill(pid, signal.SIGKILL))
signal.alarm(20)
output = b""
sent = False
while True:
    try:
        chunk = os.read(terminal, 65536)
    except OSError:
        break
    if not chunk:
        break
    output += chunk
    if b"ready" in output and not sent:
        sent = True
        # Node leads a group of its own, which has the terminal as long as it runs.
        assert (os.tcgetpgrp(terminal) == pid) == (engine != "node")
        os.write(terminal, b"\x03")
_, status = os.waitpid(pid, 0)
os.close(terminal)
assert os.waitstatus_to_exitcode(status) == int(wanted), (status, output)
# Only a program that waited for it goes on.
assert (b"handled" in output) == (int(wanted) == 0), output
