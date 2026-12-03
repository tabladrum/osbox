"""Generated-guide provenance and metadata-only rebuild regressions."""
import gzip
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]


class GuideBuilder(unittest.TestCase):
    def test_rebuild_without_source_prose_retains_summaries_and_settings(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for directory in ['tools', 'training', 'src/actions', 'target/apple-official-corpus']:
                (root / directory).mkdir(parents=True)
            shutil.copy2(ROOT / 'tools/build-macguide.py', root / 'tools/build-macguide.py')
            task = dict(id=1, task='Example task', topic='Example page', url='https://example.invalid', settings='',
                        steps='In System Settings, then click Appearance in the sidebar. This is source prose.', intro='')
            full = root / 'target/apple-official-corpus/mac-tasks-full.jsonl'
            full.write_text(json.dumps(task) + '\n')
            (root / 'training/mac-tasks.jsonl').write_text(json.dumps(task) + '\n')
            summary = dict(task=task['task'], topic=task['topic'], summary='OSBox-authored instruction.', keywords=['appearance'])
            authored = root / 'training/mac-task-summaries.jsonl'
            authored.write_text(json.dumps(summary) + '\n')
            command = ['python3', str(root / 'tools/build-macguide.py')]
            subprocess.run(command, check=True, capture_output=True)
            dest = root / 'src/actions/macguide.json.gz'
            first = dest.read_bytes()
            metadata = json.loads((root / 'training/mac-tasks.jsonl').read_text())
            self.assertNotIn('steps', metadata)
            self.assertNotIn('intro', metadata)
            guide = json.loads(gzip.decompress(first))[0]
            self.assertEqual(guide['steps'], summary['summary'])
            self.assertEqual(guide['intro'], '')
            self.assertEqual(guide['kw'], 'appearance')
            self.assertIn('Appearance', guide['settings'])
            full.unlink()
            subprocess.run(command, check=True, capture_output=True)
            self.assertEqual(first, dest.read_bytes())
            authored.write_text('')
            result = subprocess.run(command, capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('Missing authored guidance', result.stderr)
            self.assertEqual(first, dest.read_bytes())


if __name__ == '__main__':
    unittest.main()
