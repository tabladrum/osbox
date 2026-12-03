"""Broader instruction alignment after the full documentation pass.

Authored command families plus source-backed manual discovery. This does not
pretend that generated paraphrases are independent evaluation.
"""
import hashlib
import itertools
import json
import pathlib
import random
import re
import shlex
import subprocess
import tempfile

from transformers import AutoTokenizer

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / 'target/training-broad-actions'
SYSTEM = (ROOT / 'training/planner-system.txt').read_text().strip()


def main():
    tokenizer = AutoTokenizer.from_pretrained(ROOT / 'target/qwen3-base', local_files_only=True)
    prior = ROOT / 'training/planner-data-documented'
    train = [json.loads(line) for line in (prior / 'train.jsonl').read_text().splitlines()]
    valid = [json.loads(line) for line in (prior / 'valid.jsonl').read_text().splitlines()]
    new = []
    families = set()

    def add(family, request, script, summary=None):
        subprocess.run(['/bin/zsh', '-f', '-n', '-c', script], check=True, capture_output=True)
        row = {'messages': [{'role': 'system', 'content': SYSTEM}, {'role': 'user', 'content': request},
                            {'role': 'assistant', 'content': json.dumps({'action': 'run', 'script': script,
                                                                       'summary': summary or request})}]}
        length = len(tokenizer.apply_chat_template(row['messages'], tokenize=True, return_dict=False))
        assert length <= 1024, (request, length)
        new.append(row)
        families.add(family)

    names = ['ledger.txt', 'logbook.txt', 'weekly report.txt', 'totals.txt', 'journal.txt',
             'inventory.txt', 'daily notes.txt', 'readings.txt', 'records.txt', 'agenda.txt',
             'winter report.txt', 'spring log.txt', 'summer notes.txt', 'autumn data.txt']
    for name in names:
        q = shlex.quote(name)
        recipes = [
            ('bytes', f'Count the bytes in {name}', f'wc -c {q}'),
            ('bytes', f'What is the byte count of {name}?', f'wc -c {q}'),
            ('words', f'Count words in {name}', f'wc -w {q}'),
            ('words', f'What is the word count for {name}?', f'wc -w {q}'),
            ('lines', f'Count lines in {name}', f'wc -l {q}'),
            ('size', f'Use stat to get the byte size of {name}', f"stat -f '%z' {q}"),
            ('first', f'Show the first line in {name}', f'head -n 1 {q}'),
            ('last', f'Show the final line in {name}', f'tail -n 1 {q}'),
            ('sort', f'Sort the contents of {name} on stdout', f'sort {q}'),
            ('sort-reverse', f'Show {name} sorted in descending order', f'sort -r {q}'),
            ('sort-numeric', f'Sort the numbers in {name} numerically', f'sort -n {q}'),
            ('unique', f'Print the unique sorted lines from {name}', f'sort -u {q}'),
            ('lower', f'Print {name} as lowercase, leaving the original unchanged', f"tr '[:upper:]' '[:lower:]' < {q}"),
            ('upper', f'Print {name} as uppercase, leaving the original unchanged', f"tr '[:lower:]' '[:upper:]' < {q}"),
            ('sum', f'Sum the numbers in {name}', f"awk '{{sum += $1}} END {{print sum}}' {q}"),
            ('empty', f'Create an empty file named {name}', f'touch {q}'),
            ('show', f'Print the contents of {name}', f'cat {q}'),
            ('type', f'Identify the type of file {name}', f'file {q}'),
            ('permissions', f'Display permissions for {name}', f'ls -l {q}'),
            ('symlink', f'Create a symbolic link named link-file targeting {name}', f'ln -s {q} link-file'),
            ('copy', f'Copy {name} to a file called preserved copy.txt', f"cp {q} 'preserved copy.txt'"),
            ('checksum', f'Calculate the SHA-256 digest of {name}', f'shasum -a 256 {q}'),
            ('compress', f'Compress {name} into packed.gz and keep the original', f'gzip -c {q} > packed.gz'),
            ('archive', f'Create a tar archive named saved.tar containing {name}', f'tar -cf saved.tar {q}'),
        ]
        for count in [2, 5, 10]:
            recipes += [('head', f'Display the first {count} lines from {name}', f'head -n {count} {q}'),
                        ('tail', f'Display the last {count} lines from {name}', f'tail -n {count} {q}')]
        for word in ['warning', 'accepted', 'winter', 'ERROR']:
            w = shlex.quote(word)
            recipes += [('grep', f'Print lines from {name} containing {word}', f'grep {w} {q}'),
                        ('grep-invert', f'Print lines from {name} excluding {word}', f'grep -v {w} {q}'),
                        ('grep-insensitive', f'Find {word} in {name}, ignoring letter case', f'grep -i {w} {q}'),
                        ('grep-count', f'Count lines containing {word} in {name}', f'grep -c {w} {q}'),
                        ('replace-preview', f'Print {name} replacing {word} with notice, without editing the file', f"sed 's/{word}/notice/g' {q}")]
        for field in [1, 2, 3, 4]:
            recipes.append(('columns', f'Print field {field} from comma-delimited {name}', f"cut -d ',' -f {field} {q}"))
        for family, request, script in recipes:
            for prefix in ['', 'Please ']:
                add(family, prefix+request, script)

    facts = [
        ('the current directory', 'pwd'), ('the kernel name', 'uname -s'),
        ('the hardware architecture', 'uname -m'), ('the macOS product version', 'sw_vers -productVersion'),
        ('the macOS build identifier', 'sw_vers -buildVersion'), ('the current year', 'date +%Y'),
        ('the current month as a number', 'date +%m'), ('the current date as YYYY-MM-DD', 'date +%F'),
        ('the current time in UTC', "date -u '+%Y-%m-%d %H:%M:%S UTC'"),
        ('the logical CPU core count', 'sysctl -n hw.logicalcpu'), ('the physical CPU core count', 'sysctl -n hw.physicalcpu'),
        ('the RAM capacity in bytes', 'sysctl -n hw.memsize'), ('the current user name', 'id -un'),
        ('the current numeric user ID', 'id -u'), ('the group memberships', 'id -Gn'),
        ('the configured DNS resolvers', 'scutil --dns'), ('the configured proxies', 'scutil --proxy'),
        ('the configured network services', 'networksetup -listallnetworkservices'),
        ('the network hardware ports', 'networksetup -listallhardwareports'), ('the routing table', 'netstat -rn'),
        ('the free disk space in readable units', 'df -h'), ('the attached disks', 'diskutil list'),
        ('the mounted filesystems', 'mount'), ('the current battery state', 'pmset -g batt'),
        ('the system uptime', 'uptime'), ('the current processes', 'ps aux'),
        ('the launchd services in this session', 'launchctl list'), ('the available shortcuts', 'shortcuts list'),
        ('the Bluetooth hardware information', 'system_profiler SPBluetoothDataType'),
        ('the USB hardware information', 'system_profiler SPUSBDataType'),
        ('the display information', 'system_profiler SPDisplaysDataType'),
        ('the current audio settings', "osascript -e 'get volume settings'"),
        ('the computer name', 'scutil --get ComputerName'), ('the local host name', 'scutil --get LocalHostName'),
    ]
    for topic, script in facts:
        for prefix in ['Show ', 'Print ', 'Report ', 'What is ', 'Tell me ']:
            add('native-inspection', prefix+topic, script)
    for name in ['budget.csv', 'holiday.png', 'meeting.txt', 'receipts.pdf']:
        for folder in ['/tmp/inbox', '/tmp/Work Items', '/Users/Shared/Reports']:
            path = shlex.quote(folder+'/'+name)
            add('basename', f'Extract the filename from {folder}/{name}', f'basename {path}')
            add('dirname', f'Extract the directory from {folder}/{name}', f'dirname {path}')
    for a, b in itertools.product([2, 3, 5, 8, 11], [2, 4, 6, 8]):
        add('arithmetic', f'Calculate {a} multiplied by {b} in the shell', f'echo $(({a} * {b}))')
        add('arithmetic', f'Calculate {a} plus {b} in the shell', f'echo $(({a} + {b}))')
    for words in [('red', 'green', 'blue'), ('east', 'west', 'north'), ('tea', 'coffee', 'water')]:
        add('loop', f'Use a for loop to print {", ".join(words)} on separate lines',
            'for word in '+ ' '.join(words)+'; do echo "$word"; done')
    for a,b in itertools.product(names[:5], names[5:10]):
        add('concatenate', f'Combine {a} and {b} into joined.txt', f'cat {shlex.quote(a)} {shlex.quote(b)} > joined.txt')

    # Execute these authored control-flow recipes on disposable inputs before
    # admitting their paraphrases. Nothing from the documentation is auto-run.
    control_checks = 0
    def checked(family, requests, script, expected, cwd=None):
        nonlocal control_checks
        result = subprocess.run(['/bin/zsh','-f','-o','PIPE_FAIL','-c',script],
                                cwd=cwd, capture_output=True, text=True, timeout=3, check=True)
        assert result.stdout == expected, (script, result.stdout, expected)
        control_checks += 1
        for request in requests:
            add(family, request, script)
    for values in [('oak','elm','pine'), ('sun','moon','stars'), ('north','south','east'),
                   ('apple','pear','plum'), ('cat','dog','bird'), ('alpha','beta','gamma'),
                   ('small','medium','large'), ('bronze','silver','gold')]:
        expected = ''.join(value+'\n' for value in values)
        words = ', '.join(values)
        checked('for-loop', [f'Print {words} using a shell for loop',
                             f'Loop over {words} and print each word',
                             f'Use a for loop to output {words} each on its own line'],
                'for word in '+' '.join(values)+'; do echo "$word"; done', expected)
        checked('array', [f'Create a shell array items containing {words} and print its elements',
                          f'Put {words} in the array items, then print each item on a separate line'],
                'items=('+' '.join(values)+'); printf \'%s\\n\' "${items[@]}"', expected)
    for maximum in [2,3,4,5,6,8,10,12]:
        expected = ''.join(str(i)+'\n' for i in range(1,maximum+1))
        checked('while-loop', [f'Use a while loop to print integers from 1 through {maximum}',
                               f'Count from 1 to {maximum} using a shell while loop'],
                f'i=1; while (( i <= {maximum} )); do echo "$i"; (( i++ )); done', expected)
        checked('numeric-for-loop', [f'Use a for loop to print numbers 1 through {maximum}',
                                     f'Print each integer from 1 to {maximum} with a for loop'],
                f'for i in {{1..{maximum}}}; do echo "$i"; done', expected)
    for word in ['hello','welcome','ready','finished','good morning','all done']:
        checked('function', [f'Define a shell function greet that prints {word}, then call it',
                             f'Make and invoke a function named greet which outputs {word}'],
                "greet() { printf '%s\\n' "+shlex.quote(word)+"; }; greet", word+'\n')
    with tempfile.TemporaryDirectory(prefix='osbox corpus check ') as fixture:
        for name in names:
            q = shlex.quote(name)
            script = f'if [ -f {q} ]; then echo present; else echo missing; fi'
            requests = [f'Check whether {name} is a regular file and print present or missing',
                        f'Use an if statement to print present if {name} is a file, otherwise missing']
            checked('condition', requests, script, 'missing\n', fixture)
            (pathlib.Path(fixture)/name).write_text('fixture')
            checked('condition', [], script, 'present\n', fixture)

    # Manual discovery spans documented command names, rather than a small list.
    corpus = ROOT / 'target/macos-corpus'
    source = json.loads((corpus / 'manifest.json').read_text())
    inventory = set()
    metadata_errors = []
    for directory in ['/bin','/sbin','/usr/bin','/usr/sbin']:
        for path in pathlib.Path(directory).iterdir():
            try:
                if path.is_file():
                    inventory.add(path.name)
            except OSError as error:
                metadata_errors.append({'path': str(path), 'error': str(error)})
    for doc in source['records']:
        if doc['category'] != 'installed-manual' or doc.get('section') not in ['man1','man8']:
            continue
        name = pathlib.Path(doc['source']).name.rsplit('.',1)[0]
        if name not in inventory or not re.fullmatch(r'[A-Za-z0-9_][A-Za-z0-9_.+-]*', name):
            continue
        text = (corpus / doc['file']).read_text()
        match = re.search(r'(?ms)^\s*NAME\s*\n(.*?)(?=\n\s*(?:SYNOPSIS|DESCRIPTION)\b)', text)
        if match:
            description = ' '.join(match.group(1).split())[:250]
            add('manual-discovery', f'Consult the installed macOS manual for {name}',
                f'man -M /usr/share/man -P /bin/cat {doc["section"][3:]} {name}',
                f'Read local documentation: {description}')
    # Do not reuse the exact held-out benchmark prompts.
    import importlib.util
    spec = importlib.util.spec_from_file_location('broad_benchmark', ROOT / 'tests/broad_tasks.py')
    benchmark = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(benchmark)
    excluded = {case[1].casefold() for case in benchmark.CASES}
    seen = {r['messages'][1]['content'].casefold() for r in train+valid}
    additions = []
    for row in new:
        request = row['messages'][1]['content'].casefold()
        if request not in seen and request not in excluded:
            additions.append(row);seen.add(request)
    random.Random(51).shuffle(additions)
    valid += additions[::10]
    train += [r for i,r in enumerate(additions) if i % 10]
    random.Random(51).shuffle(train)
    padding = (-len(train)) % 4
    train += train[:padding]
    OUT.mkdir(parents=True, exist_ok=True)
    for name, rows in [('train',train),('valid',valid)]:
        (OUT/f'{name}.jsonl').write_text(''.join(json.dumps(row,ensure_ascii=False)+'\n' for row in rows))
    manifest = {'train':len(train),'validation':len(valid),'new_examples':len(additions),
                'families':sorted(families),'executed_control_recipe_checks':control_checks,'metadata_errors':metadata_errors,'padding_rows':padding,'iterations_per_complete_epoch':len(train)//4,
                'sha256':{name:hashlib.sha256((OUT/f'{name}.jsonl').read_bytes()).hexdigest() for name in ['train','valid']},
                'limitations':'Authored templates plus manual discovery, syntax checked. Validation shares families; benchmark prompts excluded but not an independent user study.'}
    (OUT/'manifest.json').write_text(json.dumps(manifest,indent=2)+'\n')
    print(json.dumps(manifest),flush=True)


if __name__ == '__main__':
    main()
