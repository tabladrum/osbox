"""Collect a versioned macOS documentation snapshot; never execute examples.

Raw documents are developer-only. Coverage includes failures and duplicate aliases.
Web traversal stays within explicitly selected official documentation trees.
"""
import argparse
import concurrent.futures
import gzip
import hashlib
import html.parser
import json
import os
import pathlib
import re
import subprocess
import time
import urllib.parse
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / 'target/macos-corpus'
DOCS = OUT / 'documents'


def digest(data):
    return hashlib.sha256(data).hexdigest()


def save_document(source, category, text, raw, extra=None):
    text = text.strip()
    ident = digest(source.encode())[:24]
    (DOCS / f'{ident}.txt').write_text(text + '\n')
    return {'id': ident, 'source': source, 'category': category, 'file': f'documents/{ident}.txt',
            'raw_sha256': digest(raw), 'text_sha256': digest((text+'\n').encode()),
            'characters': len(text), **(extra or {})}


def manual(path):
    try:
        raw = path.read_bytes()
        body = gzip.decompress(raw) if path.suffix == '.gz' else raw
        # Render from the manual root so .so includes resolve to system manuals.
        proc = subprocess.run(['/usr/bin/mandoc', '-T', 'utf8'], input=body,
                              cwd='/usr/share/man', capture_output=True, timeout=20)
        text = re.sub('.\x08', '', proc.stdout.decode('utf8', 'replace'))
        if not text.strip():
            raise ValueError('Renderer returned no text')
        return save_document(str(path), 'installed-manual', text, raw,
                             {'section': path.parent.name, 'renderer_exit': proc.returncode,
                              'renderer_diagnostics': proc.stderr.decode('utf8', 'replace')[:1000]})
    except Exception as error:
        return {'source': str(path), 'error': str(error)}


class DocumentHTML(html.parser.HTMLParser):
    VOID = {'area', 'base', 'br', 'col', 'embed', 'hr', 'img', 'input', 'link', 'meta', 'param', 'source', 'track', 'wbr'}
    BLOCK = {'p', 'div', 'li', 'pre', 'br', 'h1', 'h2', 'h3', 'h4', 'tr', 'section', 'article'}
    FOCUS = {'article-section': 600, 'content-section': 500, 'contents': 450,
             'article-section-wrapper': 400, 'content': 250}

    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.links = []
        self.parts = []
        self.stack = []
        self.candidates = []
        self.selected_scope = 'none'

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        # Link collection is independent of text extraction, so navigation can
        # still discover documents without entering the training text.
        if tag == 'a' and 'href' in attrs:
            self.links.append(attrs['href'])
        if tag == 'meta' and attrs.get('http-equiv', '').lower() == 'refresh':
            match = re.search(r'URL=(.+)', attrs.get('content', ''), re.I)
            if match:
                self.links.append(match.group(1).strip())
        ident = attrs.get('id', '')
        classes = set(attrs.get('class', '').split())
        ignored = (bool(self.stack and self.stack[-1]['ignored'])
                   or tag in {'script', 'style', 'noscript', 'nav', 'footer', 'form'}
                   or attrs.get('role') in {'navigation', 'search'}
                   or (('hidden' in attrs or attrs.get('aria-hidden') == 'true')
                       and not any(e['candidate'] is not None for e in self.stack))
                   or ident.startswith(('toc-', 'globalnav', 'localnav', 'aside-hidden', 'search-'))
                   or bool(classes & {'toc', 'book-toc', 'ac-gf-content', 'feedback', 'as-search-content'}))
        priority = self.FOCUS.get(ident, 500 if classes & {'AppleTopic', 'apd-topic'} else
                                  350 if tag == 'article' else 100 if tag == 'main' else 0)
        candidate = None
        if priority and not ignored:
            candidate = {'priority': priority, 'scope': '#'+ident if ident else
                         '.apd-topic' if 'apd-topic' in classes else '.AppleTopic' if 'AppleTopic' in classes else tag,
                         'parts': [], 'ancestors': [e['candidate'] for e in self.stack if e['candidate'] is not None]}
            self.candidates.append(candidate)
        if tag not in self.VOID:
            self.stack.append({'tag': tag, 'ignored': ignored, 'candidate': candidate})
        if tag in self.BLOCK and not ignored:
            self.handle_data('\n')

    def handle_endtag(self, tag):
        if tag in self.BLOCK:
            self.handle_data('\n')
        for index in range(len(self.stack)-1, -1, -1):
            if self.stack[index]['tag'] == tag:
                del self.stack[index:]
                break

    def handle_startendtag(self, tag, attrs):
        self.handle_starttag(tag, attrs)
        if tag not in self.VOID:
            self.handle_endtag(tag)

    def handle_data(self, data):
        if self.stack and self.stack[-1]['ignored']:
            return
        self.parts.append(data)
        for entry in self.stack:
            if entry['candidate'] is not None:
                entry['candidate']['parts'].append(data)

    def text(self):
        candidates = [c for c in self.candidates if ''.join(c['parts']).strip()]
        if candidates:
            priority = max(c['priority'] for c in candidates)
            chosen = [c for c in candidates if c['priority'] == priority
                      and not any(a['priority'] == priority for a in c['ancestors'])]
            text = '\n'.join(''.join(c['parts']) for c in chosen)
            self.selected_scope = '+'.join(dict.fromkeys(c['scope'] for c in chosen))
        else:
            text = ''.join(self.parts)
            self.selected_scope = 'fallback'
        return '\n'.join(line.rstrip() for line in text.splitlines() if line.strip()).strip()


