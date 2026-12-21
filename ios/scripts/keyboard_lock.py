"""Hold the preference lock through the matrix shell's EXIT trap."""
import fcntl
import sys

# The parent subshell owns descriptor 9. flock lasts through the last close
# of the shared file description, including the shell's EXIT trap.
fd = 9
try:
    fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
except BlockingIOError:
    print("Waiting for CXMail simulator tests to restore keyboard settings", file=sys.stderr)
    fcntl.flock(fd, fcntl.LOCK_EX)
