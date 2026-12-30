"""Negative controls for the regression harness. No device or compiler required."""
from pathlib import Path
from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
import tempfile
import unittest
from unittest.mock import patch

from compare import compare, known_message, rows, validate
from matrix import FIXTURES, PROFILES
from run import cycle_diagnostic, main, summarize


class RegressionTests(unittest.TestCase):
    def test_matrix(self):
        files = {f"{p.name}/{name}.bin" for p in PROFILES for name in p.files}
        self.assertEqual((len(PROFILES), len(files)), (16, 42))
        self.assertEqual(files, {p.relative_to(FIXTURES).as_posix() for p in FIXTURES.glob("*/*.bin")})

    def test_numeric_stamp_and_dictionary_location_only(self):
        go = dict(id=1, ts32="0,000_012", message="ok", file="file.c", line=31)
        rust = dict(go, ts32="12", file="../../App/file.c")
        locations = {"1": {"File": rust["file"]}}
        self.assertEqual(compare([go], [rust], locations)[0], [])
        for key, val in [("ts32", "13"), ("file", "wrong/file.c"), ("line", 32), ("fields", None)]:
            diff, _ = compare([go], [dict(rust, **{key: val})], locations)
            self.assertEqual([d["key"] for d in diff], [key])
        self.assertTrue(compare([go], [dict(rust, ts16="12", ts32="12")], locations)[0])

    def test_known_message_does_not_hide_new_errors(self):
        go = dict(id=1002, message="中文测试 xSerial 100%%", level="INFO", fields={"x": 5})
        rust = dict(go, message=go["message"][:-1], fields={"x": 6}, level="ERROR")
        diff, _ = compare([go], [rust], {})
        self.assertEqual([(d["key"], d["known"]) for d in diff],
                         [("fields", False), ("level", False), ("message", True)])
        self.assertFalse(known_message(1002, go["message"], "wrong"))

    def test_wave_bit_patterns(self):
        go = "%!f(int32=1094189056) %!f(int32=000) %!f(int32=1103626240) %!f(int32=1065353216) "
        rust = "11.500 0.000 25.000 1.000 "
        self.assertTrue(known_message(1113, go, rust))
        self.assertFalse(known_message(1113, go, rust.replace("25.", "26.")))
        self.assertFalse(known_message(1113, go[:24], rust))

    def test_omission_reorder_and_repeated_ids(self):
        a, b = dict(id=1036, message="burst 1"), dict(id=1036, message="burst 2")
        for actual in [[a], [b, a], [a, a], [a, b, b]]:
            self.assertTrue(compare([a, b], actual, {})[0])
        with self.assertRaises(ValueError):
            rows(b"")
        with self.assertRaises(ValueError):
            rows(b'{"id": 1}\n')

    def test_thread_count_alone_is_not_enough(self):
        with self.assertRaises(ValueError):
            validate(PROFILES[0], "threads", [dict(id=1036, message="burst 1000")] * 512)

    def test_new_cycle_warning_fails(self):
        diag = b"CYCLE_ERROR:\x07 188 != 192  (count= 1 )"
        self.assertTrue(cycle_diagnostic(PROFILES[0], "edges", diag))
        for name, data in [("edges", diag + diag), ("capture", diag), ("edges", b"unexpected")]:
            with self.assertRaises(ValueError):
                cycle_diagnostic(PROFILES[0], name, data)

    def test_status(self):
        items = [dict(status="PASS", stream="example", virtual=True, mode="NONE") for _ in range(42)]
        report = dict(source="test", streams=items, strict=False, seconds=1, app="-", protocol="PASS")
        self.assertIn("· PASS", summarize(report))
        items[0].update(known={"1048": 1}, status="DIFF")
        self.assertIn("· KNOWN_DIFF", summarize(report))
        report["strict"] = True
        self.assertIn("· FAIL", summarize(report))
        report["strict"] = False
        items[0].update(status="FAIL", unexpected=1)
        self.assertIn("· FAIL", summarize(report))

    def test_missing_official_tool_cannot_pass(self):
        with tempfile.TemporaryDirectory() as folder, patch("run.TARGET", Path(folder)), \
                patch("sys.argv", ["run.py", "--trice", str(Path(folder) / "missing.exe")]):
            with redirect_stdout(StringIO()), redirect_stderr(StringIO()):
                self.assertEqual(main(), 1)
            self.assertEqual(len(list(Path(folder).glob("trice-simulator/*/report.json"))), 1)


if __name__ == "__main__":
    unittest.main()
