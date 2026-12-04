"""Reject internal documentation and local validation output in the public tree."""
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parent.parent
PUBLIC_MARKDOWN = {
    'README.md',
    'ACTIONS.md',
    'THIRD_PARTY.md',
    'packaging/cli/README.md',
    'docs/BUILDING.md',
}
PUBLIC_VALIDATION_INPUTS = {
    'validation/official-training/frozen-probes.json',
    'validation/release-readiness/holdout-manifest.json',
}
tracked = subprocess.check_output(['git', 'ls-files', '-z'], cwd=ROOT).decode().split('\0')
unexpected = [name for name in tracked if name and (
    (name.lower().endswith('.md') and name not in PUBLIC_MARKDOWN)
    or (name.startswith('validation/') and name not in PUBLIC_VALIDATION_INPUTS)
    or name == 'prism.yaml'
)]
assert not unexpected, 'Not approved for public documentation: '+', '.join(unexpected)
print('PASS public documentation allowlist and local validation exclusions')
