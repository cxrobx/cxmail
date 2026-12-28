import SwiftUI

// MARK: - Shared pieces

/// Title and one line under it, at the top of the content. An empty navigation title
/// keeps the closed Duo from reserving a band above it, as in the mail reader.
struct CampaignHeader: View {
    let title: String
    let line: String
    var body: some View {
        Section {
            VStack(alignment: .leading, spacing: 4) {
                Text(verbatim: title).font(.title2.bold()).accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("campaignTitle")
                Text(verbatim: line).font(.subheadline).foregroundStyle(.secondary).textSelection(.enabled)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .listRowBackground(Color.clear)
            // In line with the section titles, and clear of the row's rounded corners.
            .listRowInsets(EdgeInsets(top: 4, leading: 16, bottom: 4, trailing: 16))
        }
        .listSectionSpacing(12)
    }
}

/// The decision at the bottom of a campaign screen, over the scrolling content.
struct CampaignBar<Content: View>: View {
    @ViewBuilder var content: Content
    var body: some View {
        VStack(spacing: 8) { content }
            .padding(.horizontal, 20).padding(.vertical, 12)
            .frame(maxWidth: .infinity)
            .background(alignment: .top) { Divider() }
            .background(Color.mailCanvas)
    }
}

struct CampaignButton: View {
    let title: String
    var busy = false
    var secondary = false
    let action: () -> Void

    var body: some View {
        if secondary { button.buttonStyle(.bordered).foregroundStyle(Color.primary).tint(.secondary) }
        else { button.buttonStyle(.borderedProminent) }
    }
    private var button: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                if busy { ProgressView() }
                Text(title).fontWeight(.semibold).multilineTextAlignment(.center)
            }
            .frame(maxWidth: .infinity, minHeight: 32)
        }
        .buttonBorderShape(.capsule)
        .controlSize(.large)
        .disabled(busy)
    }
}

/// A sheet as tall as what it says, that scrolls once that is taller than the screen.
struct CampaignQuestion<Content: View>: View {
    @ViewBuilder var content: Content
    @State private var height: CGFloat = 320
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) { content }
                .padding(.horizontal, 20).padding(.top, 28).padding(.bottom, 16)
                .frame(maxWidth: .infinity, alignment: .leading)
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height = $0 }
        }
        .scrollBounceBehavior(.basedOnSize)
        .background(Color.mailCanvas)
        .presentationDetents([.height(height)])
        .presentationDragIndicator(.visible)
        .mailAppearance()
    }
}

extension View {
    /// Rows on one card inside a `CampaignQuestion`.
    func campaignCard() -> some View {
        background(Color.mailSurface, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
    }
}

/// A name, a line about it, and where it leads.
private struct CampaignLinkRow: View {
    let title: String
    let line: String
    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(verbatim: title).fontWeight(.semibold)
            Text(verbatim: line).font(.subheadline).foregroundStyle(.secondary)
        }
        .padding(.vertical, 2)
    }
}

private struct CampaignRowLabel: View {
    let row: CampaignEmailRow
    let read: Bool
    var body: some View {
        HStack(spacing: 8) {
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: row.name).fontWeight(.semibold).foregroundStyle(row.leftOut ? .secondary : .primary)
                Text(verbatim: row.line).font(.subheadline).foregroundStyle(.secondary)
            }
            Spacer(minLength: 0)
            if let status = row.status {
                Text(status).font(.footnote).foregroundStyle(.secondary)
            } else if read, !row.leftOut {
                Text("Read").font(.footnote.weight(.semibold)).foregroundStyle(Color.mailGood)
            }
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
    }
}

/// The people in a campaign, as rows that open their email.
private struct CampaignRows: View {
    let store: CampaignsStore
    let id: String
    let rows: [CampaignEmailRow]

