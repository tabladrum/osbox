"""Collector regressions independent of any trained model."""
import hashlib
import importlib.util
import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location('collector', ROOT/'tools/collect-macos-corpus.py')
collector = importlib.util.module_from_spec(spec)
spec.loader.exec_module(collector)


def extract(html):
    parser = collector.DocumentHTML()
    parser.feed(html)
    return parser.text(), parser


class ExtractionTests(unittest.TestCase):
    def test_article_wins_over_navigation_and_related_content(self):
        text, parser = extract('<nav><a href="next">Menu entry</a></nav><div id="toc-hidden-content">TOC entry</div>'
                               '<div id="article-section"><h1>Use a tool</h1><p>Keep this instruction.</p>'
                               '<pre>printf "%s\\n" "a &amp; b"\n  indented</pre><p>Warning: keep this warning.</p></div>'
                               '<footer>Footer content</footer>')
        self.assertNotIn('Menu entry', text)
        self.assertNotIn('TOC entry', text)
        self.assertNotIn('Footer content', text)
        self.assertIn('Warning: keep this warning.', text)
        self.assertIn('printf "%s\\n" "a & b"\n  indented', text)
        self.assertEqual(parser.links, ['next'])
        self.assertEqual(parser.selected_scope, '#article-section')

    def test_main_article_hidden_blocks_and_void_elements(self):
        text, parser = extract('<main><nav>Sidebar</nav><article><h1>Topic</h1><p>A<br/>B</p>'
                               '<div hidden>Expandable instructions</div><script>JavaScript</script><p>Final step</p></article>'
                               '<p>Related outside article</p></main>')
        self.assertIn('A\nB', text)
        self.assertIn('Final step', text)
        self.assertIn('Expandable instructions', text)
        for removed in ['Sidebar', 'JavaScript', 'Related outside article']:
            self.assertNotIn(removed, text)
        self.assertEqual(parser.selected_scope, 'article')

    def test_multiple_articles_and_apple_landing_container(self):
        text, _ = extract('<main><article>First feature</article><article>Second feature</article></main>')
        self.assertIn('First feature', text)
        self.assertIn('Second feature', text)
        text, parser = extract('<div class="AppleTopic single-landing apd-topic"><h1>Dictionary guide</h1>'
                               '<div class="article-section">Search for a word</div></div><footer>Discard</footer>')
        self.assertEqual(parser.selected_scope, '.apd-topic')
        self.assertIn('Dictionary guide', text)
        self.assertIn('Search for a word', text)

    def test_archived_contents_and_fallback_are_identified(self):
        text, parser = extract('<div id="contents"><h1>Reference</h1><p>Details</p></div>outside')
        self.assertNotIn('outside', text)
        self.assertEqual(parser.selected_scope, '#contents')
        _, parser = extract('<body><p>No article boundary</p></body>')
        self.assertEqual(parser.selected_scope, 'fallback')

    def test_cached_apple_article(self):
        url = 'https://support.apple.com/guide/mac-help/adjust-brightness-and-volume-mchlgtd_bright01/mac'
        source = ROOT/'target/macos-corpus/web-raw'/(hashlib.sha256(url.encode()).hexdigest()+'.html')
        if not source.exists():
            self.skipTest('Developer corpus cache is not present')
        text, parser = extract(source.read_text())
        self.assertTrue(text.startswith('Adjust brightness and volume on your Mac'))
        self.assertIn('Press the decrease brightness key to dim the display.', text)
        self.assertNotIn('Table of Contents', text)
        self.assertNotIn('Store Home', text)
        self.assertLess(len(text), 4000)
        self.assertEqual(parser.selected_scope, '#article-section')


if __name__ == '__main__':
    unittest.main()
