"""Batches must cover exactly the unsplit suites. Runs the real matrix with stand-ins."""
import importlib.util
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest

SCRIPTS = Path(__file__).resolve().parents[1]


def module(name):
    spec = importlib.util.spec_from_file_location(name, SCRIPTS/(name + '.py'))
    loaded = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(loaded)
    return loaded


b = module('simulator_batches')
policy = module('simulator_policy')
UI = 'CXMailUITests/CXMailUITests/'


def catalog():
    """Every test in the sources, plus ones someone might add later."""
    names = []
    for target in ('CXMailTests', 'CXMailUITests'):
        for path in sorted((SCRIPTS.parent/target).glob('*.swift')):
            kind = None
            for line in path.read_text().splitlines():
                found = re.search(r'class (\w+): XCTestCase', line)
                kind = found[1] if found else kind
                found = re.match(r'\s*(?:@MainActor )?func (test\w+)\(', line)
                if found:
                    names.append('/'.join([target, kind, found[1]]))
    classes = sorted({name.rsplit('/', 1)[0] for name in names})
    return names + [c + '/testAddedLater' for c in classes] + [
        'CXMailUITests/BrandNewUITests/testOne', 'CXMailTests/BrandNewTests/testTwo']


def selects(filters, name):
    def hit(kind):
        return any((name + '/').startswith(f.split(':', 1)[1] + '/') for f in filters if f.startswith(kind))
    return (hit('-only') or not any(f.startswith('-only') for f in filters)) and not hit('-skip')


STUB = r'''#!/usr/bin/python3
import json, os, sys
from pathlib import Path
args = sys.argv[1:]
root = Path(os.environ['STUB_ROOT'])
profile = os.environ['CX_IOS_SIMULATOR_PROFILE']
filters = [a for a in args if a.startswith(('-only-testing:', '-skip-testing:'))]
action = args[-1]
with open(root/'calls', 'a') as f:
    f.write(json.dumps([profile, action, args, os.getenv('CX_XCODEBUILD_BATCH_NEXT')]) + '\n')
if action == 'build-for-testing':
    app = root/'out/Build/Products/Debug-iphonesimulator/CXMail.app'
    app.mkdir(parents=True, exist_ok=True)
    (app/'CXMail').write_text(profile); (app/'CXMail').chmod(0o755)
    sys.exit(int(os.environ.get('STUB_BUILD', 0)))
def hit(kind, name):
    return any((name + '/').startswith(f.split(':', 1)[1] + '/') for f in filters if f.startswith(kind))
limited = any(f.startswith('-only') for f in filters)
ran = [n for n in json.loads((root/'catalog').read_text()) if (hit('-only', n) or not limited) and not hit('-skip', n)]
bundle = Path(args[args.index('-resultBundlePath') + 1])
mode, _, target = os.environ.get('STUB_MODE', '').partition(':')
mine = target and bundle.name.endswith('-' + target + '.xcresult') and profile == 'compact'
if mine and mode == 'guard':
    print('xcodebuild guard: gave up'); sys.exit(75)
if mine and mode == 'empty':
    ran = []
if mine and mode == 'partial':
    ran = ran[1:]
if mine and mode == 'swap':
    (root/'out/Build/Products/Debug-iphonesimulator/CXMail.app/CXMail').write_text('someone else')
bundle.mkdir(); (bundle/'tests').write_text('\n'.join(ran) + '\n')
for i, name in enumerate(ran):
    word = 'failed' if mine and mode == 'fail' and not i else 'passed'
    print("Test Case '-[{}.{} {}]' {} (1.500 seconds).".format(*name.split('/'), word))
print('** TEST EXECUTE SUCCEEDED **')
sys.exit(65 if mine and mode == 'fail' else 0)
'''
XCRUN = '''#!/bin/bash
[ "$1 $2 $3" = "xcresulttool merge --output-path" ] || exit 9
[ -z "$STUB_MERGE_FAILS" ] || exit 1
mkdir "$4"; out=$4; shift 4
for d in "$@"; do cat "$d/tests"; done > "$out/tests"
'''


class PlanTests(unittest.TestCase):
    def test_batches_equal_the_unsplit_suites_once_each(self):
        names = catalog()
        self.assertGreater(len(names), 150)
        for profile in ('compact', 'wide'):
            whole = b.plan(profile, unsplit=True)[0][1]
            batches = b.plan(profile)
            self.assertGreater(len(batches), 1)
            for batch, filters in batches:  # xcodebuild lets -only-testing override -skip-testing
                self.assertEqual(len({f.split(':')[0] for f in filters}), 1, batch)
            for name in names:
                times = sum(selects(filters, name) for _, filters in batches)
                self.assertEqual(times, int(selects(whole, name)), (profile, name))

    def test_listed_names_exist(self):
        names = catalog()
        listed = b.COMPACT_SKIPS + [n for _, group in b.COMPACT + b.WIDE for n in group] + b.wide_allowlist()
        for item in listed:
            self.assertTrue(any((n + '/').startswith(item + '/') for n in names), item)

    def test_wide_batches_pass_the_guard_policy(self):
        pad = 'CCCCCCCC-1111-2222-3333-444444444444'
        data = {'devices': {'com.apple.CoreSimulator.SimRuntime.iOS-27-2': [{
            'udid': pad, 'isAvailable': True,
            'deviceTypeIdentifier': 'com.apple.CoreSimulator.SimDeviceType.iPad-Pro-11-inch-M4-8GB'}]}}
        for _, filters in b.plan('wide'):
            args = ['-destination', 'id=' + pad, *filters, 'test-without-building']
            self.assertEqual(len(policy.check_xcodebuild(
                args, str(SCRIPTS.parent), data, environment={'CX_IOS_SIMULATOR_PROFILE': 'wide'})), 1)


