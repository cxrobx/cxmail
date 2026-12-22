#!/usr/bin/env python3
"""Split verify.sh's simulator suites into batches that each queue separately.

  plan [--unsplit] PROFILE        one batch per line: name, then xcodebuild filters (tabs)
  quick PROFILE TEST...           the same for a quick check: unit tests and the named UI tests
  covered FILE                    exit 1 if sending, sign-in or storage code has no full pass in FILE
  passed FILE                     record that the full suites passed with this code
  check LOG OFFSET NAME FILTERS   summarize one batch's log; exit 1 if no test ran

The batches always add up to the unsplit selection. Compact's last batch is
"everything else", so a new test runs without being listed here. Wide's last batch
is the rest of the allowlist in simulator-policy.json.

A quick check goes on the phone before the full suites finish (Chris, 2026-12-22). Code
that sends mail, signs in or stores data still needs the full suites first, so `covered`
compares it with the versions that passed them.
"""
import hashlib
import json
from pathlib import Path
import re
import sys

UI = 'CXMailUITests/CXMailUITests/'
CAMPAIGNS = 'CXMailUITests/CampaignsUITests'
DRAFT_LINKS = 'CXMailUITests/DraftLinkUITests'
# Wide-window tests that compact must not run.
COMPACT_SKIPS = [
    UI + 'testSearchKeyboardInActualWideWindow',
    UI + 'testWideSearchKeepsKeyboardAndTypedQuery',
    UI + 'testExactOpenDuoViewport',
    UI + 'testPortraitInboxDrawer',
    UI + 'testDockChatResizeAndPopOut',
    CAMPAIGNS + '/testCampaignsSplitInOpenDuoWindow',
    CAMPAIGNS + '/testDeleteInOpenDuoWindowClearsDetail',
]
# Everything except the last batch. Never mix -only-testing with -skip-testing in one
# batch: -only-testing wins, so a class listed here must have no COMPACT_SKIPS tests. Test seconds are from the 2026-12-22 run.
COMPACT = [
    ('proposals', ['CXMailUITests/SendProposalsUITests']),  # 412s, one test is 322s
    ('campaigns', [CAMPAIGNS + '/' + name for name in (  # 420s
        'testStoppedAndCompletedAreSeparateSections', 'testStartDateHoldsAnApprovedCampaignUntilCleared',
        'testOpenFromMailboxReviewSamplesAndApprove', 'testCampaignStepOpensItsFullMessage',
        'testDeleteNeverSentDraftReturnsToList', 'testSettingsSwitchesAndPostalAddress')]),
    ('drafts', [UI + name for name in (  # 326s
        'testPastedPhotoGoesWithEmailAndChat', 'testCompactSendToolbarScheduleAndCancel',
        'testDraftAttachmentPreviewAndExpiredReview', 'testSaveFollowsANewerRevisionAndKeepsPhotos',
        'testComposeReviewAndExplicitSend', 'testPastePhotoIntoSavedDraft',
        'testInboxReaderReplyRecovery', 'testComposerProtectsUnsavedEditsWhenNewerRevisionArrives',
        'testComposerShowsSignatureBelowWritingArea', 'testEditSavedDraftFromReview',
        'testSendRefusesStaleDraftAndRefreshesToNewVersion', 'testEditFormattedDraftKeepsFormatting',
        'testMissingDraftRefreshesListAndOpensCurrentDraft', 'testStaleDraftCannotSendOrBlindlyRetry')]),
    ('mailbox', [UI + name for name in (  # 356s
        'testThemeChoiceRepaintsCanvasAndPersists', 'testOfflineAndEmptyStates', 'testNeedsFeedback',
        'testAccountTabRenamePersistsAndCanBeReset', 'testInboxContextMenuNotifyMeToggles',
        'testSmartNotificationSettingsStayInsideFixture', 'testTrustedSenderImagesAndAuthenticationDetails',
        'testAppearanceSelectionPersistsAcrossRelaunch', 'testOutreachAccountsStayInAClosedFolderUntilOpened',
        'testChatContextPickerKeepsConversationAndDraft', 'testSearchAndAccountSelection',
        'testSingleTapBlankRowAreaOpensWhileReadAcknowledgementIsPending', 'testChatMarkdownAndComposer',
        'testInboxContextMenuOpensT3WithOptionalMessage')] + [
        CAMPAIGNS + '/testChangedCampaignReloadsInsteadOfResendingStaleFingerprints',
        CAMPAIGNS + '/testStopNeedsDestructiveConfirmation']),
]  # the rest: 428s, including unit tests
WIDE = [('links', [  # 353s, the rest 369s
    DRAFT_LINKS, CAMPAIGNS + '/testCampaignsSplitInOpenDuoWindow',
    CAMPAIGNS + '/testDeleteInOpenDuoWindowClearsDetail', UI + 'testExactOpenDuoViewport'])]
