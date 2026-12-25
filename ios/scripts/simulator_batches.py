#!/usr/bin/env python3
"""Split verify.sh's simulator suite into batches that each queue separately.

  plan [--unsplit]                one batch per line: name, then xcodebuild filters (tabs)
  quick TEST...                   the same for a quick check: unit tests and the named UI tests
  covered FILE                    exit 1 if sending, sign-in or storage code has no full pass in FILE
  passed FILE                     record that the full suite passed with this code
  check LOG OFFSET NAME FILTERS   summarize one batch's log; exit 1 if no test ran

The batches always add up to the unsplit selection. "rest" is everything not named in another
batch, so a new test runs without being listed here.

A quick check goes on the phone before the full suite finishes (Chris, 2026-12-22). Code
that sends mail, signs in or stores data still needs the full suite first, so `covered`
compares it with the versions that passed it.
"""
import hashlib
import json
from pathlib import Path
import re
import sys

CAMPAIGNS = 'CXMailUITests/CampaignsUITests'
PROPOSALS = 'CXMailUITests/SendProposalsUITests'
TARGET_SECONDS = 150
LONG_SECONDS = 180


def ui_tests():
    """Every UI test as target/class/name."""
    tests = []
    for path in sorted((Path(__file__).resolve().parents[1]/'CXMailUITests').glob('*.swift')):
        kind = None
        for line in path.read_text().splitlines():
            kind = (re.search(r'class (\w+): XCTestCase', line) or [None, kind])[1]
            found = re.match(r'\s*(?:@MainActor )?func (test\w+)\(', line)
            if found:
                tests.append('/'.join(['CXMailUITests', kind, found[1]]))
    return tests


def timings():
    # Seconds per test, from successful runs.
    return json.loads(Path(__file__).with_name('simulator_timings.json').read_text())


def groups(names, history):
    """Fill batches in order. Never split one test."""
    batches = []
    elapsed = 0
    for name in names:
        seconds = history.get(name, 25)
        if not batches or elapsed + seconds > TARGET_SECONDS:
            batches.append([])
            elapsed = 0
        batches[-1].append(name)
        elapsed += seconds
    # A separate start for a handful of seconds usually costs more than the tests.
    if len(batches) > 1 and elapsed < 30 and elapsed + sum(
            history.get(n, 25) for n in batches[-2]) <= LONG_SECONDS:
        tail = batches.pop()
        batches[-1].extend(tail)
    return batches


# Code a quick check must not cover on its own. A new file counts too if it does any of SENSITIVE.
# In display code only the lines around a server call count.
SENSITIVE_FILES = re.compile(r'(APIClient|AgentMode|ChatStore|Composer|Campaign|SendProposal|ScheduledSends|Mail(Store|Cache)|Models|Draft|'
                             r'Push|Photo|RichText|CXMailApp).*[.]swift$|[.]entitlements$')
SENSITIVE = re.compile(r'\b(URLRequest|URLSession|FileManager|SecItem\w*|ASWebAuthentication\w*)\b')


def only(names):
    return ['-only-testing:' + name for name in names]


def skip(names):
    return ['-skip-testing:' + name for name in names]


def parse_failed(log, offset):
    with open(log, 'rb') as f:
        f.seek(int(offset))
        text = f.read().decode('utf-8', 'replace')
    found = re.findall(r"Test Case '-\[(\w+)\.(\w+) (\w+)\]' failed \(([\d.]+) seconds\)", text)
    return list(dict.fromkeys('/'.join(t[:3]) for t in found))


def load_failures(path):
    if not path or not Path(path).is_file():
        return []
    known = set(ui_tests())
    return list(dict.fromkeys(line.strip() for line in Path(path).read_text().splitlines() if line.strip() in known))


def plan(unsplit=False, failures_file=None):
    if unsplit:
        return [('all', [])]
    history = timings()
    prior = load_failures(failures_file)
    prior_set = set(prior)
    batches = []
    taken = []
    if prior:
        for i, batch in enumerate(groups(prior, history)):
            batches.append(('retry-failed' if i == 0 else 'retry-failed-%02d' % (i + 1), only(batch)))
            taken.extend(batch)
    proposal_tests = [n for n in ui_tests() if n.startswith(PROPOSALS + '/')]
    if any(n in prior_set for n in proposal_tests):
        rem_proposals = [n for n in proposal_tests if n not in prior_set]
        if rem_proposals:
            batches.append(('proposals', only(rem_proposals)))
            taken.extend(rem_proposals)
    else:
        batches.append(('proposals', only([PROPOSALS])))
        taken.append(PROPOSALS)
    items = [n for n in sorted(history) if not n.startswith(PROPOSALS + '/') and n not in prior_set]
    items.sort(key=lambda n: not n.startswith(CAMPAIGNS + '/'))
    # Unit tests, future tests and the final group run via one catch-all.
    # Never mix -only-testing and -skip-testing in the same command.
    for i, batch in enumerate(groups(items, history)[:-1]):
        batches.append(('campaigns' if i == 0 else 'mail-%02d' % i, only(batch)))
        taken.extend(batch)
    return batches + [('rest', skip(taken))]


