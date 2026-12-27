# Two distinct PTYs prove that a size query does not borrow another stream.
import fcntl
import os
import pty
import select
import signal
import struct
import subprocess
import sys
import termios

signal.signal(signal.SIGALRM, lambda *_: (_ for _ in ()).throw(TimeoutError("console size probe")))
signal.alarm(15)

def size(fd, rows, columns):
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, columns, 0, 0))

first = pty.openpty()
second = pty.openpty()
size(first[1], 10, 50)
size(second[1], 30, 100)
child = None
try:
    child = subprocess.Popen(
        [sys.argv[1], sys.argv[2], "--engine", sys.argv[3], "--time-limit", "10s"],
        stdin=first[1], stdout=second[1], stderr=subprocess.PIPE,
    )
    def line():
        ready, _, _ = select.select([child.stderr], [], [], 5)
        assert ready, "no console size report"
        return child.stderr.readline()
    assert line() == b"prefixsizes=50,10|100,30|none\n"
    # Wasmtime sees live size changes; Node answers best effort through its
    # public TTY API and may keep the first size (std-console.terminal.size-host).
    # Either way, queued stdin survives the first query.
    live = sys.argv[3] != "node"
    size(first[1], 11, 51)
    size(second[1], 31, 101)
    os.write(first[0], b"continue\n")
    report = line()
    assert report == b"sizes=51,11|101,31|none\n" or not live, report
    size(first[1], 0, 51)
    size(second[1], 31, 0)
    os.write(first[0], b"continue\n")
    report = line()
    assert report == b"sizes=none|none|none\n" or not live, report
    assert child.wait(timeout=5) == 0
finally:
    if child is not None and child.poll() is None:
        child.kill()
        child.wait(timeout=3)
    for pair in (first, second):
        for fd in pair:
            os.close(fd)
