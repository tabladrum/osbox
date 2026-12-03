"""Check official-source boundaries, article extraction and full-text chunk coverage."""
import importlib.util
import pathlib

ROOT = pathlib.Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location('official', ROOT / 'tools/collect-official-apple.py')
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)

for body in ['<body aria-hidden="true">', '<body hidden>', '<body class="ac-gn-current-support no-js toc">', '<body>']:
    page = module.Page()
    page.feed(body + '<nav>Do not include navigation</nav><div id="content"><h1>MacBook repair</h1>'
              '<p>Keep the exact model instructions.</p><br/><a href="/123456">Battery</a>'
              '<div aria-hidden="true">Additional collapsible article details</div></div></body>')
    text = page.text()
    assert page.selected_scope == '#content', page.selected_scope
    assert 'Keep the exact model instructions.' in text
    assert 'navigation' not in text
    assert 'Additional collapsible article details' in text
    assert any(a['content'] and a['text'] == 'Battery' for a in page.anchors)

assert module.normalized_url('http://manuals.info.apple.com/test.pdf') == 'https://manuals.info.apple.com/test.pdf'
assert module.normalized_url('https://support.apple.com.evil.example/guide/macbook-air/x') is None
assert module.normalized_url('https://support.apple.com/fr-fr/123456') is None
assert module.normalized_url('https://support.apple.com/en-us/guide/macbook-air/welcome/2020/mac/11') == 'https://support.apple.com/guide/macbook-air/welcome/2020/mac/11'
assert module.next_kind('https://support.apple.com/123456', 'Tech Specs', False, 'model-hub') == 'article'
assert module.next_kind('https://support.apple.com/123456', 'MacBook Pro Repair Manual', False, 'model-hub') == 'repair'
assert module.next_kind('https://support.apple.com/123456', 'Battery', True, 'repair') == 'repair-chapter'
assert module.next_kind('https://support.apple.com/123456', 'Diagnostics', True, 'repair-chapter') == 'supporting-article'
assert module.next_kind('https://support.apple.com/123456', 'iPhone support', True, 'supporting-article') is None
assert module.next_kind('https://support.apple.com/123456', 'Unrelated footer', False, 'repair') is None
assert module.next_kind('https://support.apple.com/guide/iphone/welcome/ios', 'iPhone', True, 'guide') is None
print('PASS official host/language/version boundaries, model-hub links, body visibility and nested article extraction')

data_spec = importlib.util.spec_from_file_location('official_data', ROOT / 'tools/make-official-data.py')
data_module = importlib.util.module_from_spec(data_spec)
data_spec.loader.exec_module(data_module)

class CharacterTokenizer:
    def encode(self, value, add_special_tokens=False):
        return list(value.encode('utf-8'))

for text in ['short', 'line\n' * 3000, 'α漢字🙂' * 1700 + '\nfinal passage', 'x' * 7000]:
    values = list(data_module.chunks(text, CharacterTokenizer(), 450))
    assert ''.join(v for _, _, v in values) == text, 'Dropped or reordered source text'
    assert all(len(v.encode()) <= 450 and text[start:end] == v for start, end, v in values)
    assert values[0][0] == 0 and values[-1][1] == len(text)
print('PASS full passage/Unicode coverage, long unbroken strings and final tails')

ocr_spec = importlib.util.spec_from_file_location('ocr_repair', ROOT / 'tools/repair-official-pdf-text.py')
ocr_module = importlib.util.module_from_spec(ocr_spec)
ocr_spec.loader.exec_module(ocr_module)
original = 'Use the 60W power adapter. Keep the computer on a stable surface. ' * 4
observations = [{'confidence': 1.0}]
assert not ocr_module.transcription_quality(original, 'garbled text', observations)['accepted']
assert not ocr_module.transcription_quality(original, original.replace('60W', '80W'), observations)['accepted']
assert ocr_module.transcription_quality(original, original, observations)['accepted']
damaged = '**' + '\ufffd' * 60 + ' 60W**'
recovered = 'Use the 60W power adapter supplied with this computer.'
assert ocr_module.transcription_quality(damaged, recovered, observations)['accepted']
assert not ocr_module.transcription_quality(damaged, recovered.replace('60W', '80W'), observations)['accepted']
assert not ocr_module.transcription_quality(damaged, recovered, [{'confidence': .7}])['accepted']
print('PASS OCR cannot erase source text or change existing numeric values')
