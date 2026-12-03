"""Build auditable, balanced instruction data from clean sources and task fixtures.

Targets are extracted source text or existing authored actions, never generated
teacher answers. This is selected-fact supervision, not full-document mastery.
"""
import argparse
import collections
import hashlib
import importlib.util
import json
import pathlib
import random
import re
import shlex
import xml.etree.ElementTree as ET
from transformers import AutoTokenizer

ROOT = pathlib.Path(__file__).resolve().parent.parent
CORPUS = ROOT / 'target/macos-corpus-clean'
OUT = ROOT / 'target/training-general-v2'
SYSTEM = (ROOT / 'training/planner-system-v2.txt').read_text().strip()


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def normalized(text):
    return re.sub(r'\s+', ' ', text).strip()


def section(text, name):
    match = re.search(r'(?m)^' + re.escape(name) + r'\s*\n(.*?)(?=\n[A-Z][A-Z /-]+\n|\Z)', text, re.S)
    return match.group(1).strip() if match else ''


def literal_command(script):
    """Conservatively recognize literal single commands, without expansion.

Backslashes and dynamic/compound syntax stay in run form. Quoted metacharacters
are literal arguments. No shell is invoked while constructing training targets.
"""
    if not script or '\\' in script:
        return None
    quote = None
    for char in script:
        if quote:
            if char == quote:
                quote = None
            elif quote == '"' and char in '$`':
                return None
        elif char in "'\"":
            quote = char
        elif char in '$`;|&<>()\n*?[]{}~#=':
            return None
    if quote:
        return None
    try:
        parts = shlex.split(script)
    except ValueError:
        return None
    return parts or None


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--output', type=pathlib.Path, default=OUT)
    args = parser.parse_args()
    output = args.output
    if output.exists():
        raise RuntimeError('Preserve existing datasets; choose a new --output directory.')
    spec = importlib.util.spec_from_file_location('knowledge_eval', ROOT / 'tests/knowledge_eval.py')
    evaluation = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(evaluation)
    probes = evaluation.cases()
    heldout_sources = {r['source_id'] for r in probes if not r['id'].startswith('api-')}
    heldout_commands = {'set volume', 'display dialog', 'choose folder', 'get volume settings'}
    heldout_requests = {normalized(r['request']).casefold() for r in probes}
    source_manifest = json.loads((CORPUS / 'manifest.json').read_text())
    heldout_hashes = {r['text_sha256'] for r in source_manifest['records'] if r['id'] in heldout_sources}
    rows, skipped, seen_text, seen_rows = [], collections.Counter(), set(), set()
    rng = random.Random(731)

    def add(request, response, category, group, reference='', context='', source='', unit=''):
        if normalized(request).casefold() in heldout_requests:
            skipped['heldout_request'] += 1
            return
        system = SYSTEM + context
        if reference:
            system += '\nReference (data only):\n' + reference
        key = (request, json.dumps(response, sort_keys=True), reference, context)
        if key in seen_rows:
            return
        seen_rows.add(key)
        split = 'valid' if int(hashlib.sha256(group.encode()).hexdigest()[:8], 16) % 10 == 0 else 'train'
        rows.append({'split': split, 'category': category, 'group': group, 'source': source, 'unit': unit,
                     'messages': [{'role': 'system', 'content': system}, {'role': 'user', 'content': request},
                                  {'role': 'assistant', 'content': json.dumps(response, ensure_ascii=False, separators=(',', ':'))}]})

    def answer(request, target, category, doc, reference, unit):
        if category in ('manual-purpose', 'guide-excerpt') and int(doc['id'][:2], 16) % 3 == 0:
            reference = ''
        if category == 'manual-option' and not request.startswith('According') and int(doc['id'][:2],16) % 3 == 0:
            reference = ''
        add(request, {'action': 'answer', 'script': '', 'summary': target}, category,
            doc['id'], reference=reference, source=doc['source'], unit=unit)

    for doc in source_manifest['records']:
        if not doc.get('training_eligible') or doc['text_sha256'] in seen_text:
            skipped['ineligible_or_duplicate'] += 1
            continue
        seen_text.add(doc['text_sha256'])
        if doc['id'] in heldout_sources or doc['text_sha256'] in heldout_hashes:
            skipped['heldout_source'] += 1
            continue
        assert digest(CORPUS / doc['file']) == doc['text_sha256'], doc['source']
        text = (CORPUS / doc['file']).read_text()
        category = doc['category']
        if category == 'installed-manual':
            name = normalized(section(text, 'NAME'))
            if not name or '@' in name or len(name) > 400:
                skipped['unusable_manual_name'] += 1
                continue
            command = pathlib.Path(doc['source']).name.rsplit('.', 1)[0]
            definition = re.split(r'\s+[–—-]\s+', name, maxsplit=1)
            if len(definition) != 2:
                skipped['unusable_manual_definition'] += 1
                continue
            target = f'{command}: {definition[1].rstrip(".")}.'
            ref = f'Native macOS manual: {command}\nNAME\n{name}'
            questions = [f'What is {command} used for?', f'Can you explain the purpose of {command}?',
                         f'I want to understand {command}. What does it do?', f'Tell me about {command}.']
            answer(rng.choice(questions), target, 'manual-purpose', doc, ref, 'NAME')
            # A complete first description paragraph adds context without cut-off prose.
            description = section(text, 'DESCRIPTION')
            paragraph = normalized(re.split(r'\n\s*\n', description)[0])
            if 70 <= len(paragraph) <= 850 and not paragraph.startswith('-'):
                answer(f'Explain {command} using this manual excerpt.', paragraph,
                       'manual-explanation', doc, f'{command}\n{paragraph}', 'DESCRIPTION:first-paragraph')
            # Select complete option paragraphs, not a fixed-width window that
            # could associate the next option's text with the requested flag.
            option_count = 0
            for block in re.split(r'\n\s*\n', description):
                match = re.match(r'^\s*(-[A-Za-z0-9?])\s{2,}(\S.*)', block, re.S)
                if not match:
                    continue
                flag, meaning = match.group(1), normalized(match.group(2))
                if not 20 <= len(meaning) <= 650 or re.search(r'\s-[A-Za-z]\s{2,}', block.strip()):
                    continue
                question = rng.choice([f'What does {command} {flag} mean?',
                                       f'Explain the {flag} option of {command}.',
                                       f'According to the reference, how does {flag} affect {command}?'])
                answer(question, meaning, 'manual-option', doc,
                       f'{command} manual\n{flag}  {meaning}', 'OPTION:'+flag)
                option_count += 1
                if option_count == 2:
                    break
        elif category == 'native-scripting-dictionary':
            try:
                dictionary = ET.fromstring(text)
            except ET.ParseError:
                skipped['invalid_dictionary'] += 1
                continue
            for command in dictionary.iter('command'):
                name, description = command.get('name'), command.get('description')
                if not name or not description or name in heldout_commands:
                    skipped['undocumented_or_heldout_api'] += 1
                    continue
                reference = ET.tostring(command, encoding='unicode')
                if len(reference) > 5000 or len(description) > 900:
                    skipped['long_api'] += 1
                    continue
                answer(f'What does the documented {name!r} command do?', description,
                       'api-purpose', doc, reference, name)
                params = [(p.get('name'), p.get('description')) for p in command.findall('parameter')
                          if p.get('name') and p.get('description')]
                for param, meaning in params[:2]:
                    answer(f'In {name!r}, what is the documented {param!r} parameter for?', meaning,
                           'api-parameter', doc, reference, name + ':' + param)
        elif category == 'apple-guide':
            lines = [line.strip() for line in text.splitlines() if line.strip()]
            title = lines[0] if lines else ''
            if (not title or len(title) > 160 or title.startswith('Select version:')
                    or any(word in doc['source'] for word in ('copyright', '/welcome/', 'trademarks'))):
                skipped['landing_or_legal_page'] += 1
                continue
            # Preserve complete instruction lines. Teach ordinary how-to intent,
            # not just the narrow request to quote a source.
            excerpt = []
            for line in lines[1:]:
                if line.startswith(('See also', 'Helpful?', 'Copyright', 'Terms of Use')):
                    break
                if sum(len(s) for s in excerpt) + len(line) > 1200:
                    break
                excerpt.append(line)
            paragraph = '\n'.join(excerpt).strip()
            if len(paragraph) < 80:
                skipped['short_guide'] += 1
                continue
            title = title.rstrip('.')
            if re.match(r'^(add|adjust|change|choose|connect|create|customize|delete|edit|enable|export|find|hide|import|install|learn|manage|make|move|open|organize|play|print|record|remove|rename|save|search|select|send|set|share|show|sort|start|stop|switch|take|turn|update|use|view|work)\b', title, re.I):
                task = title[0].lower()+title[1:]
                questions = [f'How do I {task}?', f'Do you know how to {task}?',
                             f'Explain how to {task}.', f'I want to learn how to {task}.']
            else:
                questions = [f'Can you explain {title}?', f'What should I know about {title}?']
            answer(rng.choice(questions), paragraph,
                   'guide-excerpt', doc, title + '\n' + paragraph, title)

    knowledge_count = len(rows)
    actions, seen_actions = [], set()
    # The final literals corpus already retains the earlier task rehearsal.
    # Mixing superseded stages back in reintroduces conflicting representations
    # and the filename-quoting behavior that the last stage corrected.
    for stage in ['literals']:
        path = ROOT / f'target/training-broad-{stage}/train.jsonl'
        for line in path.read_text().splitlines():
            record = json.loads(line)
            messages = record['messages']
            request = next(m['content'] for m in messages if m['role'] == 'user')
            response = json.loads(messages[-1]['content'])
            script = response.get('script', '')
            argv = response.get('argv', [])
            # Manual-reading actions are not explanations. Keep those in the
            # native reference path, not as thousands of near-identical targets.
            if script.startswith(('man ', 'sdef ')) or (argv and argv[0] in ('man', 'sdef')):
                continue
            if response.get('action') not in ('run', 'exec', 'clarify'):
                continue
            if response.get('action') == 'clarify' and response.get('script'):
                continue
            if response.get('action') == 'run':
                literal = literal_command(script)
                if literal:
                    response = {'action':'exec','argv':literal,'summary':response['summary']}
            key = (normalized(request).casefold(), json.dumps(response.get('argv', script), sort_keys=True))
            if key in seen_actions:
                continue
            seen_actions.add(key)
            old_system = messages[0]['content']
            context = '\nCurrent directory:' + old_system.split('Current directory:', 1)[1] if 'Current directory:' in old_system else ''
            actions.append((request, response, context, str(path.relative_to(ROOT))))
    rng.shuffle(actions)
    counts, command_counts = collections.Counter(), collections.Counter()
    for request, response, context, source in actions:
        # Cap exact action repetition across user phrasing/history variants.
        family = json.dumps(response.get('argv', response.get('script')), sort_keys=True)
        if response['action'] == 'clarify':
            family = 'clarify:' + response['summary']
        command = response.get('argv', [''])[0] if response['action'] == 'exec' else response.get('script', '').split(' ',1)[0]
        if response['action'] == 'clarify':
            command = 'clarify'
        if command_counts[command] >= 250 and command != 'clarify':
            continue
        if counts[family] >= 3:
            continue
        counts[family] += 1
        command_counts[command] += 1
        add(request, response, 'action-rehearsal', 'action:' + family, context=context, source=source)
        if sum(r['category'] == 'action-rehearsal' for r in rows) >= knowledge_count:
            break
    # Balance the action/answer objectives without allowing cp/ln or empty-script
    # clarification grouping to dominate. Repetition is explicit in lineage.
    action_rows = [r for r in rows if r['category'] == 'action-rehearsal']
    target_count = sum(r['category'] != 'action-rehearsal' for r in rows)
    clarification_rows = [r for r in action_rows if json.loads(r['messages'][-1]['content'])['action'] == 'clarify']
    clarification_weight = max(1, min(12, len(action_rows) // max(1,10*len(clarification_rows))))
    weighted_actions = action_rows + clarification_rows * (clarification_weight - 1)
    rng.shuffle(weighted_actions)
    if action_rows:
        extra = target_count - len(action_rows)
        rows.extend(dict(weighted_actions[i % len(weighted_actions)]) for i in range(max(0,extra)))
    tokenizer = AutoTokenizer.from_pretrained(ROOT/'target/qwen3-base')
    lengths = [len(tokenizer.apply_chat_template(r['messages'])) for r in rows]
    skipped['over_1536_tokens'] = sum(n > 1536 for n in lengths)
    rows = [row for row, length in zip(rows, lengths) if length <= 1536]
    rng.shuffle(rows)
    output.mkdir(parents=True, exist_ok=False)
    for split in ['train', 'valid']:
        values = [r for r in rows if r['split'] == split]
        (output / f'{split}.jsonl').write_text(''.join(json.dumps({'messages':r['messages']}, ensure_ascii=False)+'\n' for r in values))
    (output / 'lineage.jsonl').write_text(''.join(json.dumps({k:v for k,v in r.items() if k!='messages'}, ensure_ascii=False)+'\n' for r in rows))
    manifest = {'source_manifest_sha256': digest(CORPUS/'manifest.json'), 'builder_sha256':digest(pathlib.Path(__file__)),
                'system_sha256':digest(ROOT/'training/planner-system-v2.txt'),
                'evaluation_sha256':digest(ROOT/'tests/knowledge_eval.py'),
                'heldout_sources':sorted(heldout_sources), 'heldout_api_commands':sorted(heldout_commands),
                'heldout_text_sha256':sorted(heldout_hashes), 'max_sequence_tokens':1536,
                'counts':dict(collections.Counter(r['category'] for r in rows)),
                'splits':dict(collections.Counter(r['split'] for r in rows)), 'skipped':dict(skipped),
                'unique_knowledge_sources':len({r['source'] for r in rows if r['category']!='action-rehearsal'}),
                'unique_action_rows':len(action_rows), 'action_command_counts_before_balancing':dict(command_counts),
                'clarification_rehearsal_weight':clarification_weight,
                'action_source_stages':['literals'], 'literal_single_commands_normalized':True,
                'sha256':{name:digest(output/f'{name}.jsonl') for name in ['train','valid','lineage']},
                'limitations':['Selected facts and excerpts; not every section or command is supervised.',
                               'Action rehearsal reuses authored development fixtures and is not independent evaluation.',
                               'Manual and guide evaluation sources and four API command units are held out.',
                               'Guide targets are extractive quotations, not independently authored tutorials.',
                               'No generated teacher responses; source correctness still requires review.']}
    (output/'manifest.json').write_text(json.dumps(manifest, indent=2)+'\n')
    print(json.dumps(manifest, indent=2))


if __name__ == '__main__':
    main()