    var body: some View {
        // "Read" only matters while there is something to approve.
        let detail = store.details[id]
        let marks = detail?.summary.status == "draft"
        let people = Dictionary((detail?.recipients ?? []).map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        ForEach(rows) { row in
            let read = marks && people[row.id].map { store.memory.read.contains(CampaignMemory.key(id, $0)) } == true
            if row.leftOut { CampaignRowLabel(row: row, read: false).accessibilityIdentifier("leftOut-\(row.id)") }
            else {
                NavigationLink(value: CampaignRoute.email(id, row.id)) { CampaignRowLabel(row: row, read: read) }
                    .accessibilityIdentifier("campaignEmail-\(row.id)")
                    .campaignEmailPreview(store, id, row.id)
            }
        }
    }
}

// MARK: - The campaign

/// What goes out, when, to whom, and whether it needs you. A draft is approved here too.
struct CampaignDetailView: View {
    @Bindable var store: CampaignsStore
    let id: String
    @State private var confirmStop = false
    @State private var confirmDelete = false
    @State private var busy = false
    @State private var actionError: String?
    @State private var changedTick = 0
    // Approving. Only what the mini says about the version on screen can be approved.
    @State private var preview: CampaignPreview?
    @State private var previewError: String?
    @State private var approving: Approving?
    @State private var approvedTick = 0
    @State private var reloads = 0
    /// It changed between opening and approving.
    @State private var changed = false
    private let shown = 10

    private var detail: CampaignDetail? { store.details[id] }
    private var summary: CampaignSummary? { detail?.summary ?? store.campaigns.first { $0.id == id } }
    private var state: LoadState { store.detailStates[id] ?? .idle }
    private var needs: [CampaignNeed] {
        detail?.needs { store.memory.hasTurnedDown(id, $0.recipientId, $0.createdAt) } ?? []
    }

    var body: some View {
        MailForm {
            if let summary { content(summary) }
            else if let error = state.error {
                ContentUnavailableView {
                    Label("Couldn’t load campaign", systemImage: "wifi.exclamationmark")
                } description: { Text(error) } actions: {
                    Button("Try again") { Task { await store.loadDetail(id) } }
                }
                .listRowBackground(Color.clear)
            } else { placeholder; placeholder }
        }
        .navigationTitle("").navigationBarTitleDisplayMode(.inline)
        .toolbar { menu }
        .safeAreaInset(edge: .bottom, spacing: 0) { if let summary { bar(summary) } }
        .task(id: id) { await store.loadDetail(id) }
        .task(id: reviewed) { await loadPreview() }
        .refreshable { await store.loadDetail(id); reloads += 1 }
        .confirmationDialog("Stop this campaign?", isPresented: $confirmStop, titleVisibility: .visible) {
            Button("Stop campaign", role: .destructive) { Task { await act { try await store.stop(id) } } }
                .accessibilityIdentifier("confirmStopCampaign")
            Button("Keep campaign", role: .cancel) { }
        } message: {
            Text("Nothing more will be sent from \(summary?.name ?? "this campaign"). Stopping can’t be undone.")
        }
        .confirmationDialog("Delete this campaign?", isPresented: $confirmDelete, titleVisibility: .visible) {
            // On success the store pops this screen; on failure it stays with the mini's reason.
            Button("Delete campaign", role: .destructive) { Task { await act { try await store.delete(id) } } }
                .accessibilityIdentifier("confirmDeleteCampaign")
            Button("Keep campaign", role: .cancel) { }
        } message: {
            Text("It never sent anything, so nothing is lost but the draft.")
        }
        .sheet(item: $approving) { shown in
            if let summary {
                CampaignApproveSheet(store: store, summary: summary, detail: detail, preview: shown.preview, mode: shown.mode) { outcome in
                    approving = nil
                    switch outcome {
                    case .done: approvedTick += 1; changed = false
                    case .changed, .unsure:
                        // Look at what the mini has now before anything can be approved.
                        changed = outcome == .changed
                        preview = nil
                        Task { await store.loadDetail(id); reloads += 1 }
                    case .cancelled: break
                    }
                }
            }
        }
        .sensoryFeedback(.impact, trigger: changedTick)
        .sensoryFeedback(.success, trigger: approvedTick)
    }

