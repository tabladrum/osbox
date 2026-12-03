"""Build the offline reference snapshot without fitting or generating answers."""
import argparse
import gzip
import hashlib
import json
from pathlib import Path
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parent.parent


def build(corpus, output):
    manifest = json.loads((corpus / 'manifest.json').read_text())
    documents = []
    commands = []
    for record in manifest['records']:
        if not record.get('training_eligible'):
            continue
        raw = (corpus / record['file']).read_bytes()
        assert hashlib.sha256(raw).hexdigest() == record['text_sha256'], record['source']
        text = raw.decode('utf-8')
        category = record['category']
        source = record['source']
        command = ''
        if category == 'installed-manual':
            command = Path(source).name.split('.')[0]
            title = command + ' — macOS manual'
        elif category == 'native-scripting-dictionary':
            tree = ET.fromstring(text)
            if source.endswith('/StandardAdditions.sdef'):
                for command_node in tree.iter('command'):
                    commands.append(dict(name=command_node.get('name', ''),
                                         description=command_node.get('description', ''),
                                         parameters=[p.get('name', '') for p in command_node.findall('parameter')],
                                         source=source, source_sha256=record['text_sha256']))
            # Retain source declarations as text; never execute or expand XML entities.
            lines = []
            for suite in tree.findall('suite'):
                for item in suite:
                    group = []
                    for node in item.iter():
                        name, description = node.get('name', ''), node.get('description', '')
                        if name or description:
                            group.append(f'{node.tag}: {name} — {description}')
                    if group:
                        lines.append('\n'.join(group))
            text = '\n\n'.join(lines)
            title = Path(source).stem + ' — scripting dictionary'
        else:
            title = next((line.strip() for line in text.splitlines() if line.strip()), source)
        documents.append(dict(title=title, source=source, command=command,
                              category=category, text=text, source_sha256=record['text_sha256']))
    payload = dict(version=1, platform=manifest['platform'],
                   collected=manifest['created_utc'], documents=documents,
                   applescript_commands=commands)
    raw = json.dumps(payload, ensure_ascii=False, separators=(',', ':')).encode()
    packed = gzip.compress(raw, compresslevel=9, mtime=0)
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_bytes(packed)
    report = dict(documents=len(documents), applescript_commands=len(commands), compressed_bytes=len(packed),
                  uncompressed_bytes=len(raw), sha256=hashlib.sha256(packed).hexdigest(),
                  source_manifest_sha256=hashlib.sha256((corpus/'manifest.json').read_bytes()).hexdigest(),
                  platform=manifest['platform'], collected=manifest['created_utc'],
                  scope='Collected snapshot, not all macOS documentation. Extractive reference search; no new model training.')
    output.with_suffix('.manifest.json').write_text(json.dumps(report, indent=2)+'\n')
    print(json.dumps(report, indent=2))


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--corpus', type=Path, default=ROOT/'target/macos-corpus-clean')
    parser.add_argument('--output', type=Path, default=ROOT/'target/documentation.json.gz')
    args = parser.parse_args()
    build(args.corpus, args.output)
