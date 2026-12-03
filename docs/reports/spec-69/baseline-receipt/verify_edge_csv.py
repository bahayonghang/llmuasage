"""Verify captured CSV bytes and optionally compare two fresh old-version product exports."""
import argparse
import base64
import codecs
import csv
import hashlib
import io
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent


def describe(data):
    if not data.startswith(codecs.BOM_UTF8) or data.count(codecs.BOM_UTF8) != 1:
        raise ValueError("Expected exactly one UTF-8 BOM at byte zero.")
    text = data.decode("utf-8-sig", errors="strict")
    if "\r" in text.replace("\r\n", "") or "\n" in text.replace("\r\n", ""):
        raise ValueError("Mixed CSV line endings.")
    sections = []
    for block in text.split("\r\n\r\n"):
        title, header, *rows = csv.reader(io.StringIO(block, newline=""), strict=True)
        if len(title) != 1 or any(len(row) != len(header) for row in rows):
            raise ValueError("Invalid section title or row width.")
        sections.append({"title": title[0], "headers": header, "data_rows": len(rows)})
    formula_row = '"\'=synthetic,""routed""",9,0.25'
    [raw] = [line for line in text.split("\r\n") if line == formula_row]
    [parsed] = list(csv.reader([raw], strict=True))
    if parsed != ['\'=synthetic,"routed"', "9", "0.25"]:
        raise ValueError("CSV formula prefix, embedded comma, or escaped quotation marks changed.")
    return {"bytes": len(data), "sha256": hashlib.sha256(data).hexdigest(), "encoding": "UTF-8",
            "bom_count": 1, "line_ending": "CRLF", "crlf_count": text.count("\r\n"),
            "trailing_crlf": text.endswith("\r\n"), "sections": sections, "formula_row": raw,
            "formula_model_after_csv_parse": parsed[0]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--web", type=Path)
    parser.add_argument("--native", type=Path)
    args = parser.parse_args()
    receipt = json.loads((HERE / "edge-csv.json").read_text(encoding="utf-8"))
    golden = base64.b64decode(receipt["golden_base64"], validate=True)
    if describe(golden) != receipt["csv"]:
        raise ValueError("Stored metadata and golden bytes disagree.")
    for mode, path in (("web", args.web), ("native", args.native)):
        captured = receipt["captures"][mode]
        if captured["sha256"] != receipt["csv"]["sha256"] or captured["bytes"] != len(golden):
            raise ValueError(f"{mode} transcript does not match the byte reference.")
        if path:
            data = path.read_bytes()
            if data != golden:
                raise ValueError(f"{mode} differs from the old product golden bytes.")
            print(f"{mode}: matched {len(data)} bytes")
    print(f"{len(receipt['csv']['sections'])} ordered sections, single BOM, {receipt['csv']['crlf_count']} CRLF, formula escaped")


if __name__ == "__main__":
    main()