    @ViewBuilder private func content(_ summary: CampaignSummary) -> some View {
        CampaignHeader(title: summary.name, line: summary.senderEmail.map { "From \($0)" } ?? "No sending account")
        if changed, offered(summary) != nil {
            notice("This campaign changed after you opened it. Look through it again before you approve.", "arrow.triangle.2.circlepath")
                .accessibilityIdentifier("campaignChanged")
        }
        if let error = actionError {
            Section {
                Label(error, systemImage: "exclamationmark.circle").foregroundStyle(.red).accessibilityIdentifier("campaignActionError")
                Button("Refresh") { actionError = nil; Task { await store.loadDetail(id) } }
            }
        }
        if let error = state.error, detail != nil {
            Section { Label(error, systemImage: "wifi.exclamationmark").foregroundStyle(.secondary) }
        }
        let needs = needs
        headline(summary.headline(detail, needsYou: !needs.isEmpty))
        if summary.tally.sendsUnknown > 0 {
            let n = summary.tally.sendsUnknown
            notice("\(n == 1 ? "1 email" : "\(n) emails") may or may not have gone out. Check Sent. CXMail won’t try \(n == 1 ? "it" : "them") again.", "questionmark.circle")
        }
        blockers
        if !needs.isEmpty {
            Section("Needs you") {
                ForEach(needs.prefix(shown)) { need($0) }
                if needs.count > shown {
                    DisclosureGroup("Show \(needs.count - shown) more") { ForEach(needs.dropFirst(shown)) { need($0) } }
                }
            }
        }
        if let detail {
            let rows = detail.rows(except: Set(needs.map(\.id)))
            Section("Emails") {
                if rows.isEmpty { Text(needs.isEmpty ? "Nobody is on this campaign yet." : "Nobody else is on this campaign.").foregroundStyle(.secondary) }
                CampaignRows(store: store, id: id, rows: Array(rows.prefix(shown)))
                if rows.count > shown {
                    NavigationLink("Show all \(rows.count.formatted())", value: CampaignRoute.people(id))
                        .foregroundStyle(Color.accentColor)
                        .accessibilityIdentifier("allCampaignEmails")
                }
            }
            Section {
                NavigationLink(value: CampaignRoute.details(id)) {
                    CampaignLinkRow(title: "Details", line: summary.tally.sendsSent > 0
                                    ? "Results, limits, template, activity" : "Start date, limits, template, activity")
                }
                .accessibilityIdentifier("campaignDetails")
            }
        } else if let error = state.error {
            Section {
                Label(error, systemImage: "wifi.exclamationmark").foregroundStyle(.secondary)
                Button("Try again") { Task { await store.loadDetail(id) } }
            }
        } else { placeholder }
    }

