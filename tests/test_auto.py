#!/usr/bin/env python3
import os as _os, sys as _sys
_sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
from kit import KIT
"""1205b:auto: подчат без --cwd берёт папку родителя, только если она доверенная.

python3 -m unittest test_auto.py -v
Временный HOME вместо настоящего: ~/.claude.json и сессии не читаются.
"""
import json
import os
import tempfile
import unittest
from importlib.machinery import SourceFileLoader
from importlib.util import module_from_spec, spec_from_loader
from pathlib import Path
from unittest import mock

_l = SourceFileLoader("subchat", str(KIT / "subchat"))
sc = module_from_spec(spec_from_loader("subchat", _l))
_l.exec_module(sc)


class CwdTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = Path(tmp.name)
        self.study = self.home / "Study"
        (self.study / "lab").mkdir(parents=True)
        (self.home / ".claude.json").write_text(json.dumps(
            {"projects": {str(self.study): {"hasTrustDialogAccepted": True}, str(self.home): {}}}))
        mock.patch.dict(os.environ).start()
        os.environ.pop("SUBCHAT_CLAUDE_JSON", None)  # test_claims_subchat ставит его при импорте
        mock.patch.object(sc, "HOME", self.home).start()
        mock.patch.object(sc, "me", return_value="main").start()
        self.addCleanup(mock.patch.stopall)

    def parent_in(self, cwd):
        return mock.patch.object(sc, "session", return_value={"cwd": str(cwd)})

    def test_trusted_counts_the_folders_above(self):
        self.assertTrue(sc.trusted(self.study / "lab"))
        self.assertFalse(sc.trusted(self.home))

    def test_a_trusted_parent_folder_is_the_default(self):
        with self.parent_in(self.study / "lab"):
            self.assertEqual(sc.default_cwd(), str(self.study / "lab"))

    def test_an_untrusted_parent_folder_is_not(self):
        with self.parent_in(self.home):
            self.assertEqual(sc.default_cwd(), os.getcwd())
        with mock.patch.object(sc, "session", return_value=None):
            self.assertEqual(sc.default_cwd(), os.getcwd())


if __name__ == "__main__":
    unittest.main()
