"""Run the frozen navigation protocol at the range fixture's clock, with an idle Overview."""

import argparse
from pathlib import Path
import runpy

module = runpy.run_path(
    str(Path(__file__).resolve().parents[2] / "76-web-navigation.py")
)
parser = argparse.ArgumentParser(description=__doc__)
for flag in ("cli", "fixture", "edge", "output"):
    parser.add_argument("--" + flag, required=True, type=Path)
parser.add_argument("--revision", required=True)
parser.add_argument("--clock", default="2026-12-04T12:00:00Z")
args = parser.parse_args()
run = module["run"]
run.__globals__["CLOCK"] = args.clock


def settle_first_page(page):
    original = module["settle"]
    original(page)
    page.wait_for_timeout(1500)
    run.__globals__["settle"] = original


run.__globals__["settle"] = settle_first_page
run(args)