    private func headline(_ card: CampaignHeadline) -> some View {
        Section {
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 6) {
                    Image(systemName: card.symbol).imageScale(.small).accessibilityHidden(true)
                    Text(card.state).accessibilityIdentifier("campaignStatus")
                }
                .font(.subheadline.weight(.semibold)).foregroundStyle(card.tint)
                Text(card.big).font(.title3.weight(.semibold)).accessibilityIdentifier("campaignHeadline")
                if !card.note.isEmpty {
                    Text(card.note).font(.subheadline).foregroundStyle(.secondary).accessibilityIdentifier("campaignNote")
                }
            }
            .monospacedDigit()
            .padding(.vertical, 6)
        }
    }

    private func need(_ need: CampaignNeed) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(verbatim: need.name).fontWeight(.semibold)
            Text(verbatim: need.why).font(.subheadline).foregroundStyle(.secondary)
                .accessibilityIdentifier("needWhy-\(need.id)")
            CampaignButton(title: need.action) { store.path.append(.email(id, need.id)) }
                .padding(.top, 8)
                .accessibilityLabel("\(need.action) for \(need.name)")
                .accessibilityIdentifier("need-\(need.id)")
        }
        .padding(.vertical, 6)
        .contentShape(.rect)
        .campaignEmailPreview(store, id, need.id)
    }

    @ViewBuilder private var blockers: some View {
        let blockers = (preview?.blockers ?? []).filter { !$0.contains(Self.waitingWording) }
        if !blockers.isEmpty {
            Section("Can’t \(summary?.reviewMode == .resume ? "resume" : "approve") yet") {
                ForEach(blockers, id: \.self) { blocker in
                    Label(blocker, systemImage: "xmark.octagon.fill").foregroundStyle(.red).accessibilityIdentifier("campaignBlocker")
                }
                if blockers.contains(where: { $0.localizedCaseInsensitiveContains("postal") || $0.localizedCaseInsensitiveContains("campaign account") }) {
                    NavigationLink("Campaign settings", value: CampaignRoute.settings)
                }
            }
        }
    }

    private func notice(_ text: String, _ symbol: String) -> some View {
        Section {
            Label { Text(text).font(.subheadline) } icon: { Image(systemName: symbol).foregroundStyle(Color.mailCaution) }
        }
    }

    @ToolbarContentBuilder private var menu: some ToolbarContent {
        if let summary, !summary.isFinished || summary.canDelete {
            ToolbarItem(placement: .topBarTrailing) {
                Menu {
                    if summary.isActive {
                        Button("Pause sending", systemImage: "pause") { Task { await act { try await store.pause(id) } } }
                            .accessibilityIdentifier("pauseCampaign")
                    }
                    if !summary.isFinished {
                        Button("Stop campaign…", systemImage: "stop.circle", role: .destructive) { confirmStop = true }
                            .accessibilityIdentifier("stopCampaign")
                    }
                    if summary.canDelete {
                        Section {
                            Button("Delete campaign…", systemImage: "trash", role: .destructive) { confirmDelete = true }
                                .accessibilityIdentifier("deleteCampaign")
                        }
                    }
                } label: {
                    if busy { ProgressView() } else { Label("Campaign actions", systemImage: "ellipsis.circle") }
                }
                .disabled(busy)
                .accessibilityIdentifier("campaignActions")
            }
        }
    }

    // MARK: Approving

    /// The mini's words for a draft whose prepared text nobody has approved.
    private static let waitingWording = "Newer wording is waiting"

    /// The question on screen. A resume stays a resume: if the approval runs out meanwhile,
    /// the answer is refused, never turned into a new approval.
    private struct Approving: Identifiable {
        var preview: CampaignPreview
        var mode: CampaignReviewMode
        var id: String { preview.campaignId }
    }
    /// What the approval would cover. A new value fetches a fresh preview.
    private struct Reviewed: Equatable {
        var mode: CampaignReviewMode?
        var steps, list, terms: String?
        var setup: CampaignSettings?
        var reloads: Int
    }
    private var reviewed: Reviewed {
        .init(mode: summary.flatMap(offered), steps: detail?.stepsSha256, list: detail?.listSha256, terms: detail?.termsSha256, setup: store.settings, reloads: reloads)
    }
    /// What this screen can offer at the bottom.
    private func offered(_ summary: CampaignSummary) -> CampaignReviewMode? {
        guard !summary.isFinished, !testedWording(summary), let mode = summary.reviewMode else { return nil }
        return summary.status == "draft" && !summary.needsApproval ? nil : mode
    }
    /// A campaign that tests several wordings is approved on its own screen.
    private func testedWording(_ summary: CampaignSummary) -> Bool {
        summary.pauseReason == "experiment_review" && summary.reapproval
    }
    private var ready: Bool {
        guard let preview, preview.blockers?.isEmpty != false else { return false }
        return preview.covers(detail) && !busy && !store.mutating
    }

    @ViewBuilder private func bar(_ summary: CampaignSummary) -> some View {
        if testedWording(summary) || preview?.blockers?.contains(where: { $0.contains(Self.waitingWording) }) == true {
            CampaignBar {
                CampaignButton(title: "Review new wording") { store.path.append(.plan(id)) }
                    .accessibilityIdentifier("reviewCampaign")
            }
        } else if let mode = offered(summary), preview?.blockers?.isEmpty != false {
            CampaignBar {
                if let previewError {
                    Text(previewError).font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center)
                    CampaignButton(title: "Try again", secondary: true) { reloads += 1 }.accessibilityIdentifier("reloadCampaignPreview")
                } else {
                    CampaignButton(title: action(summary, mode)) { approving = preview.map { .init(preview: $0, mode: mode) } }
                        .disabled(!ready)
                        .accessibilityHint("Asks you to confirm first")
                        .accessibilityIdentifier("approveCampaign")
                    Text(timing(summary, mode)).font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center)
                }
            }
        }
    }

    private func action(_ summary: CampaignSummary, _ mode: CampaignReviewMode) -> String {
        if mode == .resume { return "Resume sending" }
        return "Approve " + (preview?.amount(summary) ?? (summary.tally.sendsSent > 0 ? "the rest" : summary.amount(summary.tally.pending)))
    }
    private func timing(_ summary: CampaignSummary, _ mode: CampaignReviewMode) -> String {
        if mode == .approve, let day = summary.firstSendDay, day > .now {
            return "Nothing sends before \(CampaignFormat.longDay(day)) at \(CampaignFormat.hour(summary.windowStartHour ?? 8))."
        }
        return "Sending hours: \(summary.windowText.prefix(1).lowercased() + summary.windowText.dropFirst())."
    }

    private func loadPreview() async {
        guard let summary, detail != nil, offered(summary) != nil else { preview = nil; previewError = nil; return }
        previewError = nil
        do {
            let result = try await store.preview(id)
            guard !Task.isCancelled else { return }
            guard result.campaignId == id else { throw MailError.unexpected }
            preview = result
            // Changed since this screen loaded: show that version, which asks for a preview again.
            if !result.covers(detail) {
                await store.loadDetail(id)
            }
        } catch {
            guard !Task.isCancelled, !(error is CancellationError) else { return }
            preview = nil
            previewError = store.friendly(error)
        }
    }

    private func act(_ run: () async throws -> Void) async {
        guard !busy else { return }
        busy = true; actionError = nil
        defer { busy = false }
        do { try await run(); changedTick += 1 }
        catch { actionError = store.friendly(error) + " Refresh before trying again." }
    }

    private var placeholder: some View {
        Section {
            ForEach(0..<3, id: \.self) { _ in
                CampaignLinkRow(title: "Somebody’s name", line: "The subject of an email").redacted(reason: .placeholder)
            }
        }
        .accessibilityHidden(true)
    }
}

