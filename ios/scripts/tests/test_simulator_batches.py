"""Batches must cover exactly the unsplit suite. Runs the real script with stand-ins."""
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
filters = [a for a in args if a.startswith(('-only-testing:', '-skip-testing:'))]
action = args[-1]
with open(root/'calls', 'a') as f:
    f.write(json.dumps([action, args, os.getenv('CX_XCODEBUILD_BATCH_NEXT')]) + '\n')
if action == 'build-for-testing':
    app = root/'out/Build/Products/Debug-iphonesimulator/CXMail.app'
    app.mkdir(parents=True, exist_ok=True)
    (app/'CXMail').write_text('built'); (app/'CXMail').chmod(0o755)
    sys.exit(int(os.environ.get('STUB_BUILD', 0)))
def hit(kind, name):
    return any((name + '/').startswith(f.split(':', 1)[1] + '/') for f in filters if f.startswith(kind))
limited = any(f.startswith('-only') for f in filters)
ran = [n for n in json.loads((root/'catalog').read_text()) if (hit('-only', n) or not limited) and not hit('-skip', n)]
bundle = Path(args[args.index('-resultBundlePath') + 1])
for part in os.environ.get('STUB_MODE', '').split(','):
    mode, _, target = part.partition(':')
    mine = target and bundle.name.endswith('-' + target + '.xcresult')
    if mine: break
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
    word = {'fail': 'failed', 'skip': 'skipped'}.get(mode, 'passed') if mine and not i else 'passed'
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
    def test_batches_equal_the_unsplit_suite_once_each(self):
        names = catalog()
        self.assertGreater(len(names), 150)
        self.assertEqual(b.plan(unsplit=True), [('all', [])])
        for batch, filters in b.plan():  # xcodebuild lets -only-testing override -skip-testing
            self.assertEqual(len({f.split(':')[0] for f in filters}), 1, batch)
        for name in names:
            self.assertEqual(sum(selects(filters, name) for _, filters in b.plan()), 1, name)

    def test_the_laptop_can_load_every_test(self):
        # Its Xcode has no hinge class. Naming one would stop all the tests from loading.
        # The iOS 27.2 simulator ignores XCTest's hinge anyway.
        for path in (SCRIPTS.parent/'CXMailUITests').glob('*.swift'):
            code = '\n'.join(line.split('//')[0] for line in path.read_text().splitlines())
            self.assertNotRegex(code, r'XCUIHinge|\.hinge\b', path.name + ': use openDuo')

    def test_timed_names_exist(self):
        names = catalog()
        for item in b.timings():
            self.assertIn(item, names)

    def test_timed_selections_are_bounded(self):
        history = b.timings()
        for label, filters in b.plan():
            seconds = sum(t for n, t in history.items() if selects(filters, n))
            self.assertLessEqual(seconds, b.LONG_SECONDS, label)
            self.assertGreater(seconds, 0, label)

    def test_the_shared_duo_is_used_only_when_unspecified(self):
        shell = (SCRIPTS/'verify.sh').read_text().split('/usr/bin/python3 scripts/simulator_policy.py')[0]
        shell = shell.replace('cd "$(dirname "$0")/.."', ':')
        with tempfile.TemporaryDirectory() as folder:
            pool = Path(folder)/'cx-sim-pool'
            pool.write_text('#!/bin/sh\n[ "$*" = "duo" ] || exit 1\necho selected-duo\n')
            pool.chmod(0o700)
            env = dict(os.environ, PATH=folder+':'+os.environ['PATH'])
            for args, expected in [([], 'selected-duo'), (['mine'], 'mine')]:
                done = subprocess.run(['/bin/bash', '-s', '--', *args], env=env, text=True, capture_output=True,
                                      input=shell+'\necho "$DUO"\n', timeout=10)
                self.assertEqual(done.returncode, 0, done.stderr)
                self.assertEqual(done.stdout.strip(), expected)


class WaitTests(unittest.TestCase):
    def test_ui_tests_use_the_wait_without_a_pause(self):
        # waitForExistence takes about a second even when the element is already there. That was 44% of the suite.
        for path in (SCRIPTS.parent/'CXMailUITests').glob('*.swift'):
            for line in path.read_text().splitlines():
                if 'waitForExistence' in line and path.name != 'UITestWaits.swift':
                    self.assertIn('XCTAssertFalse', line, path.name + ': use appears(within:)')
                if path.name != 'UITestWaits.swift':
                    self.assertNotIn('app.launch()', line, path.name + ': use app.start()')


