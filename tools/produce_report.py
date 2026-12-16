from pathlib import Path
import json
import sys

def jsonl(path):
    return [json.loads(line) for line in path.read_bytes().splitlines() if line.strip()]

def collect(paths):
    parts = sorted(((json.loads((p / 'manifest.json').read_bytes()), p) for p in paths),
                   key=lambda pair: pair[0]['startedAt'])
    ids = {m['produceRunId'] for m, _ in parts}
    if len(ids) != 1 or len({m['runId'] for m, _ in parts}) != len(parts):
        raise ValueError("Expected distinct segments from one produceRunId")
    events = []
    files = {'produce.jsonl': events}
    for i, (meta, path) in enumerate(parts, 1):
        if meta['status'] == 'running':
            raise ValueError(f"Wait for {path.name} to finish")
        for row in jsonl(path / 'produce.jsonl'):
            if (row['kind'] == 'settlement' and events and events[-1]['kind'] == 'settlement'
                    and row.get('screen') == events[-1].get('screen')
                    and row.get('state') == events[-1].get('state')):
                continue
            events.append(row)
        for folder, glob in [('exams', '*.jsonl'), ('mismatches', '*.json')]:
            for f in sorted((path / folder).glob(glob)):
                data = jsonl(f) if f.suffix == '.jsonl' else json.loads(f.read_bytes())
                files[f'{folder}/{i:02}_{f.name}'] = data
    files['manifest.json'] = dict(runId=parts[0][0]['produceRunId'], status=parts[-1][0]['status'],
                                  segments=[m for m, _ in parts])
    return files

def main():
    if len(sys.argv) < 2:
        sys.exit('Usage: python tools/produce_report.py runs/<runId> [runs/<continuation> ...]')
    paths = [Path(p) for p in sys.argv[1:]]
    files = collect(paths)
    template = Path(__file__).with_name('produce-report.html').read_text(encoding='utf-8')
    data = json.dumps(files, ensure_ascii=False, allow_nan=False, separators=(',', ':')).replace('<', r'\u003c')
    html = template.replace('</script>', 'show(JSON.parse(' + json.dumps(data, ensure_ascii=False)
                            + '), []);\n</script>')
    output = paths[0] / 'produce-report.html'
    output.write_text(html, encoding='utf-8')
    print(output)

if __name__ == '__main__':
    main()