extension CampaignPreview {
    /// "4 emails", "emails to 42 people", or only the new people when just they need approving.
    func amount(_ summary: CampaignSummary) -> String {
        if reapprovalKind == "delta", needsReapproval == true, let new = deltaNewCount, new > 0 {
            return new == 1 ? "1 new person" : "\(new.formatted()) new people"
        }
        // The approval also covers people already emailed, so a count would not match the card.
        if summary.tally.sendsSent > 0 { return "the rest" }
        return summary.amount(eligibleCount ?? summary.tally.pending)
    }
}

// MARK: - Approve

/// Who gets it, when, and from which address. The approval covers exactly what `preview` names.
struct CampaignApproveSheet: View {
    enum Outcome { case done, changed, unsure, cancelled }
    let store: CampaignsStore
    let summary: CampaignSummary
    let detail: CampaignDetail?
    let preview: CampaignPreview
    let mode: CampaignReviewMode
    let finish: (Outcome) -> Void
    @State private var saving = false
    @State private var error: String?

    var body: some View {
        CampaignQuestion {
            VStack(alignment: .leading, spacing: 6) {
                Text(mode == .resume ? "Resume sending?" : "Approve \(preview.amount(summary))?")
                    .font(.title2.bold()).accessibilityAddTraits(.isHeader).accessibilityIdentifier("approveQuestion")
                Text(verbatim: who).font(.subheadline).foregroundStyle(.secondary)
            }
            VStack(spacing: 0) {
                fact("Starts", starts).accessibilityIdentifier("approveStarts")
                Divider().padding(.leading, 16)
                fact("From", preview.senderEmail ?? "Unknown")
                if (preview.eligibleCount ?? 0) > (preview.dailyCap ?? .max), let cap = preview.dailyCap {
                    Divider().padding(.leading, 16)
                    fact("Each day", "Up to \(cap) emails")
                }
            }
            .campaignCard()
            Text(verbatim: later).font(.subheadline).foregroundStyle(.secondary)
            if let error {
                Label(error, systemImage: "exclamationmark.circle").font(.subheadline).foregroundStyle(.red)
                    .accessibilityIdentifier("campaignReviewError")
            }
            VStack(spacing: 10) {
                if error == nil {
                    CampaignButton(title: mode == .resume ? "Resume" : "Approve", busy: saving) { Task { await submit() } }
                        .accessibilityIdentifier("confirmApproveCampaign")
                }
                CampaignButton(title: error == nil ? "Not yet" : "Check the campaign", secondary: true) { finish(error == nil ? .cancelled : .unsure) }
                    .disabled(saving)
                    .accessibilityIdentifier("cancelApproveCampaign")
            }
        }
        .interactiveDismissDisabled(saving)
    }

