"""记录详情的首尾裁剪：使用屏幕物理坐标，不打开窗口。"""
import unittest
from unittest.mock import Mock, patch

from records_window import check_model_end


def frame(x, width, height):
    text = dict(id="", role="ControlType.Text", name="codex · 8 tokens · model-" + "long." * 17 + "model-end",
                x=x + width / 2, y=500, width=width, height=height)
    return [text, *(dict(id=key, role="ControlType.Group", x=500, width=700, y=500, height=200)
                    for key in ("reading-sheet", "records-table", "record-detail"))]


@patch("records_window.gui.ClientToScreen", new=lambda hwnd, point: point)
class ModelExtent(unittest.TestCase):
    def setUp(self):
        self.win = Mock(hwnd=1, dpi=120, receipt={"images": [{}]})
        self.win.size.return_value = (900, 1000)

    def test_outer_viewports_can_hide_either_end_of_the_same_line(self):
        for index, left, right, key in [(0, 150, 151, "reading-sheet"), (1, 849, 850, "records-table"),
                                        (0, 151, 850, "reading-sheet"), (1, 150, 849, "records-table")]:
            with self.subTest(index=index, left=left, right=right):
                pair = frame(150, 935, 30), frame(-85, 935, 30)
                view = next(n for n in pair[index] if n["id"] == key)
                view.update(x=(left + right) / 2, width=right - left)
                with self.assertRaisesRegex(RuntimeError, "clipped by " + key):
                    check_model_end(self.win, *pair)

    def test_same_wrong_model_with_valid_endpoints_is_not_original_text(self):
        start, end = frame(150, 935, 30), frame(-85, 935, 30)
        for nodes in (start, end):
            nodes[0]["name"] = nodes[0]["name"].replace("model-", "modle-", 1)
        with self.assertRaisesRegex(RuntimeError, "Wrong model"):
            check_model_end(self.win, start, end)

    def test_enlarged_text_at_125_percent_dpi(self):
        # 18 px × 150%：首帧需 608 物理像素，尾标需 304。只缩外层视口，不改文本框。
        start, end = frame(150, 1803, 58), frame(-953, 1803, 58)
        start[1].update(x=454, width=608)
        end[2].update(x=698, width=304)
        check_model_end(self.win, start, end, body=27)
        self.assertEqual(self.win.receipt["images"][-1]["detail_px"]["viewport"], [546, 400, 850, 600])
        with patch.dict(start[1], x=453.5, width=607), self.assertRaisesRegex(RuntimeError, "clipped by reading-sheet"):
            check_model_end(self.win, start, end, body=27)
        with patch.dict(end[2], x=698.5, width=303), self.assertRaisesRegex(RuntimeError, "clipped by records-table"):
            check_model_end(self.win, start, end, body=27)


if __name__ == "__main__":
    unittest.main()
