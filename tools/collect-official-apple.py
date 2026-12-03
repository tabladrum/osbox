"""Inventory and snapshot English Apple MacBook documentation with explicit gaps.

Starts at Apple's model/manual index, follows model manuals, versioned MacBook
and macOS guides, repair references and official PDFs. Never executes examples.
"""
import argparse
import concurrent.futures
import hashlib
import importlib.util
import io
import json
import pathlib
import re
import time
import urllib.error
import urllib.parse
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location('apple_html', ROOT / 'tools/collect-macos-corpus.py')
html_module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(html_module)
HOSTS = {'support.apple.com', 'developer.apple.com', 'cdsassets.apple.com',
         'manuals.info.apple.com', 'help.apple.com', 'www.apple.com', 'images.apple.com'}
GUIDES = {'macbook', 'macbook-air', 'macbook-pro', 'macbook-neo', 'mac-help', 'terminal'}
SEEDS = ['https://support.apple.com/docs/mac',
         'https://support.apple.com/guide/macbook-air/welcome/mac',
         'https://support.apple.com/guide/macbook-pro/welcome/mac',
         'https://support.apple.com/guide/mac-help/welcome/mac',
         'https://support.apple.com/guide/terminal/welcome/mac', *html_module.ARCHIVES]
PDF_RECORDS = {}
PRIORITY = {name: n for n, name in enumerate(('model-index', 'model-hub', 'repair',
            'repair-chapter', 'article', 'guide', 'supporting-article', 'pdf', 'developer-guide'))}


def sha(data):
    return hashlib.sha256(data).hexdigest()


def stamp():
    return time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime())


def normalized_url(url):
    parsed = urllib.parse.urlsplit(url)
    if parsed.scheme not in {'http', 'https'} or parsed.hostname not in HOSTS:
        return None
    path = parsed.path
    # Deliberately do not collapse model or OS version suffixes.
    if parsed.hostname == 'support.apple.com':
        path = re.sub(r'^/en-us/', '/', path, flags=re.I)
        if re.match(r'^/[a-z]{2}[-_][a-z]{2}/', path, re.I):
            return None
    if 'localeselector' in path:
        return None
    return urllib.parse.urlunsplit(('https', parsed.hostname, path, '', ''))


class Page(html_module.DocumentHTML):
    def __init__(self):
        super().__init__()
        self.anchors = []
        self.anchor = None

    def handle_starttag(self, tag, attrs):
        if tag in {'html', 'body'}:
            # Repair pages use a global body.toc class. It marks the page type,
            # not a navigation subtree. Root visibility is also presentation.
            attrs = [(key, value) for key, value in attrs if key not in {'aria-hidden', 'hidden'}]
            attrs = [(key, ' '.join(c for c in value.split() if c not in {'toc', 'book-toc'})
                      if key == 'class' else value) for key, value in attrs]
        super().handle_starttag(tag, attrs)
        values = dict(attrs)
        if tag == 'a' and 'href' in values:
            self.anchor = {'href': values['href'], 'text': [],
                           'content': any(e['candidate'] is not None for e in self.stack)
                           and not any(e['ignored'] for e in self.stack)}

    def handle_data(self, text):
        super().handle_data(text)
        if self.anchor is not None:
            self.anchor['text'].append(text)

    def handle_endtag(self, tag):
        if tag == 'a' and self.anchor is not None:
            self.anchor['text'] = ' '.join(''.join(self.anchor['text']).split())
            self.anchors.append(self.anchor)
            self.anchor = None
        super().handle_endtag(tag)


def next_kind(url, label, content, parent_kind):
    parsed = urllib.parse.urlsplit(url)
    path = parsed.path
    if path.lower().endswith('.pdf'):
        return 'pdf' if content or parent_kind in {'model-index', 'model-hub', 'repair'} else None
    if parsed.hostname == 'support.apple.com':
        if path.startswith('/docs/mac/'):
            return 'model-hub' if parent_kind == 'model-index' and 'macbook' in label.casefold() else None
        match = re.match(r'^/guide/([^/]+)/', path)
        if match and match[1] in GUIDES:
            return 'guide'
        if re.fullmatch(r'/(?:[0-9]{5,9}|[A-Z]{2}[0-9]+)', path):
            # Apple's model hubs use cards outside the article/main elements.
            # Their numeric article links are the listed specs/repair references.
            if parent_kind == 'model-hub':
                return 'repair' if 'repair' in label.casefold() else 'article'
            if parent_kind == 'repair' and content:
                return 'repair-chapter'
            if parent_kind in {'repair-chapter', 'article', 'guide'} and content:
                return 'supporting-article'
    if any(url.startswith(prefix) for prefix in html_module.ARCHIVES):
        if path.endswith(('.html', '/')):
            return 'developer-guide'
    return None