    private func fact(_ title: String, _ value: String) -> some View {
        ViewThatFits(in: .horizontal) {
            HStack { Text(title); Spacer(minLength: 16); Text(verbatim: value).foregroundStyle(.secondary) }
            VStack(alignment: .leading, spacing: 2) { Text(title); Text(verbatim: value).foregroundStyle(.secondary) }
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, 16).padding(.vertical, 12)
        .accessibilityElement(children: .combine)
    }

    private var who: String {
        let people = preview.eligibleCount ?? summary.tally.eligible
        let steps = max(1, preview.stepTotal)
        if preview.reapprovalKind == "delta", preview.needsReapproval == true {
            let new = detail?.newPeople.map { CampaignDetail.name($0.slots, $0.email) } ?? []
            let who = new.count == preview.deltaNewCount && (1...4).contains(new.count)
                ? "It adds " + new.formatted(.list(type: .and)) + "." : "The new people are marked in the list."
            return who + " Everyone you approved before stays approved."
        }
        if mode == .resume || summary.tally.sendsSent > 0 {
            return summary.tally.pending == 0 ? "Follow-ups go out to the people already emailed."
                : "\(summary.tally.pending.formatted()) \(summary.tally.pending == 1 ? "person hasn’t" : "people haven’t") had an email yet."
        }
        let names = (detail?.recipients ?? []).filter { $0.status != "excluded" }.map { CampaignDetail.name($0.slots, $0.email) }
        let to = people == names.count && names.count <= 4 && names.count > 0
            ? (names.count == 1 ? "It goes to " : "They go to ") + names.formatted(.list(type: .and))
            : "They go to \(people == 1 ? "1 person" : "\(people.formatted()) people")"
        return to + (steps > 1 ? ", up to \((people * steps).formatted()) emails counting follow-ups." : ".")
    }
    private var starts: String {
        let hour = CampaignFormat.hour(summary.windowStartHour ?? 8)
        if let day = summary.firstSendDay, day > .now { return "\(CampaignFormat.longDay(day)), \(hour)" }
        return "As soon as sending hours allow"
    }
    private var later: String {
        let hold = detail?.onHold ?? 0
        let held = hold == 0 ? "" : hold == 1 ? "1 is on hold and won’t go out until that’s settled. " : "\(hold.formatted()) are on hold and won’t go out until that’s settled. "
        return held + (mode == .resume ? "You can pause it again at any time." : "If the wording changes later, you’ll be asked again.")
    }

    private func submit() async {
        guard !saving else { return }
        saving = true; error = nil
        defer { saving = false }
        do {
            try await store.review(preview, mode: mode)
            finish(.done)
        } catch MailError.campaignChanged {
            // Never resend the old fingerprints: the new version has to be on screen first.
            finish(.changed)
        } catch {
            self.error = store.friendly(error) + " Check the campaign before you try again."
        }
    }
}

// MARK: - Everyone

struct CampaignPeopleView: View {
    let store: CampaignsStore
    let id: String
    @State private var search = ""

    var body: some View {
        let rows = (store.details[id]?.rows() ?? []).filter { search.isEmpty || $0.searchText.localizedStandardContains(search) }
        List {
            CampaignRows(store: store, id: id, rows: rows).listRowBackground(Color.mailSurface)
        }
        .scrollContentBackground(.hidden).background(Color.mailCanvas)
        .overlay { if rows.isEmpty { ContentUnavailableView.search(text: search) } }
        .searchable(text: $search, prompt: "Name, address or subject")
        .navigationTitle("Emails").navigationBarTitleDisplayMode(.inline)
        .refreshable { await store.loadDetail(id) }
    }
}

// MARK: - Details

struct CampaignMoreView: View {
    let store: CampaignsStore
    let id: String
    @State private var editingStartDate = false
    /// Where the mailing address switch was just put, until the mini answers.
    @State private var addressChoice: Bool?
    @State private var error: String?
    @State private var changedTick = 0

