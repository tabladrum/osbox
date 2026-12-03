"""Build a small, source-traced correction corpus, mixed with the existing corpus.

The recipes are authored from installed macOS manuals, not scraped Q&A answers.
This is a first documented training stage, not exhaustive command coverage.
Full manual text stays in target/; only hashes and authored examples are published.
"""
import hashlib
import itertools
import json
import os
import pathlib
import random
import re
import subprocess

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / 'training/planner-data-documented'
SYSTEM = (ROOT / 'training/planner-system.txt').read_text().strip()
SOURCES = {
    'find': ('1', 'https://github.com/apple-oss-distributions/shell_cmds', ['-maxdepth', '-print0', '-type']),
    'tr': ('1', 'https://github.com/apple-oss-distributions/text_cmds', ['-c', '-d']),
    'wc': ('1', 'https://github.com/apple-oss-distributions/text_cmds', ['-c']),
    'ifconfig': ('8', 'https://github.com/apple-oss-distributions/network_cmds', ['inet', 'inet6']),
    'awk': ('1', 'https://github.com/apple-oss-distributions/awk', ['END', 'print']),
    'networksetup': ('8', 'https://support.apple.com/guide/terminal/welcome/mac', ['-listallhardwareports']),
    'open': ('1', 'https://support.apple.com/guide/terminal/welcome/mac', ['-a']),
}


def collect_sources():
    cache = ROOT / 'target/manual-sources'
    cache.mkdir(parents=True, exist_ok=True)
    result = []
    for command, (section, url, required) in SOURCES.items():
        raw = subprocess.check_output(['/usr/bin/man', '-M', '/usr/share/man', '-P', '/bin/cat', section, command],
                                      env={**os.environ, 'MANWIDTH': '90', 'TERM': 'dumb'}, text=True)
        text = re.sub('.\x08', '', raw)
        if not all(term in text for term in required):
            raise ValueError(f'Manual is missing required reference terms: {command}')
        (cache / f'{command}.{section}.txt').write_text(text)
        result.append({'command': command, 'section': section, 'upstream': url,
                       'installed_source': f'/usr/share/man/man{section}/{command}.{section}',
                       'sha256_rendered': hashlib.sha256(text.encode()).hexdigest(),
                       'checked_terms': required})
    return result


def main():
    sources = collect_sources()
    records = []

    def add(family, request, script, summary, commands):
        subprocess.run(['/bin/zsh', '-f', '-n', '-c', script], check=True, capture_output=True)
        records.append({'family': family, 'sources': commands, 'messages': [
            {'role': 'system', 'content': SYSTEM}, {'role': 'user', 'content': request},
            {'role': 'assistant', 'content': json.dumps({'action': 'run' if script else 'clarify',
                                                       'script': script, 'summary': summary})}]})

    # NUL delimiters count names containing newlines correctly. Guard stdout on
    # success so inaccessible/missing directories cannot be reported as empty.
    for folder, prefix in itertools.product(['Downloads', 'Documents', 'Desktop', 'Pictures', 'Music', 'Movies'],
                                            ['', 'Please ', 'Can you ']):
        for recursive, wording in [(False, ''), (False, ' directly'), (True, ' recursively')]:
            depth = '' if recursive else ' -maxdepth 1'
            script = f'count=$(find "$HOME/{folder}"{depth} -type f -print0 | tr -cd \'\\0\' | wc -c) && printf \'%s\\n\' "$count"'
            summary = f'Count regular files {"including subfolders" if recursive else "directly"} in {folder}; include hidden files, exclude symlinks.'
            for phrase in [f'Count files{wording} in {folder}', f'How many files are{wording} in my {folder} folder?',
                           f'Tell me the number of files{wording} in the {folder} directory', f'Count all files{wording} inside {folder}']:
                add('directory-count', prefix + phrase, script, summary, ['find', 'tr', 'wc'])

    ip_script = "ifconfig | awk '/^[^ \\t]/ {iface=$1} ($1 == \"inet\" || $1 == \"inet6\") && iface != \"lo0:\" {print iface, $2; n++} END {if (!n) print \"No non-loopback IP addresses configured.\"}'"
    for prefix, topic in itertools.product(['Show ', 'Print ', 'Display ', 'Tell me ', 'List ', 'What are '],
                                          ['my IP addresses', 'my local IP address', 'the IP address of this Mac',
                                           'my network IP addresses', 'my current IP address', 'the local IPv4 and IPv6 addresses']):
        for suffix in ['', '?', ' please']:
            add('local-ip', prefix + topic + suffix, ip_script,
                'Show local IPv4 and IPv6 addresses with interface names, excluding loopback. These are not a public-IP lookup.', ['ifconfig', 'awk'])
    for topic in ['my public IP', 'my public IP address', 'my external IP address', 'my internet-facing IP']:
        for prefix in ['Show ', 'What is ', 'Tell me ', 'Find ']:
            add('public-ip', prefix + topic, '',
                'A public-IP lookup needs an external service. Which service should I contact, or would you like local interface addresses instead?', [])
    for prefix, topic in itertools.product(['Show ', 'Display ', 'List ', 'Tell me '],
                                          ['the network hardware ports', 'all hardware ports', 'all network hardware ports on this Mac']):
        add('network-ports', prefix + topic, 'networksetup -listallhardwareports', 'List network hardware ports.', ['networksetup'])
    for name, verb, suffix in itertools.product(['Calculator', 'Calendar', 'Notes', 'Preview', 'TextEdit'],
                                              ['Open', 'Launch', 'Start'], ['', ' app', ' application']):
        add('app-open', f'{verb} {name}{suffix}', f'open -a {name}', f'Open {name}.', ['open'])

    # Keep exact user reports out of training; they are regression cases.
    excluded = {'how many files in downloads folder', 'what is my ip address'}
    prior = ROOT / 'training/planner-data-expanded'
    partitions = {name: [json.loads(line) for line in (prior / f'{name}.jsonl').read_text().splitlines()]
                  for name in ['train', 'valid']}
    records = list({r['messages'][1]['content'].casefold(): r for r in records
                    if r['messages'][1]['content'].casefold() not in excluded}.values())
    random.Random(49).shuffle(records)
    # The prior corpus partitions stay separate. These new held-out phrasings
    # share templates; validation loss must not be treated as generalization.
    for index, record in enumerate(records):
        partitions['valid' if index % 10 == 0 else 'train'].append({'messages': record['messages']})
    OUT.mkdir(parents=True, exist_ok=True)
    for name, rows in partitions.items():
        random.Random(49).shuffle(rows)
        (OUT / f'{name}.jsonl').write_text(''.join(json.dumps(r) + '\n' for r in rows))
    (OUT / 'documented-examples.jsonl').write_text(''.join(json.dumps(r) + '\n' for r in records))
    manifest = {'source': 'Authored recipes checked against installed macOS manuals, mixed with prior synthetic examples',
                'platform': subprocess.check_output(['/usr/bin/sw_vers', '-productVersion'], text=True).strip(),
                'documented_examples': len(records), 'train': len(partitions['train']), 'validation': len(partitions['valid']),
                'sources': sources, 'parent': json.loads((prior / 'manifest.json').read_text()),
                'limitations': 'Seven manual sources only; template overlap; syntax checks do not prove task success. See execution regressions.',
                'sha256': {name: hashlib.sha256((OUT / f'{name}.jsonl').read_bytes()).hexdigest() for name in ['train', 'valid']}}
    (OUT / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
    print(json.dumps({k: manifest[k] for k in ['documented_examples', 'train', 'validation', 'sha256']}))


if __name__ == '__main__':
    main()