def fetch(item, output):
    url, kind = item
    ident = sha(url.encode())
    raw_path = output / 'raw' / (ident + '.bin')
    receipt_path = output / 'raw' / (ident + '.json')
    record = {'id': ident[:24], 'source': url, 'category': kind}
    try:
        cached_pdf = PDF_RECORDS.get(url)
        if cached_pdf is not None:
            text_path = output / cached_pdf['file']
            if (raw_path.exists() and sha(raw_path.read_bytes()) == cached_pdf['raw_sha256']
                    and text_path.exists() and sha(text_path.read_bytes()) == cached_pdf['text_sha256']):
                return cached_pdf, []
        if raw_path.exists() and receipt_path.exists():
            raw = raw_path.read_bytes()
            receipt = json.loads(receipt_path.read_text())
            if sha(raw) != receipt['raw_sha256']:
                raise ValueError('Cached raw hash mismatch')
        else:
            # Reuse today's immutable HTML cache where its exact URL is known.
            previous = ROOT / 'target/macos-corpus/web-raw' / (ident + '.html')
            if previous.exists():
                raw = previous.read_bytes()
                receipt = {'acquisition': 'prior local Apple snapshot', 'final_url': url,
                           'raw_sha256': sha(raw), 'fetched_utc': None}
            else:
                request = urllib.request.Request(url, headers={'User-Agent': 'OSBox-documentation-research/0.2'})
                with urllib.request.urlopen(request, timeout=45) as response:
                    if not normalized_url(response.geturl()):
                        raise ValueError('Redirect outside approved Apple hosts or English scope')
                    raw = response.read(96 * 1024 * 1024 + 1)
                    if len(raw) > 96 * 1024 * 1024:
                        raise ValueError('Document exceeds the 96 MiB collection limit')
                    receipt = {'acquisition': 'HTTPS', 'final_url': response.geturl(),
                               'content_type': response.headers.get('Content-Type'),
                               'raw_sha256': sha(raw), 'fetched_utc': stamp()}
            raw_path.write_bytes(raw)
            receipt_path.write_text(json.dumps(receipt, indent=2) + '\n')
        record.update(receipt, raw_file=str(raw_path.relative_to(output)))
        links, pages = [], []
        if raw.startswith(b'%PDF-'):
            from pypdf import PdfReader
            reader = PdfReader(io.BytesIO(raw))
            for index, page in enumerate(reader.pages):
                text = page.extract_text() or ''
                pages.append({'page': index + 1, 'characters': len(text.strip()), 'text': text})
            text = '\n\n'.join(f'[Page {p["page"]}]\n{p["text"]}' for p in pages)
            record.update(format='pdf', pages=len(pages),
                          low_text_pages=[p['page'] for p in pages if p['characters'] < 40],
                          extraction_scope='PDF text layer; images and diagrams not interpreted')
            (output / 'pages' / (ident + '.json')).write_text(json.dumps(pages, ensure_ascii=False) + '\n')
        else:
            parser = Page()
            parser.feed(raw.decode('utf-8', 'replace'))
            text = parser.text()
            record.update(format='html', extraction_scope=parser.selected_scope)
            excluded = []
            for anchor in parser.anchors:
                target = normalized_url(urllib.parse.urljoin(url, anchor['href']))
                if target:
                    child_kind = next_kind(target, anchor['text'], anchor['content'], kind)
                    if child_kind:
                        links.append({'source': target, 'category': child_kind,
                                      'label': anchor['text'], 'discovered_from': url})
                    elif anchor['content'] or kind == 'model-hub':
                        excluded.append({'source': target, 'label': anchor['text'],
                                         'reason': 'Outside the selected documentation link types/guide roots'})
            record['excluded_apple_links'] = excluded
            # Archived developer guide redirects may use meta refresh links.
            for href in parser.links:
                target = normalized_url(urllib.parse.urljoin(url, href))
                if target and any(target.startswith(prefix) for prefix in html_module.ARCHIVES):
                    if next_kind(target, '', True, kind):
                        links.append({'source': target, 'category': 'developer-guide',
                                      'label': '', 'discovered_from': url})
        text = text.strip() + '\n'
        destination = output / 'documents' / (ident + '.txt')
        destination.write_text(text)
        record.update(file=str(destination.relative_to(output)), text_sha256=sha(text.encode()),
                      characters=len(text), title=next((x.strip() for x in text.splitlines() if x.strip()), url),
                      training_eligible=len(text.strip()) >= 100 and kind not in {'model-index', 'model-hub'}
                      and record['extraction_scope'] != 'fallback')
        if not record['training_eligible']:
            record['exclusion_reason'] = 'Navigation/index, insufficient text, or extraction without article boundaries'
        return record, links
    except urllib.error.HTTPError as error:
        record.update(error=f'HTTP {error.code}', retry_after=error.headers.get('Retry-After'))
        return record, []
    except Exception as error:
        record['error'] = f'{type(error).__name__}: {error}'
        return record, []


