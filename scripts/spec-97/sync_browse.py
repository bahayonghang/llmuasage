"""Use #98's exact sync load, readiness budget and terminal reads on the candidate."""
import argparse
import os
from pathlib import Path
import sys


def main():
    parser = argparse.ArgumentParser(add_help=False)
    parser.add_argument("--baseline-driver", type=Path, default=os.environ.get("SPEC97_BASELINE_DRIVER"))
    args, remaining = parser.parse_known_args()
    if not args.baseline_driver:
        parser.error("Missing #98 driver location")
    os.environ["SPEC97_BASELINE_DRIVER"] = str(args.baseline_driver.resolve())
    sys.path.insert(0, str(args.baseline_driver.resolve()))
    sys.path.insert(0, str(args.baseline_driver.resolve() / "stress_diagnosis"))
    import frames
    from stress_diagnosis.evidence import historical

    original = frames.unique_control

    def control(nodes, name):
        if name == "全部":
            eligible = [
                n for n in nodes
                if n["name"] == name and n["enabled"] and not n["offscreen"]
                and n["role"] == "ControlType.RadioButton"
            ]
            if len(eligible) != 1:
                raise ValueError("Expected one All date choice")
            return eligible[0]
        return original(nodes, name)

    class Candidate(frames.Replay):
        def __init__(self, *args, **kwargs):
            super().__init__(*args, **kwargs)
            # The frozen ScopeWindow only accepts Button/ListItem/TabItem. Keep
            # the original UIA snapshot and the original client-area safety checks.
            import win32api
            import win32con as wc
            import win32gui as gui

            window = self.win
            click = window.post_click

            def post(name, nodes):
                if name != "全部":
                    return click(name, nodes)
                target = control(nodes, name)
                point = round(target["x"]), round(target["y"])
                x, y = gui.ScreenToClient(window.hwnd, point)
                w, h = window.size()
                if not window.owned() or not (0 <= x < w and 0 <= y < h):
                    raise RuntimeError("All date choice outside the owned client")
                pos = win32api.MAKELONG(x, y)
                for msg, state in [(wc.WM_MOUSEMOVE, 0), (wc.WM_LBUTTONDOWN, wc.MK_LBUTTON),
                                   (wc.WM_LBUTTONUP, 0)]:
                    gui.PostMessage(window.hwnd, msg, state, pos)

            window.post_click = post

        def step(self, name, *expected, **kw):
            if name == "sync.start":
                super().step("sync.preview", "开始同步", "确认同步范围", click=kw["click"],
                             contains=("不限", "自动", "不联网更新价格"))
                kw["click"] = "开始同步"
            if name == "sync.browse" and self.args.profile == "stress":
                kw["correct"] = lambda nodes: historical({
                    n["name"] for n in nodes if not n["offscreen"]
                })
            return super().step(name, *expected, **kw)

    frames.Replay = Candidate
    frames.unique_control = control
    sys.argv[1:] = remaining
    return frames.main()


if __name__ == "__main__":
    sys.exit(main())
