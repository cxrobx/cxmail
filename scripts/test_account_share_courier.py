import base64
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
import uuid

import account_share_courier as courier


class Courier(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = Path(tmp.name) / "laptop"
        self.mini = Path(tmp.name) / "mini"
        self.laptop = self.home / "Library/Application Support/com.cxmail.app"
        for root in [self.mini, self.laptop]:
            for box in ["inbox", "outbox"]:
                (root / "AccountShare" / box).mkdir(parents=True)

    def command(self, loader):
        return ["/usr/bin/env", "HOME=" + str(self.home), sys.executable, "-I", "-c", loader, "--peer"]

    def run_once(self):
        code = courier.run(self.mini, self.command)
        return code, json.loads((self.mini / "AccountShareCourier/status.json").read_text())

    def post(self, root, data=b"sealed", name=None):
        name = name or f"{uuid.uuid4()}.cxshare"
        (root / "AccountShare/outbox" / name).write_bytes(data)
        return name

    def box(self, root, name):
        return {p.name: p.read_bytes() for p in (root / "AccountShare" / name).iterdir()}

    def test_files_go_both_ways_and_leave_the_outbox(self):
        a = self.post(self.mini, b"from the mini \x00\xff")
        b = self.post(self.laptop, b"from the laptop")
        code, status = self.run_once()
        self.assertEqual((code, status["received"], status["sent"]), (0, 1, 1))
        self.assertEqual(self.box(self.laptop, "inbox"), {a: b"from the mini \x00\xff"})
        self.assertEqual(self.box(self.mini, "inbox"), {b: b"from the laptop"})
        for root in [self.mini, self.laptop]:
            self.assertEqual(self.box(root, "outbox"), {})
        file = self.mini / "AccountShare/inbox" / b
        self.assertEqual(file.stat().st_mode & 0o777, 0o600)

    def test_a_lost_connection_loses_nothing(self):
        name = self.post(self.mini)
        code = courier.run(self.mini, lambda _: ["/usr/bin/false"])
        self.assertEqual(code, 1)
        self.assertEqual(self.box(self.mini, "outbox"), {name: b"sealed"})
        self.run_once()
        self.assertEqual(self.box(self.laptop, "inbox"), {name: b"sealed"})

    def test_nothing_moves_while_either_mac_has_sharing_off(self):
        name = self.post(self.mini)
        (self.laptop / "AccountShare/inbox").rmdir()
        self.assertEqual(self.run_once()[1]["other_mac"], "off")
        self.assertEqual(self.box(self.mini, "outbox"), {name: b"sealed"})
        (self.mini / "AccountShare/inbox").rmdir()
        never = lambda _: self.fail("connected with sharing off")
        self.assertEqual(courier.run(self.mini, never), 0)

    def test_a_folder_that_is_a_link_counts_as_off(self):
        name = self.post(self.mini)
        elsewhere = self.home / "elsewhere"
        elsewhere.mkdir()
        inbox = self.laptop / "AccountShare/inbox"
        inbox.rmdir()
        inbox.symlink_to(elsewhere)
        self.assertEqual(self.run_once()[1]["other_mac"], "off")
        self.assertEqual(list(elsewhere.iterdir()), [])
        self.assertEqual(self.box(self.mini, "outbox"), {name: b"sealed"})

    def test_the_status_never_goes_through_a_link(self):
        target = self.home / "target"
        target.parent.mkdir(exist_ok=True)
        target.write_text("mine")
        (self.mini / "AccountShareCourier").mkdir()
        (self.mini / "AccountShareCourier/status.tmp").symlink_to(target)
        self.assertEqual(self.run_once()[1]["result"], "ok")
        self.assertEqual(target.read_text(), "mine")

    def test_only_sealed_files_of_a_sane_size_travel(self):
        self.post(self.mini, name="notes.txt")
        self.post(self.mini, name=f"{uuid.uuid4()}.part")
        self.post(self.mini, b"x" * (courier.MAX_FILE + 1))
        secret = self.mini / "secret"
        secret.write_bytes(b"elsewhere")
        os.symlink(secret, self.mini / "AccountShare/outbox" / f"{uuid.uuid4()}.cxshare")
        os.mkfifo(self.mini / "AccountShare/outbox" / f"{uuid.uuid4()}.cxshare")
        good = self.post(self.mini)
        self.assertEqual(self.run_once()[1]["sent"], 1)
        self.assertEqual(list(self.box(self.laptop, "inbox")), [good])

    def test_the_other_mac_cannot_choose_where_a_file_lands_or_what_is_deleted(self):
        data = base64.b64encode(b"x").decode()
        names = ["../../escaped.cxshare", "/tmp/x.cxshare", "a/b.cxshare", "x.cxshare", ""]
        self.assertEqual(courier.deliver(self.mini, {name: data for name in names}), [])
        self.assertEqual(self.box(self.mini, "inbox"), {})
        kept = self.mini / "cxmail.db"
        kept.write_bytes(b"mail")
        name = self.post(self.mini)
        courier.delivered(self.mini, ["../../cxmail.db", name], {})
        self.assertTrue(kept.exists())
        self.assertEqual(list(self.box(self.mini, "outbox")), [name])

    def test_status_and_output_hold_no_file_names_or_contents(self):
        name = self.post(self.mini, b"SECRETMARK")
        self.run_once()
        status = (self.mini / "AccountShareCourier/status.json").read_text()
        self.assertNotIn(name[:8], status)
        self.assertNotIn("SECRETMARK", status)

    def test_a_long_queue_drains(self):
        for _ in range(courier.MAX_FILES + 5):
            self.post(self.mini)
        self.assertEqual(self.run_once()[1]["sent"], courier.MAX_FILES)
        self.assertEqual(self.run_once()[1]["sent"], 5)

    def test_a_full_load_of_the_largest_files_fits_in_one_answer(self):
        for _ in range(courier.MAX_FILES):
            self.post(self.laptop, os.urandom(courier.MAX_FILE))
        self.assertEqual(self.run_once()[1]["received"], courier.MAX_FILES)

    def test_an_endless_or_cut_off_answer_is_not_read_to_the_end(self):
        name = self.post(self.mini)
        for flood in ["yes x | tr -d '\\n'", "printf '{\"a\":'"]:
            code = courier.run(self.mini, lambda _: ["/bin/sh", "-c", flood])
            self.assertEqual(code, 1, flood)
        self.assertEqual(self.box(self.mini, "outbox"), {name: b"sealed"})


if __name__ == "__main__":
    unittest.main()