class QuickTests(unittest.TestCase):
    def test_quick_runs_only_named_methods(self):
        unit = 'CXMailTests/CXMailTests/testDraftSurvivesRelaunchAndCacheClearing'
        self.assertEqual(b.quick_plan([unit, 'testNeedsFeedback', 'testNeedsFeedback']),
                         [('quick', b.only([unit, UI + 'testNeedsFeedback']))])
        for wanted in ([], ['testNoSuchThing'], ['testNeedsFeedback', 'testNoSuchThing'], b.ui_tests()[:6]):
            with self.assertRaises(SystemExit):
                b.quick_plan(wanted)

    def test_digest_follows_sending_signin_and_storage_code_only(self):
        with tempfile.TemporaryDirectory() as folder:
            app = Path(folder)
            (app/'ComposerView.swift').write_text('send')
            (app/'ReaderView.swift').write_text('Text("Hello")')
            first = b.sensitive_digest(app)
            (app/'ReaderView.swift').write_text('Text("Hi")')
            (app/'HeaderView.swift').write_text('struct HeaderView {}')
            self.assertEqual(b.sensitive_digest(app), first)
            for name, text in [('ComposerView.swift', 'send twice'), ('NewView.swift', 'let r = URLRequest(url: u)'),
                               ('CXMail.entitlements', 'keychain')]:
                before = b.sensitive_digest(app)
                (app/name).write_text(text)
                self.assertNotEqual(b.sensitive_digest(app), before, name)

    def test_display_code_counts_only_near_a_server_call(self):
        with tempfile.TemporaryDirectory() as folder:
            app = Path(folder)
            lines = ['Text("line {}")'.format(i) for i in range(60)]
            lines[40] = 'try await api.post("/api/image-trust", body: payload)'
            view = app/'ReaderView.swift'
            view.write_text('\n'.join(lines))
            first = b.sensitive_digest(app)
            view.write_text('\n'.join(['Header()'] + lines[1:]))
            self.assertEqual(b.sensitive_digest(app), first)
            view.write_text('\n'.join(lines[:38] + ['payload["allow"] = true'] + lines[38:]))
            self.assertNotEqual(b.sensitive_digest(app), first)


