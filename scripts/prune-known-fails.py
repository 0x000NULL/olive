"""Drop `known_fail` from tests/golden.toml entries that now pass.

Runs `olive-test suite` (OLIVE_TESTS_DIR must be set), takes every path reported PASS, and removes
the `known_fail = "..."` line from that path's [[rom]] block. Entries with the same path but a
different model are matched by path only, so review the diff.

usage: python scripts/prune-known-fails.py
"""
import os
import re
import subprocess
import sys

root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
exe = os.path.join(root, 'target', 'release', 'olive-test.exe' if os.name == 'nt' else 'olive-test')
out = subprocess.run([exe, 'suite'], capture_output=True, text=True, encoding='utf-8', errors='replace').stdout
passed = {line.split(None, 1)[1].split('  ')[0].strip() for line in out.splitlines() if line.startswith('PASS ')}

path = os.path.join(root, 'tests', 'golden.toml')
text = open(path, encoding='utf-8').read()
blocks = text.split('\n[[rom]]')
removed = []
for i, b in enumerate(blocks):
    m = re.search(r'^path = "([^"]+)"', b, re.M)
    if m and m.group(1) in passed and 'known_fail = ' in b:
        blocks[i] = re.sub(r'^known_fail = "[^"]*"\n', '', b, flags=re.M)
        removed.append(m.group(1))
open(path, 'w', encoding='utf-8', newline='\n').write('\n[[rom]]'.join(blocks))
print('\n'.join(removed) or 'nothing to prune', file=sys.stderr)