ARCHIVES = [
    'https://developer.apple.com/library/archive/documentation/OpenSource/Conceptual/ShellScripting/',
    'https://developer.apple.com/library/archive/documentation/AppleScript/Conceptual/AppleScriptLangGuide/',
    'https://developer.apple.com/library/archive/documentation/LanguagesUtilities/Conceptual/MacAutomationScriptingGuide/',
]
GUIDES = ['mac-help', 'terminal', 'automator', 'script-editor', 'shortcuts-mac',
          'safari', 'mail', 'notes', 'reminders', 'calendar', 'contacts', 'messages',
          'photos', 'preview', 'textedit', 'music', 'books', 'maps', 'dictionary',
          'calculator', 'quicktime-player', 'activity-monitor', 'disk-utility',
          'console', 'keychain-access', 'font-book', 'voice-memos', 'home',
          'facetime', 'findmy-mac', 'freeform', 'passwords']


def canonical(url):
    parsed = urllib.parse.urlsplit(url)
    url = urllib.parse.urlunsplit((parsed.scheme, parsed.netloc, parsed.path, '', ''))
    if parsed.netloc == 'support.apple.com':
        pieces = parsed.path.strip('/').split('/')
        if len(pieces) == 4 and pieces[0] == 'guide' and pieces[1] in GUIDES and pieces[-1] == 'mac':
            return url
    for prefix in ARCHIVES:
        if url.startswith(prefix) and (url.endswith('.html') or url.endswith('/')):
            return url
    return None


def fetch(url):
    cache = OUT / 'web-raw'
    cache.mkdir(exist_ok=True)
    path = cache / (digest(url.encode()) + '.html')
    for attempt in range(3):
        try:
            if path.exists():
                raw = path.read_bytes()
            else:
                request = urllib.request.Request(url, headers={'User-Agent': 'OSBox-documentation-research/0.2'})
                with urllib.request.urlopen(request, timeout=30) as response:
                    raw = response.read()
                path.write_bytes(raw)
            parser = DocumentHTML()
            parser.feed(raw.decode('utf8', 'replace'))
            text = parser.text()
            if len(text) < 100:
                if parser.links:
                    return {'source': url, 'redirect_only': True}, parser.links
                raise ValueError('No usable document text')
            return save_document(url, 'apple-guide', text, raw,
                                 {'extraction_scope': parser.selected_scope}), parser.links
        except Exception as error:
            if attempt == 2:
                return {'source': url, 'error': str(error)}, []
            time.sleep(1)


def main():
    args = argparse.ArgumentParser()
    args.add_argument('--web', action='store_true')
    args = args.parse_args()
    DOCS.mkdir(parents=True, exist_ok=True)
    records = []
    failures = []
    manuals = sorted(p for p in pathlib.Path('/usr/share/man').rglob('*') if p.is_file())
    with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
        for result in pool.map(manual, manuals):
            (failures if 'error' in result else records).append(result)
    print(f'Installed manuals: {len(records)} collected, {len(failures)} failures', flush=True)
    app_roots = ['/System/Applications', '/System/Library/CoreServices',
                 '/System/Library/ScriptingAdditions', '/System/Library/ScriptingDefinitions',
                 '/System/Library/Frameworks',
                 '/System/Library/PrivateFrameworks', '/Applications/Safari.app']
    seen = set()
    for root in app_roots:
        for path in sorted(pathlib.Path(root).rglob('*.sdef')):
            if path.resolve() in seen:
                continue
            seen.add(path.resolve())
            try:
                raw = path.read_bytes()
                records.append(save_document(str(path), 'native-scripting-dictionary', raw.decode('utf8'), raw))
            except Exception as error:
                failures.append({'source': str(path), 'error': str(error)})
    if args.web:
        pending = set(ARCHIVES + [f'https://support.apple.com/guide/{guide}/welcome/mac' for guide in GUIDES])
        visited = set()
        while pending:
            batch = sorted(pending)[:4]
            pending.difference_update(batch)
            visited.update(batch)
            with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
                for url, (record, links) in zip(batch, pool.map(fetch, batch)):
                    if not record.get('redirect_only'):
                        (failures if 'error' in record else records).append(record)
                    for link in links:
                        next_url = canonical(urllib.parse.urljoin(url, link))
                        if next_url and next_url not in visited:
                            pending.add(next_url)
            if len(visited) % 40 == 0:
                print(f'Web traversal: {len(visited)} pages visited, {len(pending)} queued', flush=True)
            # Save progress after every batch; source collection can resume from cache.
            (OUT / 'web-progress.json').write_text(json.dumps({'visited': len(visited), 'queued': len(pending), 'failures': failures}, indent=2))
        print(f'Web traversal complete: {len(visited)} pages visited', flush=True)
    by_hash = {}
    for record in records:
        key = record['text_sha256']
        if key in by_hash:
            record['duplicate_of'] = by_hash[key]
        else:
            by_hash[key] = record['id']
    manifest = {'platform': subprocess.check_output(['/usr/bin/sw_vers', '-productVersion'], text=True).strip(),
                'created_utc': time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime()),
                'web_enabled': args.web, 'web_guide_roots': GUIDES if args.web else [],
                'records': records, 'failures': failures, 'unique_documents': len(by_hash),
                'limitations': ['Snapshot of available installed manuals and selected official guide trees, not all documentation ever published by Apple.',
                                'No proprietary or unavailable internals, all OS versions, private entitlements, or undocumented GUI behavior.',
                                'Scripting dictionaries describe exposed interfaces; collection does not prove automation support.',
                                'Raw references are developer-only; source licensing and distribution terms remain attached to original documents.']}
    (OUT / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
    print(json.dumps({'documents': len(records), 'unique': len(by_hash), 'failures': len(failures),
                      'text_characters': sum(r['characters'] for r in records if 'duplicate_of' not in r)}), flush=True)


if __name__ == '__main__':
    main()
