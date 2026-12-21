from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Any

ZSTD_MAGIC = b"\x28\xb5\x2f\xfd"
ID_PREFIXES = (
    "p_card-",
    "pdrink_",
    "pitem_",
    "i_card-",
    "produce-",
    "p_card_custom-",
    "g_effect-",
    "s_card-",
)
CARD_UPGRADE_SUFFIX = re.compile(r"\+\d+$")


def jsonl(path: Path) -> list[dict[str, Any]]:
    return [json.loads(line) for line in path.read_bytes().splitlines() if line.strip()]


def collect(paths: list[Path]) -> tuple[dict[str, Any], list[dict[str, Any]]]:
    if not paths:
        raise ValueError("Expected at least one run directory")
    if len(paths) == 1 and not (paths[0] / "manifest.json").exists():
        steps_path = paths[0] / "steps.jsonl"
        if steps_path.exists():
            return {}, jsonl(steps_path)
        raise ValueError(f"No manifest.json or steps.jsonl found in {paths[0]}")

    parts = sorted(
        ((json.loads((p / "manifest.json").read_bytes()), p) for p in paths),
        key=lambda pair: pair[0]["startedAt"],
    )
    ids = {m["produceRunId"] for m, _ in parts}
    if len(ids) != 1 or len({m["runId"] for m, _ in parts}) != len(parts):
        raise ValueError("Expected distinct segments from one produceRunId")

    events: list[dict[str, Any]] = []
    files: dict[str, Any] = {"produce.jsonl": events}
    for i, (meta, path) in enumerate(parts, 1):
        if meta.get("status") == "running":
            raise ValueError(f"Wait for {path.name} to finish")
        produce_path = path / "produce.jsonl"
        if produce_path.exists():
            for row in jsonl(produce_path):
                if (
                    row.get("kind") == "settlement"
                    and events
                    and events[-1].get("kind") == "settlement"
                    and row.get("screen") == events[-1].get("screen")
                    and row.get("state") == events[-1].get("state")
                ):
                    continue
                events.append(row)
        for folder, glob in [("exams", "*.jsonl"), ("mismatches", "*.json")]:
            sub = path / folder
            if not sub.exists():
                continue
            for f in sorted(sub.glob(glob)):
                data = jsonl(f) if f.suffix == ".jsonl" else json.loads(f.read_bytes())
                files[f"{folder}/{i:02}_{f.name}"] = data

    files["manifest.json"] = dict(
        runId=parts[0][0]["produceRunId"],
        produceRunId=parts[0][0]["produceRunId"],
        status=parts[-1][0]["status"],
        reason=parts[-1][0].get("reason"),
        startedAt=parts[0][0].get("startedAt"),
        endedAt=parts[-1][0].get("endedAt"),
        pilotVersion=parts[-1][0].get("pilotVersion"),
        pilotRevision=parts[-1][0].get("pilotRevision"),
        solverVersion=parts[-1][0].get("solverVersion"),
        masterHash=parts[-1][0].get("masterHash"),
        config=parts[-1][0].get("config"),
        segments=[m for m, _ in parts],
    )
    return files, []


def _decompress_zstd(raw: bytes) -> bytes:
    idx = raw.find(ZSTD_MAGIC)
    if idx < 0:
        raise ValueError("Zstandard frame magic not found in master pack")
    payload = raw[idx:]
    try:
        from compression import zstd as std_zstd  # Python 3.14+

        return std_zstd.decompress(payload)
    except ImportError:
        pass
    try:
        import zstandard  # type: ignore[import-not-found]

        dctx = zstandard.ZstdDecompressor()
        with dctx.stream_reader(payload) as reader:
            return reader.read()
    except ImportError as exc:
        raise RuntimeError(
            "Neither stdlib compression.zstd (Python 3.14+) nor third-party 'zstandard' is available"
        ) from exc


def _scan_ids(obj: Any, found: set[str]) -> None:
    if isinstance(obj, str):
        if obj.startswith(ID_PREFIXES):
            found.add(obj)
            if obj.startswith("p_card-") and "+" in obj:
                found.add(CARD_UPGRADE_SUFFIX.sub("", obj))
        return
    if isinstance(obj, list):
        for item in obj:
            _scan_ids(item, found)
        return
    if isinstance(obj, dict):
        for val in obj.values():
            _scan_ids(val, found)