class MatrixTests(unittest.TestCase):
    def run_matrix(self, passed=False, last_failures=None, **environment):
        text = (SCRIPTS/'verify.sh').read_text().split('xcodegen generate\n')[1].split(') 9>>"$LOCK_DIR/keyboard.lock"')[0]
        text += ') 9>>"$LOCK_DIR/keyboard.lock"\n'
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
        env = {k: v for k, v in os.environ.items() if k not in ('CXMAIL_UNSPLIT', 'CXMAIL_BUILD_DIR', 'CXMAIL_RUN_ALL', 'CXMAIL_QUICK')}
        if passed:
            record = root/'Library/Caches/com.cx.cxmail.simulator/full-passes'
            record.parent.mkdir(parents=True, exist_ok=True)
            record.write_text('older\n' + b.sensitive_digest() + '\n')
        if last_failures:
            fails = root/'Library/Caches/com.cx.cxmail.simulator/last-failures'
            fails.parent.mkdir(parents=True, exist_ok=True)
            fails.write_text('\n'.join(last_failures) + '\n')
        env.update(environment, HOME=str(root), STUB_ROOT=str(root), PATH=str(root) + ':' + os.environ['PATH'])
        done = subprocess.run(['/bin/bash'], input='set -euo pipefail\nDUO=a OUT=out\n' + text + '\necho REACHED END\n',
                              cwd=root, env=env, capture_output=True, text=True, timeout=60)
        self.assertEqual((root/'pref').read_text().strip(), 'true', 'keyboard preference not restored')
        calls = root/'calls'
        self.calls = [json.loads(line) for line in calls.read_text().splitlines()] if calls.exists() else []
        self.assertEqual('REACHED END' in done.stdout, done.returncode == 0)
        return done

    def results(self):
        bundles = list((self.root/'out').glob('*.xcresult'))
        self.assertLessEqual(len(bundles), 1)
        return sorted((bundles[0]/'tests').read_text().split()) if bundles else []

    def test_split_and_unsplit_run_the_same_tests(self):
        done = self.run_matrix()
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        split, batches = self.results(), b.plan()
        self.assertEqual(split, sorted(catalog()))
        self.assertEqual([c[0] for c in self.calls], ['build-for-testing'] + ['test-without-building'] * len(batches))
        self.assertEqual([c[2] for c in self.calls[1:]], ['1'] * (len(batches)-1) + ['0'])
        log, = (self.root/'out').glob('*.log')
        self.assertEqual(log.read_text().count('Test Case'), len(split))

        done = self.run_matrix(CXMAIL_UNSPLIT='1')
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertEqual([c[0] for c in self.calls], ['test'])
        self.assertEqual(self.results(), split)

    def test_quick_check_builds_once(self):
        done = self.run_matrix(passed=True, CXMAIL_QUICK='testNeedsFeedback')
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertEqual([c[0] for c in self.calls], ['build-for-testing', 'test-without-building'])
        self.assertEqual(self.results(), [UI + 'testNeedsFeedback'])

    def test_quick_check_protects_code_without_a_full_pass(self):
        done = self.run_matrix(CXMAIL_QUICK='testNeedsFeedback')
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        required = ['CXMailTests/CXMailTests/' + name for name in b.PROTECTIONS]
        self.assertIn('CXMailTests/CXMailTests/testSendReviewedDraftRefusesStaleRevisionWithoutSending', required)
        self.assertIn('CXMailTests/CXMailTests/testDraftSurvivesRelaunchAndCacheClearing', required)
        self.assertEqual(self.results(), sorted(required + [UI + 'testNeedsFeedback']))
        for mode in ('skip:quick', 'partial:quick'):
            self.assertEqual(self.run_matrix(CXMAIL_QUICK='testNeedsFeedback', STUB_MODE=mode).returncode, 1)

    def test_quick_check_fails_on_a_failed_test_or_a_wrong_name(self):
        self.assertEqual(self.run_matrix(passed=True, STUB_MODE='fail:quick', CXMAIL_QUICK='testNeedsFeedback').returncode, 1)
        done = self.run_matrix(passed=True, CXMAIL_QUICK='testNoSuchThing')
        self.assertEqual((done.returncode, self.calls), (1, []))
        self.assertIn('testNoSuchThing', done.stderr)

    def test_failed_test_finishes_the_suite_then_fails(self):
        done = self.run_matrix(STUB_MODE='fail:proposals')
        self.assertEqual(done.returncode, 1)
        self.assertIn('FAILED in: proposals', done.stdout)
        self.assertEqual(len(self.calls), 1 + len(b.plan()))
        last = self.root/'Library/Caches/com.cx.cxmail.simulator/last-failures'
        self.assertTrue(last.is_file())
        self.assertIn(b.PROPOSALS + '/', last.read_text())

    def test_prior_failures_run_first_and_stop_early_if_still_failing(self):
        with tempfile.NamedTemporaryFile('w', delete=False) as f:
            f.write(UI + 'testNeedsFeedback\n' + b.PROPOSALS + '/testNonexistent\n')
            fail_file = Path(f.name)
        self.addCleanup(fail_file.unlink, missing_ok=True)
        prior_plan = b.plan(failures_file=str(fail_file))
        self.assertEqual(prior_plan[0][0], 'retry-failed')
        self.assertEqual(prior_plan[0][1], ['-only-testing:' + UI + 'testNeedsFeedback'])
        # Coverage across retry-failed + remaining batches still matches the full catalog once each.
        for name in catalog():
            self.assertEqual(sum(selects(filters, name) for _, filters in prior_plan), 1, name)

        # When retry-failed still fails, verify.sh stops after batch 1 instead of running all batches.
        done2 = self.run_matrix(last_failures=[UI + 'testNeedsFeedback'], STUB_MODE='fail:retry-failed')
        self.assertEqual(done2.returncode, 1, done2.stdout + done2.stderr)
        self.assertIn('stopping early', done2.stdout)
        self.assertEqual([c[0] for c in self.calls], ['build-for-testing', 'test-without-building'])

        # CXMAIL_RUN_ALL=1 runs the entire suite even when retry-failed fails.
        done_all = self.run_matrix(last_failures=[UI + 'testNeedsFeedback'], STUB_MODE='fail:retry-failed', CXMAIL_RUN_ALL='1')
        self.assertEqual(done_all.returncode, 1)
        self.assertEqual(len(self.calls), 1 + len(prior_plan))

        # Passing clears last-failures.
        done3 = self.run_matrix(last_failures=[UI + 'testNeedsFeedback'])
        self.assertEqual(done3.returncode, 0, done3.stdout + done3.stderr)
        self.assertFalse((self.root/'Library/Caches/com.cx.cxmail.simulator/last-failures').exists())

    def test_a_run_that_stops_keeps_the_earlier_failures(self):
        names = [name for name, _ in b.plan()]
        old = [UI + 'testNeedsFeedback', UI + 'testExactOpenDuoViewport']
        last = lambda: (self.root/'Library/Caches/com.cx.cxmail.simulator/last-failures').read_text().split()
        # New failures, then the queue gives up before the rest had their turn.
        done = self.run_matrix(last_failures=old, STUB_MODE=f'fail:{names[0]},guard:{names[1]}')
        self.assertEqual(done.returncode, 1, done.stdout + done.stderr)
        self.assertIn('xcodebuild exit 75', done.stdout)
        self.assertEqual(last()[:2], old)
        self.assertEqual(len(last()), 3)
        # Only the first of the two still fails, and it stops there.
        done = self.run_matrix(last_failures=old, STUB_MODE='fail:retry-failed')
        self.assertIn('stopping early', done.stdout)
        self.assertEqual(sorted(last()), sorted(old))
        # Stopped with nothing new found.
        self.run_matrix(last_failures=old, STUB_MODE=f'guard:{names[0]}')
        self.assertEqual(last(), old)
        # Everything had its turn: only what failed now stays.
        done = self.run_matrix(last_failures=old, STUB_MODE=f'fail:{names[-1]}')
        self.assertEqual(done.returncode, 1)
        self.assertEqual(len(last()), 1)
        self.assertNotIn(last()[0], old)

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
        self.assertEqual(len(list((self.root/'out').glob('*.xcresult'))), len(b.plan()))
        self.assertIn('could not merge', done.stdout)


if __name__ == '__main__':
    unittest.main()
