import json
import io
import threading
import time
import tkinter as tk
import unittest

import preview


FILE = {
    "title": "Handover.docx",
    "url": "https://contoso.sharepoint.com/sites/test/Handover.docx",
    "reason": "Contains the handover checklist.",
}


class Results(unittest.TestCase):
    def test_valid_empty_duplicate_and_invalid_link_results(self):
        self.assertEqual(preview.candidates('{"files":[]}', lambda url: url), [])
        answer = json.dumps({"files": [FILE, FILE, {**FILE, "url": "https://example.com/file"}]})
        rows = preview.candidates(answer, lambda url: url if "sharepoint" in url else None)
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0]["title"], FILE["title"])

    def test_malformed_schema_is_not_an_empty_success(self):
        bad = [
            '{"files":[],"files":[]}', '{"files":{},"error":"denied"}',
            json.dumps({"files": [FILE] * 9}),
            json.dumps({"files": [{**FILE, "reason": ""}]}),
            json.dumps({"files": [{**FILE, "title": "a\nb"}]}),
            json.dumps({"files": [{**FILE, "extra": "unexpected"}]}),
            json.dumps({"files": [{**FILE, "title": "é" * 257}]}),
            json.dumps({"files": [{**FILE, "reason": 1}]}),
        ]
        for answer in bad:
            with self.subTest(answer=answer), self.assertRaises(ValueError):
                preview.candidates(answer, lambda url: url)

    def test_question_preserves_user_text_and_bounds_the_prefix(self):
        question = "Which document mentions the handover?"
        self.assertEqual(preview.prefixed(question), preview.PREFIX + question)
        for invalid in ("", "\0", "a" * 4096):
            with self.assertRaises(ValueError):
                preview.prefixed(invalid)
        self.assertEqual(preview.stdin_question(io.StringIO(question + "\r\n")), question)
        with self.assertRaises(ValueError):
            preview.stdin_question(io.StringIO(question + "\n" * 4099 + "extra"))

    def test_native_url_policy_without_authentication(self):
        job = preview.Job(preview.HELPER, preview.CLIENT_ID)
        self.assertEqual(job.validate_url(FILE["url"]), FILE["url"])
        for url in ("http://contoso.sharepoint.com/file", "https://example.com/file",
                    "https://user@contoso.sharepoint.com/file",
                    "https://contoso.sharepoint.com:444/file"):
            with self.subTest(url=url):
                self.assertIsNone(job.validate_url(url))


class FakeJob:
    def __init__(self):
        self.started = threading.Event()
        self.release = threading.Event()
        self.cancelled = False

    def search(self, question):
        self.started.set()
        if not self.release.wait(3):
            raise RuntimeError("Synthetic worker was not released")
        return [{**FILE, "open_url": FILE["url"]}]

    def cancel(self):
        self.cancelled = True
        self.release.set()


class Window(unittest.TestCase):
    def setUp(self):
        self.root = tk.Tk()
        self.job = FakeJob()
        self.window = preview.Preview(self.root, lambda: self.job)
        self.root.update()

    def tearDown(self):
        self.window.close()

    def settle(self, ready):
        deadline = time.monotonic() + 3
        while not ready() and time.monotonic() < deadline:
            self.root.update()
            time.sleep(0.01)
        self.assertTrue(ready())

    def test_toggle_keyboard_submission_and_stale_results(self):
        self.assertFalse(self.window.enabled.get())
        self.window.query.insert(0, "Which document has the checklist?")
        self.window.submit()
        self.assertFalse(self.job.started.is_set())
        self.window.toggle.focus_force()
        self.window.toggle.event_generate("<KeyPress-space>")
        self.window.toggle.event_generate("<KeyRelease-space>")
        self.root.update()
        self.assertTrue(self.window.enabled.get())
        self.window.query.focus_force()
        self.window.query.event_generate("<Return>")
        self.settle(self.job.started.is_set)
        self.window.toggle.invoke()
        self.assertTrue(self.job.cancelled)
        self.window.events.put((self.window.generation - 1, [FILE], None, 1))
        self.window.poll()
        self.assertEqual(self.window.rows, {})
        self.assertEqual(self.window.list.get_children(), ())

    def test_completed_file_is_displayed(self):
        self.window.toggle.invoke()
        self.window.query.insert(0, "Find a checklist")
        self.window.submit()
        self.job.release.set()
        self.settle(lambda: bool(self.window.rows))
        row = self.window.list.item("0", "values")
        self.assertEqual(row, (FILE["title"], FILE["reason"]))


if __name__ == "__main__":
    unittest.main()