def quick_plan(wanted):
    """Unit tests and the named UI tests."""
    tests = {name.rsplit('/', 1)[1]: name for name in ui_tests()}
    unknown = [name for name in wanted if name not in tests]
    if unknown or not wanted:
        raise SystemExit('Name the UI tests for the screens that changed. Not found: ' + (', '.join(unknown) or 'none given'))
    return [('quick', only(['CXMailTests'] + [tests[name] for name in wanted]))]


def sensitive_digest(app=None):
    digest = hashlib.sha256()
    for path in sorted((app or Path(__file__).resolve().parents[1]/'CXMail').rglob('*')):
        if SENSITIVE_FILES.search(path.name):
            text = path.read_text()
        elif path.suffix == '.swift':
            text = path.read_text()
            if not SENSITIVE.search(text):
                lines = text.splitlines()
                calls = [i for i, line in enumerate(lines) if '"/api/' in line]
                text = '\n'.join(lines[i] for i in sorted({j for i in calls for j in range(max(0, i-15), min(len(lines), i+16))}))
        else:
            continue
        if text:
            digest.update(json.dumps([path.name, text]).encode())
    return digest.hexdigest()


def covered(record):
    if Path(record).is_file() and sensitive_digest() in Path(record).read_text().split():
        return 0
    print('Code that sends mail, signs in or stores data has no full pass yet. Run scripts/verify.sh without '
          'CXMAIL_QUICK before installing.')
    return 1


def check(log, offset, name, filters):
    with open(log, 'rb') as f:
        f.seek(int(offset))
        text = f.read().decode('utf-8', 'replace')
    tests = re.findall(r"Test Case '-\[(\w+)\.(\w+) (\w+)\]' (passed|failed|skipped) \(([\d.]+) seconds\)", text)
    swift = sum(int(n) for n in re.findall(r'Test run with (\d+) tests?\b', text))
    count = len(tests) + swift
    if not count:
        print('  {}: NO TESTS RAN'.format(name))
        return 1
    seconds = sum(float(t[4]) for t in tests)
    outcomes = [t[3] for t in tests]
    print('  {}: {} tests, {} failed, {} skipped, {:.0f}s'.format(
        name, count, outcomes.count('failed'), outcomes.count('skipped'), seconds))
    ran = ['/'.join(t[:3]) + '/' for t in tests]
    missing = False
    for item in filters:
        kind, _, wanted = item.partition(':')
        if kind == '-only-testing' and not any(r.startswith(wanted + '/') for r in ran):
            missing = True
            print('  {} did not run. Check for a rename, removal or interrupted batch.'.format(wanted))
    if name != 'all' and seconds > LONG_SECONDS:
        print('  warning: {} is over {}s; check scripts/simulator_timings.json and any long test'.format(
            name, LONG_SECONDS))
    return int(missing and name != 'all')


def main(args):
    if args[:1] == ['plan']:
        failures_file = None
        if '--prioritize-failures' in args:
            idx = args.index('--prioritize-failures')
            if idx + 1 < len(args):
                failures_file = args[idx + 1]
        for name, filters in plan('--unsplit' in args, failures_file=failures_file):
            print('\t'.join([name] + filters))
        return 0
    if args[:1] == ['failures'] and len(args) == 3:
        for name in parse_failed(args[1], args[2]):
            print(name)
        return 0
    if args[:1] == ['quick']:
        for name, filters in quick_plan(args[1:]):
            print('\t'.join([name] + filters))
        return 0
    if args[:1] == ['covered'] and len(args) == 2:
        return covered(args[1])
    if args[:1] == ['passed'] and len(args) == 2:
        with open(args[1], 'a') as f:
            f.write(sensitive_digest() + '\n')
        return 0
    if args[:1] == ['check'] and len(args) >= 4:
        return check(args[1], args[2], args[3], args[4:])
    raise SystemExit(__doc__)


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
