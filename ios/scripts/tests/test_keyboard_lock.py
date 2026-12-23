"""Exercise the real matrix with disposable stand-ins for defaults and Xcode."""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

SCRIPTS = Path(__file__).resolve().parents[1]


class KeyboardLockTests(unittest.TestCase):
    def test_unlocked_interleaving_restores_the_wrong_value(self):
        # Two overlapping read/set/restore sequences against the same store.
        store = {"hardware": True}
        first = store["hardware"]
        store["hardware"] = False
        second = store["hardware"]
        store["hardware"] = False
        store["hardware"] = first
        store["hardware"] = second
        self.assertNotEqual(store["hardware"], first)

    def test_concurrent_restores(self):
        matrix = (SCRIPTS/"verify.sh").read_text().split("xcodegen generate\n")[1].split("/usr/bin/python3 ../remote")[0]
        matrix = 'set -euo pipefail\nDUO=a OUT=out\n' + matrix
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root/"scripts").symlink_to(SCRIPTS)
            for name,body in [("defaults",'if [[ $1 == read ]]; then cat pref; else echo "$5" >pref; fi'),
                              ("xcodebuild",'echo "$PPID" >>events; sleep 0.2; echo "$PPID" >>events; echo "Test Case \'-[A.B testC]\' passed (0.001 seconds)."')]:
                stub=root/name
                stub.write_text("#!/bin/bash\n"+body+"\n")
                stub.chmod(0o700)
            (root/"pref").write_text("true\n")
            env=dict(os.environ,CXMAIL_UNSPLIT="1",HOME=folder,PATH=folder+":"+os.environ["PATH"])
            children=[subprocess.Popen(["/bin/bash"],
                cwd=root,env=env,stdin=subprocess.PIPE,stdout=subprocess.DEVNULL,text=True) for _ in range(2)]
            for child in children:
                child.stdin.write(matrix+"\n")
                child.stdin.close()
            for child in children:
                self.assertEqual(child.wait(timeout=10),0)
            a,b,c,d=(root/"events").read_text().splitlines()
            self.assertEqual((a,c),(b,d))
            self.assertNotEqual(a,c)
            self.assertEqual((root/"pref").read_text().strip(),"true")