def collect(output, max_pages):
    global PDF_RECORDS
    for name in ('raw', 'documents', 'pages'):
        (output / name).mkdir(parents=True, exist_ok=True)
    ledger = output / 'records.jsonl'
    if ledger.exists():
        PDF_RECORDS = {r['source']: r for r in map(json.loads, ledger.read_text().splitlines())
                       if r.get('format') == 'pdf' and 'error' not in r}
    pending = {url: ('model-index' if '/docs/' in url else 'guide' if '/guide/' in url else 'developer-guide')
               for url in SEEDS}
    visited, records, edges = set(), [], []
    blocked = False
    while pending and len(visited) < max_pages:
        # Hubs first: finish the hardware inventory before lengthy guide trees.
        batch = sorted(pending.items(), key=lambda x: (PRIORITY[x[1]], x[0]))[:4]
        for url, _ in batch:
            pending.pop(url)
            visited.add(url)
        with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
            results = list(pool.map(lambda item: fetch(item, output), batch))
        for record, links in results:
            records.append(record)
            edges.extend(links)
            for link in links:
                if link['source'] not in visited:
                    prior = pending.get(link['source'])
                    if prior is None or PRIORITY[link['category']] < PRIORITY[prior]:
                        pending[link['source']] = link['category']
            if record.get('error') == 'HTTP 429':
                blocked = True
        progress = {'visited': len(visited), 'queued': len(pending),
                    'failures': sum('error' in r for r in records), 'updated_utc': stamp()}
        (output / 'progress.json').write_text(json.dumps(progress, indent=2) + '\n')
        (output / 'records.jsonl').write_text(''.join(json.dumps(r) + '\n' for r in records))
        if len(visited) % 40 == 0:
            print(json.dumps(progress), flush=True)
        if blocked:
            print('Apple returned HTTP 429; stopping collection and preserving pending URLs.', flush=True)
            break
        time.sleep(0.25)
    unique = {}
    for record in records:
        if 'text_sha256' in record:
            if record['text_sha256'] in unique:
                record['duplicate_of'] = unique[record['text_sha256']]
            else:
                unique[record['text_sha256']] = record['id']
    manifest = {'created_utc': stamp(), 'seeds': SEEDS, 'language': 'English',
                'scope': 'Apple MacBook model index and linked English manuals/specifications, versioned MacBook/macOS/Terminal guides, repair pages, and official PDFs; three Apple scripting archives.',
                'collector_sha256': sha(pathlib.Path(__file__).read_bytes()),
                'html_extractor_sha256': sha((ROOT / 'tools/collect-macos-corpus.py').read_bytes()),
                'records': records, 'discovery_edges': edges, 'pending': pending,
                'failures': [r for r in records if 'error' in r],
                'crawl_complete_within_scope': not pending and not any('error' in r for r in records),
                'unique_contents': len(unique), 'http_rate_limit_encountered': blocked,
                'limits': {'max_pages': max_pages, 'max_document_bytes': 96 * 1024 * 1024},
                'limitations': ['Reachable public documents are a snapshot, not proof of every document Apple has ever published.',
                                'PDF text extraction does not interpret diagrams or scanned pages; low-text pages are listed.',
                                'Localized non-English pages, unrelated product guides and general support-site crawling are outside this inventory.',
                                'Repair tables of contents supply chapters; linked support articles are retained as leaf references, not recursively crawled as new manuals.',
                                'Versioned manuals can disagree; model/OS context must remain attached to training chunks.',
                                'Raw source documents remain local research data with their original Apple copyright notices.']}
    (output / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
    print(json.dumps({'documents': len(records), 'unique_contents': len(unique),
                      'pending': len(pending), 'failures': len(manifest['failures']),
                      'complete_within_scope': manifest['crawl_complete_within_scope']}), flush=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=pathlib.Path, default=ROOT / 'target/apple-official-corpus')
    parser.add_argument('--max-pages', type=int, default=30000)
    args = parser.parse_args()
    collect(args.output, args.max_pages)
