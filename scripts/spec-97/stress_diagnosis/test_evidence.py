"""The busy control and the correct historical range must be visible together."""

import unittest

from evidence import historical

SCOPE = "全部来源  ·  2026-01-01 → 2026-11-14  ·  UTC"
TOTALS = "3,608,640 Token · 157,440 条记录 · 9,840 个会话"


class SyncBrowse(unittest.TestCase):
    def test_busy_history(self):
        self.assertTrue(historical({"取消", SCOPE, TOTALS}))

    def test_rejects_recovery_and_wrong_totals(self):
        for names in (
            {"再次同步", SCOPE, TOTALS},
            {"取消", "再次同步", SCOPE, TOTALS},
            {"取消", SCOPE, TOTALS.replace("157,440", "157,441")},
            {"取消", SCOPE, TOTALS.replace("3,608,640", "3,608,641")},
            {"取消", SCOPE.replace("11-14", "11-15"), TOTALS},
        ):
            with self.subTest(names=names):
                self.assertFalse(historical(names))
