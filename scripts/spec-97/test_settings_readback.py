"""The candidate-only settings result must be evidenced, not copied from the oracle."""

import json
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from PIL import Image

from fixtures import digest
from frame_probe.emit import confirmed


class SettingsReadback(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.folder = Path(temp.name)
        self.expected = dict(
            all=dict(events=2, tokens=4, cost=None, sessions=1, priced=0),
            channels=dict(input_tokens=3, output_tokens=1),
        )
        self.receipt = dict(
            scenario="settings",
            profile="edge",
            actions=[
                dict(id="cold.overview", start_qpc_ns=1, uia_observed_qpc_ns=2, observed=True),
                dict(id="settings.open", start_qpc_ns=3, uia_observed_qpc_ns=5, observed=True),
            ],
            launches=[dict(initial_client=[1600, 1000])],
            composed_sha256={},
        )
        self.sample = dict(
            scenario="settings.open", profile="edge", side="candidate", uia_sha256={}
        )
        self.reference = ["zh", "dark", "refresh off"]
        self.write("cold.overview", [self.node("Text", title) for title in (
            "全部时间", "时区 · UTC", "Token 总量", "4", "已知费用 · USD", "未计价",
            "已计价记录", "0 / 2", "记录", "2", "会话", "1", "非缓存输入 · Token", "3",
            "输出 · Token", "1",
        )] + [self.node("Button", "设置")])
        self.controls = [
            self.node("Pane", "llmusage"),
            self.node("Button", "返回", focused=True),
            self.node("Edit", "搜索设置"),
            self.node("TabItem", "常规", selected=True),
            self.node("Button", "界面语言 · Ctrl+L · 简体中文", y=320),
            self.node("Button", "统计刷新", y=420),
            self.node("Text", "关", x=1200, y=420),
        ]
        self.write("settings.open", self.controls)
        self.background((24, 33, 43))

    @staticmethod
    def node(role, name, **props):
        return dict(dict(role="ControlType." + role, name=name, offscreen=False,
                         x=800, y=500, focused=False, enabled=True), **props)

    def write(self, step, nodes):
        path = self.folder / (step + ".uia.json")
        path.write_text(json.dumps(nodes), encoding="utf8")
        self.sample["uia_sha256"][step] = digest(path)

    def background(self, color):
        path = self.folder / "settings.open.png"
        Image.new("RGB", (1600, 1000), color).save(path)
        self.receipt["composed_sha256"]["settings.open"] = digest(path)

    def read(self):
        return confirmed(self.folder, self.receipt, self.sample, self.expected, {}, self.reference)

    def test_first_open_verifies_independent_defaults(self):
        self.assertEqual(self.read(), self.reference)
        self.sample["side"] = "base"
        with self.assertRaises(ValueError):
            self.read()

    def test_rejects_resealed_different_language_refresh_and_geometry(self):
        for index, changes in (
            (4, dict(name="English")), (5, dict(offscreen=True)), (6, dict(name="30 秒")),
            (6, dict(y=320)), (6, dict(x=1800)), (3, dict(selected=False)),
        ):
            with self.subTest(index=index, changes=changes):
                nodes = self.controls.copy()
                nodes[index] = dict(nodes[index], **changes)
                self.write("settings.open", nodes)
                with self.assertRaises(ValueError):
                    self.read()

    def test_wrong_theme_or_unrelated_action_fails(self):
        self.background((255, 255, 255))
        with self.assertRaises(ValueError):
            self.read()
        self.background((24, 33, 43))
        self.receipt["actions"][0]["uia_observed_qpc_ns"] = 4
        with self.assertRaises(ValueError):
            self.read()