    private var detail: CampaignDetail? { store.details[id] }

    var body: some View {
        MailForm {
            if let detail {
                let summary = detail.summary
                CampaignHeader(title: "Details", line: summary.name)
                if let error {
                    Section {
                        Label(error, systemImage: "exclamationmark.circle").foregroundStyle(.red).accessibilityIdentifier("campaignActionError")
                        Button("Refresh") { self.error = nil; Task { await store.loadDetail(id) } }
                    }
                }
                if summary.tally.sendsSent > 0 { results(summary, detail.performance) }
                schedule(summary)
                if let check = detail.emailCheck, !check.isEmpty {
                    Section {
                        LabeledContent("Email check") { Text(check.counts).accessibilityIdentifier("emailCheckCounts") }
                    } footer: { Text(check.explanation) }
                }
                mailingAddress(summary)
                Section {
                    NavigationLink("Shared template", value: CampaignRoute.template(id)).accessibilityIdentifier("campaignTemplate")
                    if !detail.skipped.isEmpty {
                        NavigationLink(value: CampaignRoute.skipped(id)) {
                            LabeledContent("Skipped", value: detail.skipped.reduce(0) { $0 + $1.emails.count }.formatted())
                        }
                        .accessibilityIdentifier("campaignSkipped")
                    }
                    NavigationLink("Activity", value: CampaignRoute.activity(id)).accessibilityIdentifier("campaignActivity")
                }
            } else {
                ContentUnavailableView("Details not available", systemImage: "wifi.exclamationmark",
                                       description: Text("Go back and refresh the campaign."))
                    .listRowBackground(Color.clear)
            }
        }
        .monospacedDigit()
        .navigationTitle("").navigationBarTitleDisplayMode(.inline)
        .task { if store.settings == nil { await store.loadSettings() } }
        .refreshable { await store.loadDetail(id) }
        .sensoryFeedback(.impact, trigger: changedTick)
        .sheet(isPresented: $editingStartDate) {
            if let summary = detail?.summary {
                CampaignStartDateSheet(summary: summary) { day in
                    try await store.setStartDate(id, day)
                    changedTick += 1
                }
            }
        }
    }

    @ViewBuilder private func schedule(_ summary: CampaignSummary) -> some View {
        Section {
            if summary.canChangeStartDate {
                Button { editingStartDate = true } label: {
                    HStack(spacing: 8) {
                        LabeledContent("Start date", value: summary.startDay.map(CampaignFormat.longDay) ?? "As soon as approved")
                            .frame(maxWidth: .infinity, alignment: .leading)
                        Image(systemName: "chevron.right").font(.footnote.weight(.semibold)).foregroundStyle(.tertiary).accessibilityHidden(true)
                    }
                    .contentShape(.rect)
                }
                .buttonStyle(.plain)
                .disabled(store.mutating)
                .accessibilityIdentifier("campaignStartDate")
            } else if let day = summary.firstSendDay {
                LabeledContent("Started", value: CampaignFormat.longDay(day))
            }
            LabeledContent("Sends on", value: summary.windowText)
            if let cap = summary.dailyCap { LabeledContent("Daily limit", value: cap == 1 ? "1 email" : "\(cap) emails") }
            LabeledContent("Between emails", value: summary.gapText)
            if !summary.isFinished {
                if let ends = CampaignFormat.date(summary.latestApproval?.expiresAt) {
                    LabeledContent(ends > .now ? "Approval ends" : "Approval ended", value: CampaignFormat.monthDay(ends))
                } else if let days = summary.approvalTtlDays {
                    LabeledContent("Approval lasts", value: "\(days) days")
                }
            }
        }
    }