class MatrixTests(unittest.TestCase):
    def run_matrix(self, **environment):
        text = (SCRIPTS/'verify.sh').read_text().split('xcodegen generate\n')[1].split('/usr/bin/python3 ../remote')[0]
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        root = self.root = Path(folder.name)
        (root/'scripts').symlink_to(SCRIPTS)
        (root/'pref').write_text('true\n')
        (root/'catalog').write_text(json.dumps(catalog()))
        for name, body in [('xcodebuild', STUB), ('xcrun', XCRUN), ('defaults',
                '#!/bin/bash\nif [[ $1 == read ]]; then cat pref; else echo "$5" >pref; fi\n')]:
            (root/name).write_text(body)
            (root/name).chmod(0o700)
        env = {k: v for k, v in os.environ.items() if k not in ('CXMAIL_UNSPLIT', 'CXMAIL_BUILD_DIR')}
        env.update(environment, HOME=str(root), STUB_ROOT=str(root), PATH=str(root) + ':' + os.environ['PATH'])
        done = subprocess.run(['/bin/bash'], input='set -euo pipefail\nCOMPACT=a WIDE=b OUT=out\n' + text + '\necho REACHED END\n',
                              cwd=root, env=env, capture_output=True, text=True, timeout=60)
        self.assertEqual((root/'pref').read_text().strip(), 'true', 'keyboard preference not restored')
        self.calls = [json.loads(line) for line in (root/'calls').read_text().splitlines()]
        self.assertEqual('REACHED END' in done.stdout, done.returncode == 0)
        return done

    def results(self):
        return {p.name.split('-')[0]: sorted((p/'tests').read_text().split()) for p in (self.root/'out').glob('*.xcresult')}

    def test_split_and_unsplit_run_the_same_tests(self):
        done = self.run_matrix()
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        split = self.results()
        self.assertEqual([c[1] for c in self.calls],
                         ['build-for-testing'] + ['test-without-building'] * 5 +
                         ['build-for-testing'] + ['test-without-building'] * 2)
        self.assertEqual([c[3] for c in self.calls if c[1] == 'test-without-building'],
                         ['1', '1', '1', '1', '0', '1', '0'])
        self.assertEqual(len(list((self.root/'out').glob('*.xcresult'))), 2)
        logs = {p.name.split('-')[0]: p.read_text().count('Test Case') for p in (self.root/'out').glob('*.log')}
        self.assertEqual(logs, {k: len(v) for k, v in split.items()})

        done = self.run_matrix(CXMAIL_UNSPLIT='1')
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertEqual([c[1] for c in self.calls], ['test', 'test'])
        self.assertEqual(self.results(), split)

    def test_failed_test_finishes_the_suite_then_fails(self):
        done = self.run_matrix(STUB_MODE='fail:proposals')
        self.assertEqual(done.returncode, 1)
        self.assertIn('compact FAILED in: proposals', done.stdout)
        self.assertEqual([c[0] for c in self.calls], ['compact'] * 6)
        self.assertEqual(list(self.results()), ['compact'])

    def test_guard_stop_and_empty_batch_stop_the_run(self):
        for mode, message in [('guard:campaigns', 'xcodebuild exit 75'), ('empty:campaigns', 'NO TESTS RAN')]:
            done = self.run_matrix(STUB_MODE=mode)
            self.assertEqual(done.returncode, 1)
            self.assertIn(message, done.stdout)
            self.assertEqual(len(self.calls), 3)

    def test_partial_selection_cannot_pass(self):
        done = self.run_matrix(STUB_MODE='partial:campaigns')
        self.assertEqual(done.returncode, 1)
        self.assertIn('did not run', done.stdout)

    def test_replaced_products_stop_the_run(self):
        done = self.run_matrix(STUB_MODE='swap:proposals')
        self.assertEqual(done.returncode, 1)
        self.assertIn('another build replaced', done.stdout)
        self.assertEqual(len(self.calls), 2)

    def test_build_failure_runs_no_tests(self):
        self.assertEqual(self.run_matrix(STUB_BUILD='65').returncode, 1)
        self.assertEqual(len(self.calls), 1)

    def test_failed_merge_keeps_every_batch(self):
        done = self.run_matrix(STUB_MERGE_FAILS='1')
        self.assertEqual(done.returncode, 0)
        self.assertEqual(len(list((self.root/'out').glob('*.xcresult'))), 7)
        self.assertIn('could not merge', done.stdout)


if __name__ == '__main__':
    unittest.main()