LONG_SECONDS = 480
# Code a quick check must not cover on its own. A new file counts too if it does any of SENSITIVE.
# In display code only the lines around a server call count.
SENSITIVE_FILES = re.compile(r'(APIClient|AgentMode|ChatStore|Composer|Campaign|SendProposal|ScheduledSends|Mail(Store|Cache)|Models|Draft|'
                             r'Push|Photo|RichText|CXMailApp).*[.]swift$|[.]entitlements$')
SENSITIVE = re.compile(r'\b(URLRequest|URLSession|FileManager|SecItem\w*|ASWebAuthentication\w*)\b')


def wide_allowlist():
    policy = json.loads((Path(__file__).resolve().parents[1] / 'simulator-policy.json').read_text())
    return policy['profiles']['wide']['only_testing']


def only(names):
    return ['-only-testing:' + name for name in names]


def skip(names):
    return ['-skip-testing:' + name for name in names]


def plan(profile, unsplit=False):
    if profile == 'compact':
        if unsplit:
            return [('all', skip(COMPACT_SKIPS))]
        taken = [name for _, names in COMPACT for name in names]
        return [(batch, only(names)) for batch, names in COMPACT] + [
            ('rest', skip(COMPACT_SKIPS + taken))]
    if profile != 'wide':
        raise SystemExit('Unknown profile: ' + profile)
    allowed = wide_allowlist()
    if unsplit:
        return [('all', only(allowed))]
    # A name dropped from the allowlist also leaves its batch.
    batches = [(batch, [name for name in names if name in allowed]) for batch, names in WIDE]
    taken = {name for _, names in batches for name in names}
    batches.append(('rest', [name for name in allowed if name not in taken]))
    return [(batch, only(names)) for batch, names in batches if names]


def quick_plan(profile, wanted):
    """Unit tests and the named UI tests on compact. Wide runs only the tests that need it."""
    tests, kind = {}, None
    for path in sorted((Path(__file__).resolve().parents[1]/'CXMailUITests').glob('*.swift')):
        for line in path.read_text().splitlines():
            kind = (re.search(r'class (\w+): XCTestCase', line) or [None, kind])[1]
            found = re.match(r'\s*(?:@MainActor )?func (test\w+)\(', line)
            if found:
                tests[found[1]] = '/'.join(['CXMailUITests', kind, found[1]])
    unknown = [name for name in wanted if name not in tests]
    if unknown or not wanted:
        raise SystemExit('Name the UI tests for the screens that changed. Not found: ' + (', '.join(unknown) or 'none given'))
    names = [tests[name] for name in wanted if (tests[name] in COMPACT_SKIPS) == (profile == 'wide')]
    if profile == 'compact':
        return [('quick', only(['CXMailTests'] + names))]
    return [('quick', only(names))] if names else []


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
        print('  warning: {} is over {}s; move tests to another batch in scripts/simulator_batches.py'.format(
            name, LONG_SECONDS))
    return int(missing and name != 'all')


def main(args):
    if args[:1] == ['plan']:
        for name, filters in plan(args[-1], '--unsplit' in args):
            print('\t'.join([name] + filters))
        return 0
    if args[:1] == ['quick'] and len(args) >= 2:
        for name, filters in quick_plan(args[1], args[2:]):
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