def _load_master_tables(master_path: Path) -> dict[str, Any] | None:
    if not master_path.exists():
        return None
    raw = master_path.read_bytes()
    if raw.lstrip().startswith(b"{"):
        data = json.loads(raw)
    else:
        data = json.loads(_decompress_zstd(raw))
    if isinstance(data, dict) and isinstance(data.get("tables"), dict):
        return data["tables"]
    return data if isinstance(data, dict) else None


def build_master_dict(
    files: dict[str, Any],
    steps: list[dict[str, Any]],
    master_path: Path | None,
) -> dict[str, Any]:
    referenced: set[str] = set()
    _scan_ids(files, referenced)
    if steps:
        _scan_ids(steps, referenced)

    catalog: dict[str, dict[str, Any]] = {
        "cards": {},
        "drinks": {},
        "items": {},
        "idols": {},
        "produces": {},
        "customizes": {},
        "growEffects": {},
        "supports": {},
    }

    if master_path is None:
        return catalog

    try:
        tables = _load_master_tables(master_path)
    except Exception as exc:
        print(f"[produce_report] warning: could not read {master_path}: {exc}", file=sys.stderr)
        return catalog

    if not tables:
        return catalog

    # ProduceCard: prefer upgradeCount == 0 for canonical base name
    card_best: dict[str, tuple[int, dict[str, Any]]] = {}
    for row in tables.get("ProduceCard") or []:
        cid = row.get("id")
        if not cid or cid not in referenced:
            continue
        upg = int(row.get("upgradeCount") or 0)
        prev = card_best.get(cid)
        if prev is not None and prev[0] <= upg:
            continue
        name = str(row.get("name") or "")
        if upg > 0 and name.endswith("+"):
            name = name[:-1]
        entry: dict[str, Any] = {"name": name}
        if row.get("rarity"):
            entry["rarity"] = row["rarity"]
        if row.get("category"):
            entry["category"] = row["category"]
        if row.get("planType"):
            entry["planType"] = row["planType"]
        if row.get("playMovePositionType") == "Lost":
            entry["exhaust"] = True
        elif row.get("playMovePositionType") == "Grave":
            entry["exhaust"] = False
        card_best[cid] = (upg, entry)
    for cid, (_, entry) in card_best.items():
        catalog["cards"][cid] = entry

    for row in tables.get("ProduceDrink") or []:
        did = row.get("id")
        if not did or did not in referenced:
            continue
        catalog["drinks"][did] = {
            k: v
            for k, v in {
                "name": row.get("name"),
                "rarity": row.get("rarity"),
                "planType": row.get("planType"),
            }.items()
            if v is not None
        }

    for row in tables.get("ProduceItem") or []:
        iid = row.get("id")
        if not iid or iid not in referenced:
            continue
        catalog["items"][iid] = {
            k: v
            for k, v in {
                "name": row.get("name"),
                "rarity": row.get("rarity"),
                "planType": row.get("planType"),
            }.items()
            if v is not None
        }

    for row in tables.get("IdolCard") or []:
        iid = row.get("id")
        if not iid or iid not in referenced:
            continue
        catalog["idols"][iid] = {
            k: v
            for k, v in {
                "name": row.get("name") or row.get("cardName"),
                "characterName": row.get("characterName"),
                "characterId": row.get("characterId"),
                "rarity": row.get("rarity"),
                "planType": row.get("planType"),
            }.items()
            if v is not None
        }

    # Include all Produce scenarios (tiny table, ~8 rows)
    for row in tables.get("Produce") or []:
        pid = row.get("id")
        if not pid:
            continue
        catalog["produces"][pid] = {
            k: v
            for k, v in {
                "name": row.get("name"),
                "splitType": row.get("produceSplitType"),
            }.items()
            if v is not None
        }

    # ProduceCardCustomize -> also pull referenced grow effect IDs
    extra_grow_ids: set[str] = set()
    for row in tables.get("ProduceCardCustomize") or []:
        cid = row.get("id")
        if not cid or cid not in referenced:
            continue
        effs = row.get("produceCardGrowEffectIds") or row.get("produceCardGrowEffectIdList") or []
        for eff_id in effs:
            if isinstance(eff_id, str):
                extra_grow_ids.add(eff_id)
        entry = {}
        if row.get("producePoint") is not None:
            entry["cost"] = row["producePoint"]
        if effs:
            entry["effects"] = effs
        catalog["customizes"][cid] = entry

    grow_needed = referenced | extra_grow_ids
    for row in tables.get("ProduceCardGrowEffect") or []:
        gid = row.get("id")
        if not gid or gid not in grow_needed:
            continue
        entry = {}
        if row.get("effectType"):
            entry["type"] = row["effectType"]
        if row.get("value") is not None:
            entry["value"] = row["value"]
        if row.get("playProduceExamEffectId"):
            entry["examEffect"] = row["playProduceExamEffectId"]
        catalog["growEffects"][gid] = entry

    for row in tables.get("SupportCard") or []:
        sid = row.get("id")
        if not sid or sid not in referenced:
            continue
        catalog["supports"][sid] = {
            k: v
            for k, v in {
                "name": row.get("name") or row.get("cardName"),
                "rarity": row.get("rarity"),
                "planType": row.get("planType"),
                "characterName": row.get("characterName"),
            }.items()
            if v is not None
        }

    return catalog