    /// Whether these emails print the postal address. Only a person can change it.
    @ViewBuilder private func mailingAddress(_ summary: CampaignSummary) -> some View {
        if !summary.isFinished {
            let shown = addressChoice ?? summary.showsAddress
            let saved = (store.settings?.postalAddress ?? "").split(whereSeparator: \.isNewline).joined(separator: ", ")
            Section {
                Toggle(isOn: Binding { shown } set: { show in Task { await setShowsAddress(show) } }) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Show mailing address")
                        if !saved.isEmpty { Text(verbatim: saved).font(.subheadline).foregroundStyle(.secondary) }
                    }
                }
                .disabled(store.mutating)
                .accessibilityIdentifier("campaignMailingAddress")
            } header: { Text("Email footer") } footer: {
                Text((shown ? "Printed under the “no thanks” line." : "Hidden in this campaign’s emails. Your saved address isn’t deleted.")
                     + " US law requires a mailing address in sales emails.")
            }
        }
    }

    private func setShowsAddress(_ show: Bool) async {
        guard addressChoice == nil else { return }
        addressChoice = show; error = nil
        defer { addressChoice = nil }
        do { try await store.setShowsAddress(id, show); changedTick += 1 }
        catch { self.error = store.friendly(error) + " Refresh before trying again." }
    }

    @ViewBuilder private func results(_ summary: CampaignSummary, _ performance: CampaignPerformance?) -> some View {
        let t = summary.tally
        Section("Results") {
            count("Sent", t.sendsSent)
            count("Replied", t.replied)
            count("Bounced", t.bounced)
            count("Unsubscribed", t.unsubscribed)
            if t.sendsFailed > 0 { count("Failed", t.sendsFailed) }
            count("Sent today", t.sendsTodayCampaign)
            if let performance, performance.variants.count > 1 {
                ForEach(performance.variants.keys.sorted(), id: \.self) { label in
                    DisclosureGroup(label) {
                        let metrics = performance.variants[label] ?? [:]
                        ForEach(metrics.keys.sorted(), id: \.self) { count($0.capitalized, metrics[$0] ?? 0) }
                    }
                }
            }
        }
    }
    private func count(_ title: String, _ value: Int) -> some View { LabeledContent(title, value: value.formatted()) }
}

/// The text everyone's email starts from, with its placeholders.
struct CampaignTemplateView: View {
    let store: CampaignsStore
    let id: String
    var body: some View {
        let steps = (store.details[id]?.steps ?? []).sorted { $0.stepOrder < $1.stepOrder }
        MailForm {
            Section {
                if steps.isEmpty { Text("No emails yet").foregroundStyle(.secondary) }
                ForEach(steps, id: \.stableID) { step in
                    NavigationLink(value: CampaignRoute.step(id, step.stepOrder)) {
                        CampaignLinkRow(title: step.subjectText, line: step.timingText)
                    }
                    .accessibilityIdentifier("campaignStep-\(step.stepOrder)")
                }
            } footer: { Text("Everyone’s email starts from this. Open a person on the campaign to read theirs finished.") }
        }
        .navigationTitle("Shared template").navigationBarTitleDisplayMode(.inline)
    }
}

struct CampaignSkippedView: View {
    let store: CampaignsStore
    let id: String
    var body: some View {
        MailForm {
            ForEach(store.details[id]?.skipped ?? [], id: \.reason) { group in
                Section(CampaignFormat.exclusion(group.reason)) {
                    ForEach(Array(group.emails.enumerated()), id: \.offset) { Text(verbatim: $0.element).textSelection(.enabled) }
                }
            }
        }
        .navigationTitle("Skipped").navigationBarTitleDisplayMode(.inline)
    }
}

struct CampaignActivityView: View {
    let store: CampaignsStore
    let id: String
    var body: some View {
        let events = store.details[id]?.events ?? []
        MailForm {
            Section {
                if events.isEmpty { Text("Nothing yet").foregroundStyle(.secondary) }
                ForEach(events) { event in
                    HStack(alignment: .firstTextBaseline) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(CampaignFormat.event(event.eventType))
                            if let actor = event.actor { Text(CampaignFormat.actor(actor)).font(.subheadline).foregroundStyle(.secondary) }
                        }
                        Spacer(minLength: 8)
                        if let date = CampaignFormat.date(event.createdAt) {
                            Text(date, format: .dateTime.month(.abbreviated).day().hour().minute())
                                .font(.subheadline).foregroundStyle(.secondary).monospacedDigit()
                        }
                    }
                    .accessibilityElement(children: .combine)
                }
            }
        }
        .navigationTitle("Activity").navigationBarTitleDisplayMode(.inline)
    }
}