def _js_json_literal(obj: Any) -> str:
    raw = json.dumps(obj, ensure_ascii=False, allow_nan=False, separators=(",", ":"))
    safe = (
        raw.replace("<", r"\u003c")
        .replace(">", r"\u003e")
        .replace("\u2028", r"\u2028")
        .replace("\u2029", r"\u2029")
    )
    return f"JSON.parse({json.dumps(safe, ensure_ascii=False)})"


def default_master_path() -> Path | None:
    candidate = Path(__file__).resolve().parent.parent / "data" / "master.gkmp"
    return candidate if candidate.exists() else None


def generate_report(
    run_paths: list[Path],
    output_path: Path | None = None,
    master_path: Path | None = None,
    use_master: bool = True,
) -> Path:
    files, steps = collect(run_paths)
    resolved_master = None
    if use_master:
        resolved_master = master_path if master_path is not None else default_master_path()
    master = build_master_dict(files, steps, resolved_master)

    template = Path(__file__).with_name("produce-report.html").read_text(encoding="utf-8")
    boot_args = f"{_js_json_literal(files)}, {_js_json_literal(steps)}, {_js_json_literal(master)}"
    boot_call = (
        f"bootEmbedded({boot_args});"
        if "function bootEmbedded(" in template
        else f"try{{show({boot_args});}}catch(e){{var s=document.getElementById('status');if(s)s.textContent='加载失败：'+(e&&e.message||e);}}"
    )
    marker = "/*__EMBEDDED_RUN__*/"
    if marker in template:
        html = template.replace(marker, boot_call, 1)
    else:
        idx = template.rfind("</script>")
        if idx < 0:
            raise ValueError("Template produce-report.html missing </script> tag")
        html = template[:idx] + boot_call + "\n" + template[idx:]

    output = output_path if output_path is not None else (run_paths[0] / "produce-report.html")
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(html, encoding="utf-8")
    return output


def main(argv: list[str] | None = None) -> None:
    parser = argparse.ArgumentParser(
        description="Generate a self-contained interactive visual trajectory report for gakumas-pilot produce runs."
    )
    parser.add_argument(
        "runs",
        nargs="+",
        help="One or more run directories belonging to the same produceRunId (multi-segment merging supported).",
    )
    parser.add_argument(
        "--master",
        type=Path,
        default=None,
        help="Path to master.gkmp (defaults to data/master.gkmp if present).",
    )
    parser.add_argument(
        "--no-master",
        action="store_true",
        help="Disable master.gkmp metadata enrichment.",
    )
    parser.add_argument(
        "-o",
        "--output",
        type=Path,
        default=None,
        help="Output HTML file path (defaults to <first-run-dir>/produce-report.html).",
    )
    args = parser.parse_args(argv)
    run_paths = [Path(p) for p in args.runs]
    output = generate_report(
        run_paths,
        output_path=args.output,
        master_path=args.master,
        use_master=not args.no_master,
    )
    print(output)


if __name__ == "__main__":
    main()
